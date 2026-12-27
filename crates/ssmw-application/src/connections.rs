//! Opening connections to saved servers, and the set of connections a browser tab holds.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use ssmw_domain::connection::{ApplicationIntent, AuthMethod, ConnectionOptions, LoginProfile};
use ssmw_domain::identity::User;
use ssmw_domain::server::{Engine, ServerInfo};
use ssmw_domain::{LoginProfileId, RegistrationId, Secret, ServerAddress};
use tokio::sync::Mutex;

use crate::catalog::Catalog;
use crate::pool::SessionPool;
use crate::ports::{ConnectRequest, SqlCredential, SqlSession, SqlSessionFactory};
use crate::{Error, Result};

/// Identifies an open connection. Unique within the process (not per tab), so a browser that reconnected can't reach
/// another connection with an old number.
pub type ConnectionId = u32;

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// A fresh id for connections and query windows.
pub(crate) fn next_id() -> u32 {
	NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// One open server.
pub struct OpenConnection {
	pub id: ConnectionId,
	pub registration: RegistrationId,
	pub info: ServerInfo,
	/// The database it connected to.
	pub database: String,
	/// The sessions SSMW's own calls run on (Object Explorer, monitors, reports). Query windows open their own
	/// connections, the way this one was opened.
	pub sessions: SessionPool,
}

impl std::fmt::Debug for OpenConnection {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("OpenConnection")
			.field("id", &self.id)
			.field("server", &self.info.server_name)
			.finish_non_exhaustive()
	}
}

/// Connections opened by one browser tab (one WebSocket). Closed when the socket ends.
#[derive(Debug)]
pub struct Workspace {
	pub user: User,
	open: Mutex<HashMap<ConnectionId, Arc<OpenConnection>>>,
	pub(crate) queries: crate::queries::QueryWindows,
}

/// Maximum simultaneous connections per browser tab.
pub const MAX_CONNECTIONS: usize = 32;

impl Workspace {
	pub fn new(user: User) -> Self {
		Self {
			user,
			open: Mutex::new(HashMap::new()),
			queries: crate::queries::QueryWindows::default(),
		}
	}

	pub async fn get(&self, id: ConnectionId) -> Result<Arc<OpenConnection>> {
		self.open.lock().await.get(&id).cloned().ok_or(Error::NotFound)
	}

	pub async fn close(&self, id: ConnectionId) -> Result<()> {
		let conn = self.open.lock().await.remove(&id).ok_or(Error::NotFound)?;
		self.queries.close_of(id).await;
		close(conn).await;
		Ok(())
	}

	/// Whether this tab holds anything on a SQL Server (worth keeping when its socket is lost).
	pub async fn is_empty(&self) -> bool {
		self.open.lock().await.is_empty()
	}

	pub async fn close_all(&self) {
		self.queries.close_all().await;
		let all: Vec<_> = self.open.lock().await.drain().map(|(_, c)| c).collect();
		for conn in all {
			close(conn).await;
		}
	}

	pub(crate) async fn add(
		&self,
		registration: RegistrationId,
		info: ServerInfo,
		session: Box<dyn SqlSession>,
		request: ConnectRequest,
		factory: Arc<dyn SqlSessionFactory>,
	) -> Result<Arc<OpenConnection>> {
		let mut open = self.open.lock().await;
		if open.len() >= MAX_CONNECTIONS {
			return Err(Error::Invalid(format!("at most {MAX_CONNECTIONS} connections per tab")));
		}
		let id = next_id();
		let per_database = info.engine == Engine::AzureSqlDatabase;
		let conn = Arc::new(OpenConnection {
			id,
			registration,
			info,
			database: session.database(),
			sessions: SessionPool::new(factory, Arc::new(request), session, per_database),
		});
		open.insert(id, Arc::clone(&conn));
		Ok(conn)
	}
}

async fn close(conn: Arc<OpenConnection>) {
	// Sessions a call still holds close when that call ends.
	conn.sessions.close().await;
}

/// Turns a saved login into driver credentials.
fn credential(login: &LoginProfile, secret: Option<Secret>) -> Result<SqlCredential> {
	let need = |s: Option<Secret>| {
		s.ok_or_else(|| Error::Invalid("password required".into()))
			.map(Secret::into_inner)
	};
	Ok(match &login.auth {
		AuthMethod::SqlServer { user } => SqlCredential::SqlServer {
			user: user.clone(),
			password: need(secret)?,
		},
		AuthMethod::Windows { user } => SqlCredential::Windows {
			user: user.clone(),
			password: need(secret)?,
		},
		AuthMethod::EntraAccessToken => SqlCredential::AccessToken(need(secret)?),
		AuthMethod::WindowsUser => SqlCredential::OwnUser,
		AuthMethod::EntraPassword { .. }
		| AuthMethod::EntraInteractive { .. }
		| AuthMethod::EntraServicePrincipal { .. }
		| AuthMethod::EntraManagedIdentity { .. } => {
			return Err(Error::Invalid(
				"this Microsoft Entra sign-in method isn't available yet; use an access token or SQL authentication".into(),
			));
		}
	})
}

/// Servers checked by one reachability call.
const MAX_REACH: usize = 200;

/// Opens connections for users.
pub struct Connections {
	catalog: Arc<Catalog>,
	factory: Arc<dyn SqlSessionFactory>,
}

impl std::fmt::Debug for Connections {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Connections")
	}
}

impl Connections {
	pub fn new(catalog: Arc<Catalog>, factory: Arc<dyn SqlSessionFactory>) -> Self {
		Self { catalog, factory }
	}

	fn effective_options(user: &User, options: &ConnectionOptions) -> ConnectionOptions {
		let mut options = options.clone();
		if !user.role.can_write() {
			options.application_intent = ApplicationIntent::ReadOnly;
		}
		options
	}

	/// "Test connection" in the connect dialog: opens, reads server facts, closes.
	pub async fn test(
		&self,
		user: &User,
		address: ServerAddress,
		options: &ConnectionOptions,
		login: &LoginProfile,
		secret: Option<Secret>,
	) -> Result<ServerInfo> {
		let secret = match secret {
			Some(s) => Some(s),
			None if login.has_secret => self.catalog.stored_secret(user, login.id).await?,
			None => None,
		};
		let request = ConnectRequest {
			address,
			options: Self::effective_options(user, options),
			credential: credential(login, secret)?,
			database: login.default_database.clone(),
		};
		let mut session = self.factory.open(request).await?;
		let info = session.server_info().await;
		session.close().await;
		info
	}

	/// Whether each of the user's saved servers in `ids` answers (TCP connect to its port), checked in parallel. Ids
	/// that aren't the user's are left out.
	pub async fn reach(
		&self,
		user: &User,
		ids: &[RegistrationId],
	) -> Result<Vec<(RegistrationId, ssmw_domain::connection::Reachability)>> {
		use ssmw_domain::connection::Reachability;
		if ids.len() > MAX_REACH {
			return Err(Error::Invalid(format!("at most {MAX_REACH} servers at a time")));
		}
		let home = self.catalog.home(user).await?;
		let mut checks = tokio::task::JoinSet::new();
		for server in home.servers.into_iter().filter(|s| ids.contains(&s.id)) {
			let factory = Arc::clone(&self.factory);
			checks.spawn(async move {
				let state = match factory.reach(&server.address).await {
					Ok(Some(elapsed)) => Reachability::Up {
						millis: u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX),
					},
					Ok(None) => Reachability::Unknown,
					Err(e) => Reachability::Down { reason: e.to_string() },
				};
				(server.id, state)
			});
		}
		let mut out = Vec::new();
		while let Some(done) = checks.join_next().await {
			if let Ok(pair) = done {
				out.push(pair);
			}
		}
		Ok(out)
	}

	/// Connects to a saved server with one of its logins (the quick login when `login` is `None`). `secret`
	/// overrides the stored one (and is required when none is stored).
	pub async fn connect(
		&self,
		workspace: &Workspace,
		registration: RegistrationId,
		login: Option<LoginProfileId>,
		secret: Option<Secret>,
	) -> Result<Arc<OpenConnection>> {
		let user = &workspace.user;
		let reg = self.catalog.get(user, registration).await?;
		let profile = match login {
			Some(id) => reg.logins.iter().find(|l| l.id == id).ok_or(Error::NotFound)?,
			None => reg
				.quick_login()
				.ok_or_else(|| Error::Invalid("this server has no saved login".into()))?,
		};
		let secret = match secret {
			Some(s) => Some(s),
			None if profile.auth.needs_secret() => self.catalog.stored_secret(user, profile.id).await?,
			None => None,
		};
		let request = ConnectRequest {
			address: reg.address.clone(),
			options: Self::effective_options(user, &reg.options),
			credential: credential(profile, secret)?,
			database: profile.default_database.clone(),
		};
		let mut session = self.factory.open(request.clone()).await?;
		let info = match session.server_info().await {
			Ok(info) => info,
			Err(err) => {
				session.close().await;
				return Err(err);
			}
		};
		self.catalog.touch(user, reg.id).await?;
		workspace
			.add(reg.id, info, session, request, Arc::clone(&self.factory))
			.await
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::connection::{EnvironmentTag, ServerRegistration};
	use ssmw_domain::identity::{Role, Username};
	use ssmw_domain::{Name, UserId};

	use super::*;
	use crate::catalog::NEW;
	use crate::testing::{FakeFactory, FakeVault, MemCatalog, SeqIds, TestClock};

	fn user(n: u128, role: Role) -> User {
		User {
			id: UserId(ssmw_domain::Id::from_u128(n)),
			username: Username::new(&format!("u{n}")).expect("u"),
			display_name: "U".into(),
			role,
			disabled: false,
		}
	}

	fn new_server(remember: bool) -> ServerRegistration {
		ServerRegistration {
			id: RegistrationId(NEW),
			name: Name::new("Prod").expect("n"),
			address: ServerAddress::parse("sql01").expect("a"),
			group: None,
			environment: EnvironmentTag::default(),
			favorite: false,
			options: ConnectionOptions::default(),
			logins: vec![LoginProfile {
				id: LoginProfileId(NEW),
				label: Name::new("sa").expect("n"),
				auth: AuthMethod::SqlServer { user: "sa".into() },
				remember_secret: remember,
				has_secret: false,
				default_database: Some("master".into()),
			}],
			default_login: Some(LoginProfileId(NEW)),
			notes: String::new(),
		}
	}

	struct H {
		catalog: Arc<Catalog>,
		connections: Connections,
		factory: Arc<FakeFactory>,
	}

	fn harness() -> H {
		let catalog = Arc::new(Catalog::new(
			Arc::new(MemCatalog::default()),
			Arc::new(FakeVault),
			Arc::new(TestClock::default()),
			Arc::new(SeqIds::default()),
		));
		let factory = Arc::new(FakeFactory::default());
		let connections = Connections::new(Arc::clone(&catalog), factory.clone());
		H {
			catalog,
			connections,
			factory,
		}
	}

	#[tokio::test]
	async fn save_assigns_ids_and_seals_remembered_secrets() {
		let h = harness();
		let alice = user(1, Role::Operator);
		let saved = h
			.catalog
			.save_server(&alice, new_server(true), vec![(0, Secret("pw".into()))])
			.await
			.expect("save");
		assert_ne!(saved.id.0, NEW);
		assert_ne!(saved.logins[0].id.0, NEW);
		assert_eq!(
			saved.default_login,
			Some(saved.logins[0].id),
			"default follows the renamed login"
		);
		assert!(saved.logins[0].has_secret);
		assert_eq!(
			h.catalog.stored_secret(&alice, saved.logins[0].id).await.expect("open"),
			Some(Secret("pw".into()))
		);
		let bob = user(2, Role::Operator);
		assert!(
			h.catalog
				.stored_secret(&bob, saved.logins[0].id)
				.await
				.expect("other")
				.is_none()
		);
	}

	#[tokio::test]
	async fn secrets_are_not_kept_when_remember_is_off() {
		let h = harness();
		let alice = user(1, Role::Operator);
		let saved = h
			.catalog
			.save_server(&alice, new_server(false), vec![(0, Secret("pw".into()))])
			.await
			.expect("save");
		assert!(!saved.logins[0].has_secret);
	}

	#[tokio::test]
	async fn connect_uses_the_stored_secret_and_tracks_connections() {
		let h = harness();
		let alice = user(1, Role::Operator);
		let saved = h
			.catalog
			.save_server(&alice, new_server(true), vec![(0, Secret("pw".into()))])
			.await
			.expect("save");
		let ws = Workspace::new(alice);
		let conn = h.connections.connect(&ws, saved.id, None, None).await.expect("connect");
		assert_eq!(conn.info.server_name, "fake");
		{
			let requests = h.factory.0.lock().expect("lock");
			assert!(matches!(&requests[0].credential, SqlCredential::SqlServer { password, .. } if password == "pw"));
			assert_eq!(requests[0].options.application_intent, ApplicationIntent::ReadWrite);
		}
		assert!(ws.get(conn.id).await.is_ok());
		ws.close(conn.id).await.expect("close");
		assert!(ws.get(conn.id).await.is_err());
	}

	#[tokio::test]
	async fn missing_password_and_reader_intent() {
		let h = harness();
		let reader = user(3, Role::Reader);
		let saved = h
			.catalog
			.save_server(&reader, new_server(false), vec![])
			.await
			.expect("save");
		let ws = Workspace::new(reader);
		let err = h
			.connections
			.connect(&ws, saved.id, None, None)
			.await
			.expect_err("needs password");
		assert!(matches!(err, Error::Invalid(m) if m.contains("password")));
		h.connections
			.connect(&ws, saved.id, None, Some(Secret("typed".into())))
			.await
			.expect("connect");
		let requests = h.factory.0.lock().expect("lock");
		assert_eq!(
			requests[0].options.application_intent,
			ApplicationIntent::ReadOnly,
			"readers connect read-only"
		);
	}

	#[tokio::test]
	async fn other_users_servers_are_invisible() {
		let h = harness();
		let alice = user(1, Role::Operator);
		let saved = h
			.catalog
			.save_server(&alice, new_server(false), vec![])
			.await
			.expect("save");
		let ws = Workspace::new(user(2, Role::Admin));
		assert!(matches!(
			h.connections.connect(&ws, saved.id, None, None).await,
			Err(Error::NotFound)
		));
	}
}
