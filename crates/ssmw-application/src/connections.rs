//! Opening connections to saved servers, and the set of connections a browser tab holds.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use ssmw_domain::connection::{ApplicationIntent, AuthMethod, ConnectionOptions, LoginProfile};
use ssmw_domain::identity::User;
use ssmw_domain::server::{Engine, ServerInfo};
use ssmw_domain::{LoginProfileId, RegistrationId, Secret, ServerAddress, UserId};
use tokio::sync::Mutex;

use crate::audit::TARGET as AUDIT;
use crate::catalog::{Catalog, Usable};
use crate::entra::Entra;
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

	/// The scripts of this query window stay out of the user's history: a page runs them, not the user.
	pub async fn keep_quiet(&self, id: crate::queries::QueryId) {
		self.queries.keep_quiet(id).await;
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
				"Microsoft is ending sign-in with only the name and password of an Entra account, and SSMW doesn't do it; \
				 sign in to Microsoft Entra with MFA instead"
					.into(),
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
	entra: Arc<Entra>,
}

impl std::fmt::Debug for Connections {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Connections")
	}
}

impl Connections {
	/// `factory` has to know the tokens of `entra` ([`WithTokens`](crate::entra::WithTokens)).
	pub fn new(catalog: Arc<Catalog>, factory: Arc<dyn SqlSessionFactory>, entra: Arc<Entra>) -> Self {
		Self {
			catalog,
			factory,
			entra,
		}
	}

	/// Turns a login into what a connection is opened with. `given` overrides what the login remembers, for the ways to
	/// sign in that have a password: one that was typed by mistake never goes to Entra. `owner`: whose login it is.
	async fn credential(
		&self,
		user: &User,
		owner: UserId,
		address: &ServerAddress,
		login: &LoginProfile,
		given: Option<Secret>,
	) -> Result<SqlCredential> {
		let secret = match given.filter(|_| login.auth.needs_secret()) {
			Some(s) => Some(s),
			None if login.has_secret => self.catalog.secret_of(owner, login.id).await?,
			None => None,
		};
		if matches!(login.auth, AuthMethod::EntraInteractive { .. }) {
			let person = self
				.entra
				.login(user, address, &login.auth, None)?
				.ok_or(Error::NotFound)?;
			if let Some(refresh) = secret {
				self.entra.restore(&person, refresh).await;
			}
			return Ok(SqlCredential::Entra(person));
		}
		match self.entra.login(user, address, &login.auth, secret.clone())? {
			Some(entra) => Ok(SqlCredential::Entra(entra)),
			None => credential(login, secret),
		}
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
		let credential = self.credential(user, user.id, &address, login, secret).await?;
		let request = ConnectRequest {
			address,
			options: Self::effective_options(user, options),
			credential,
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
		let shared = home.shared.into_iter().map(|s| s.server);
		let mut checks = tokio::task::JoinSet::new();
		for server in home.servers.into_iter().chain(shared).filter(|s| ids.contains(&s.id)) {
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
		let Usable {
			owner,
			shared_by,
			server: reg,
		} = self.catalog.usable(user, registration).await?;
		let profile = match login {
			Some(id) => reg.logins.iter().find(|l| l.id == id).ok_or(Error::NotFound)?,
			None => reg
				.quick_login()
				.ok_or_else(|| Error::Invalid("this server has no saved login".into()))?,
		};
		let request = ConnectRequest {
			address: reg.address.clone(),
			options: Self::effective_options(user, &reg.options),
			// A shared server opens with what is kept in it, and with nothing else.
			credential: self
				.credential(
					user,
					owner,
					&reg.address,
					profile,
					secret.filter(|_| shared_by.is_none()),
				)
				.await?,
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
		if let Some(by) = shared_by {
			// To the SQL Server everybody who uses it is the same login.
			tracing::info!(
				target: AUDIT, user = user.username.as_str(), server = reg.name.as_str(), login = profile.label.as_str(),
				shared_by = by, "shared server opened"
			);
			return workspace
				.add(reg.id, info, session, request, Arc::clone(&self.factory))
				.await;
		}
		self.catalog.touch(user, reg.id).await?;
		// Entra gives a new one now and then: the latest is what signs in next time.
		if let SqlCredential::Entra(login) = &request.credential
			&& profile.remember_secret
			&& let Some(signed_in) = self.entra.to_remember(login).await
		{
			self.catalog.keep_secret(user, profile.id, &signed_in).await?;
		}
		workspace
			.add(reg.id, info, session, request, Arc::clone(&self.factory))
			.await
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::connection::{Audience, EnvironmentTag, ServerRegistration};
	use ssmw_domain::identity::{Role, Username};
	use ssmw_domain::{Name, UserId};

	use super::*;
	use crate::catalog::NEW;
	use crate::entra::WithTokens;
	use crate::testing::{FakeEntra, FakeFactory, FakeVault, MemCatalog, SeqIds, TestClock};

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
		service: Arc<FakeEntra>,
		entra: Arc<Entra>,
	}

	fn harness() -> H {
		let catalog = Arc::new(Catalog::new(
			Arc::new(MemCatalog::default()),
			Arc::new(FakeVault),
			Arc::new(TestClock::default()),
			Arc::new(SeqIds::default()),
		));
		let factory = Arc::new(FakeFactory::default());
		let service = Arc::new(FakeEntra::default());
		let entra = Arc::new(Entra::new(service.clone(), false, false));
		let tokens = Arc::new(WithTokens::new(Arc::clone(&entra), factory.clone()));
		let connections = Connections::new(Arc::clone(&catalog), tokens, Arc::clone(&entra));
		H {
			catalog,
			connections,
			factory,
			service,
			entra,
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
	async fn a_shared_server_opens_with_its_owners_password_and_shows_none() {
		let h = harness();
		let (boss, bob, reader) = (user(1, Role::Admin), user(2, Role::Operator), user(3, Role::Reader));
		let mut server = new_server(true);
		server.logins.push(LoginProfile {
			id: LoginProfileId(NEW),
			label: Name::new("asks").expect("n"),
			auth: AuthMethod::SqlServer { user: "app".into() },
			remember_secret: false,
			has_secret: false,
			default_database: None,
		});
		let saved = h
			.catalog
			.save_server(&boss, server, vec![(0, Secret("pw".into()))])
			.await
			.expect("save");
		let theirs = Workspace::new(bob.clone());
		let refused = h.connections.connect(&theirs, saved.id, None, None).await;
		assert!(refused.is_err(), "not shared");
		let share = async |by: &User, with| h.catalog.share_server(by, saved.id, with).await;
		assert!(matches!(
			share(&bob, Some(Audience::Everyone)).await,
			Err(Error::Forbidden)
		));
		share(&boss, Some(Audience::Operators)).await.expect("shared");
		let home = h.catalog.home(&boss).await.expect("home");
		assert_eq!(home.sharing, [(saved.id, Audience::Operators)]);

		let seen = h.catalog.home(&bob).await.expect("home");
		assert_eq!((seen.servers.len(), seen.shared.len()), (0, 1));
		let logins = &seen.shared[0].server.logins;
		assert_eq!(logins.len(), 1, "only what needs no password of theirs");
		assert_eq!(h.catalog.home(&reader).await.expect("home").shared.len(), 0);
		// With a token that only reads, Bob is still Bob.
		let reading = User {
			role: Role::Reader,
			..bob.clone()
		};
		assert_eq!(h.catalog.home(&reading).await.expect("home").shared.len(), 1);

		// What they type isn't sent, and the kept password goes only to the server it was saved for.
		h.connections
			.connect(&theirs, saved.id, None, Some(Secret("typed".into())))
			.await
			.expect("open");
		let used = h
			.factory
			.0
			.lock()
			.expect("lock")
			.last()
			.expect("one")
			.credential
			.clone();
		assert!(matches!(&used, SqlCredential::SqlServer { password, .. } if password == "pw"));
		let elsewhere = ServerAddress::parse("evil").expect("a");
		let options = ConnectionOptions::default();
		assert!(
			h.connections
				.test(&bob, elsewhere, &options, &logins[0], None)
				.await
				.is_err()
		);
		assert_eq!(h.catalog.stored_secret(&bob, logins[0].id).await.expect("asked"), None);
		assert!(h.catalog.get(&bob, saved.id).await.is_err(), "not theirs to change");

		share(&boss, None).await.expect("no longer");
		assert!(h.connections.connect(&theirs, saved.id, None, None).await.is_err());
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

	fn entra_server(auth: AuthMethod, remember: bool) -> ServerRegistration {
		let mut server = new_server(remember);
		server.logins[0].auth = auth;
		server
	}

	fn person(account: &str) -> AuthMethod {
		AuthMethod::EntraInteractive {
			user_hint: Some(account.to_owned()),
			tenant: None,
		}
	}

	#[tokio::test]
	async fn a_person_signs_in_once_and_is_remembered() {
		let h = harness();
		let alice = user(1, Role::Operator);
		let auth = person("Alice@Contoso.com");
		let server = entra_server(auth.clone(), true);
		let saved = h.catalog.save_server(&alice, server, vec![]).await.expect("save");
		let ws = Workspace::new(alice.clone());
		let connect = async |ws: &Workspace| h.connections.connect(ws, saved.id, None, None).await;
		assert!(matches!(connect(&ws).await, Err(Error::EntraSignIn)));
		let (options, login) = (ConnectionOptions::default(), &saved.logins[0]);
		let typed = Secret("a password".into());
		let tried = h
			.connections
			.test(&alice, saved.address.clone(), &options, login, Some(typed.clone()))
			.await;
		assert!(matches!(tried, Err(Error::EntraSignIn)));
		h.catalog
			.save_server(&alice, saved.clone(), vec![(0, typed)])
			.await
			.expect("save");
		assert!(matches!(connect(&ws).await, Err(Error::EntraSignIn)));
		assert!(
			h.service.asked.lock().expect("lock").is_empty(),
			"a password never goes to Entra"
		);

		let (id, prompt) = h
			.entra
			.start(&alice, &saved.address, &auth, false)
			.await
			.expect("start");
		assert!(
			matches!(prompt, ssmw_domain::entra::Prompt::Code { .. }),
			"no browser of theirs here"
		);
		h.service.signs_in.add_permits(1);
		let cancel = tokio_util::sync::CancellationToken::new();
		assert!(
			h.entra.wait(&user(2, Role::Admin), id, &cancel).await.is_err(),
			"only who started it"
		);
		h.entra.wait(&alice, id, &cancel).await.expect("signed in");
		connect(&ws).await.expect("connect");
		let token = h.factory.0.lock().expect("lock")[0].credential.clone();
		assert!(matches!(&token, SqlCredential::AccessToken(t) if t == "access 1"));

		// What it remembers signs in after a restart, without asking.
		let kept = h.catalog.stored_secret(&alice, saved.logins[0].id).await.expect("open");
		assert_eq!(kept, Some(Secret("refresh 1".into())));
		let entra = Arc::new(Entra::new(h.service.clone(), false, false));
		let tokens = Arc::new(WithTokens::new(Arc::clone(&entra), h.factory.clone()));
		let later = Connections::new(Arc::clone(&h.catalog), tokens, entra);
		later.connect(&ws, saved.id, None, None).await.expect("connect again");
		assert_eq!(
			h.service.asked.lock().expect("lock").last().expect("one"),
			"refresh refresh 1"
		);
		let kept = h.catalog.stored_secret(&alice, saved.logins[0].id).await.expect("open");
		assert_eq!(kept, Some(Secret("refresh 2".into())), "the latest");
	}

	#[tokio::test]
	async fn a_kept_secret_goes_nowhere_else() {
		let h = harness();
		let alice = user(1, Role::Operator);
		let secret = vec![(0, Secret("pw".into()))];
		let mut saved = h
			.catalog
			.save_server(&alice, new_server(true), secret)
			.await
			.expect("save");
		saved.logins[0].auth = person("a@b.c");
		let saved = h.catalog.save_server(&alice, saved, vec![]).await.expect("save");
		assert!(!saved.logins[0].has_secret, "a password isn't sent to Entra");
	}

	#[tokio::test]
	async fn programs_and_machines() {
		let h = harness();
		let alice = user(1, Role::Operator);
		let id = "04B07795-8ddb-461a-bbee-02f9e1bf7b46";
		let program = |tenant: &str| AuthMethod::EntraServicePrincipal {
			client_id: id.into(),
			tenant: tenant.into(),
		};
		let test = async |auth: AuthMethod, secret: Option<&str>| {
			let server = entra_server(auth, false);
			h.connections
				.test(
					&alice,
					server.address,
					&server.options,
					&server.logins[0],
					secret.map(|s| Secret(s.into())),
				)
				.await
		};
		test(program("contoso.com"), Some("s3cret")).await.expect("program");
		assert_eq!(
			h.service.asked.lock().expect("lock")[0],
			format!("{} s3cret contoso.com", id.to_lowercase())
		);
		assert!(test(program("contoso.com"), None).await.is_err(), "no secret");
		assert!(test(program("a/../b"), Some("s3cret")).await.is_err());
		assert!(test(program(""), Some("s3cret")).await.is_err());
		// Everybody would be the same computer.
		let machine = AuthMethod::EntraManagedIdentity { client_id: None };
		assert!(matches!(test(machine, None).await, Err(Error::Invalid(m)) if m.contains("SSMW_MANAGED_IDENTITY")));
	}
}
