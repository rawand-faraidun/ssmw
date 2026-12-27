//! Signing in to SQL Server with Microsoft Entra ID: who is signed in, and a token that still counts for every new
//! connection. A token lasts about an hour; windows stay open longer.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use ssmw_domain::connection::AuthMethod;
use ssmw_domain::entra::{Cloud, Prompt, directory, is_client_id, is_directory};
use ssmw_domain::identity::User;
use ssmw_domain::{Secret, ServerAddress, UserId};
use tokio::sync::Mutex;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use crate::connections::next_id;
use crate::ports::{
	ConnectRequest, EntraLogin, EntraPlace, EntraService, EntraToken, EntraWay, SqlCredential, SqlSession,
	SqlSessionFactory,
};
use crate::{Error, Result};

/// A new token is fetched when the old one has less than this left.
const SPARE: Duration = Duration::from_mins(5);

/// Somebody who used no connection for this long signs in again (or is signed in from what was remembered).
const UNUSED: Duration = Duration::from_hours(24);

/// How long the outcome of a sign-in is kept for the page that started it.
const UNASKED: Duration = Duration::from_mins(20);

/// How many sign-ins one user may have under way.
const MAX_STARTED: usize = 4;

/// Whoever is or was signed in.
struct Kept {
	token: Option<EntraToken>,
	/// When `token` stops working.
	until: Instant,
	used: Instant,
}

impl Kept {
	fn nobody() -> Self {
		let now = Instant::now();
		Self {
			token: None,
			until: now,
			used: now,
		}
	}

	fn of(token: EntraToken) -> Self {
		let now = Instant::now();
		Self {
			until: now + token.lasts,
			used: now,
			token: Some(token),
		}
	}

	/// The access token, when it lasts for `spare` more.
	fn access(&self, spare: Duration) -> Option<&Secret> {
		let token = self.token.as_ref()?;
		(self.until > Instant::now() + spare).then_some(&token.access)
	}
}

struct Started {
	owner: UserId,
	since: Instant,
	task: AbortOnDropHandle<Result<()>>,
}

/// One for each sign-in, so that a slow one holds up nobody else.
type Entries = Vec<(EntraLogin, Arc<Mutex<Kept>>)>;

/// Everyone who is signed in to Microsoft Entra through this SSMW. Only in memory; what a login remembers is the
/// catalog's.
pub struct Entra {
	service: Arc<dyn EntraService>,
	/// The browser of the user's own computer can be used.
	browser: bool,
	/// Whether logins may sign in as the computer SSMW runs on. Everybody who uses this SSMW could then.
	machine: bool,
	kept: Arc<Mutex<Entries>>,
	started: Mutex<HashMap<u32, Started>>,
}

impl std::fmt::Debug for Entra {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Entra")
	}
}

async fn entry(kept: &Mutex<Entries>, login: &EntraLogin) -> Arc<Mutex<Kept>> {
	let mut kept = kept.lock().await;
	kept.retain(|(l, k)| l == login || k.try_lock().map_or(true, |k| k.used.elapsed() < UNUSED));
	if let Some((_, there)) = kept.iter().find(|(l, _)| l == login) {
		return Arc::clone(there);
	}
	let new = Arc::new(Mutex::new(Kept::nobody()));
	kept.push((login.clone(), Arc::clone(&new)));
	new
}

impl Entra {
	pub fn new(service: Arc<dyn EntraService>, browser: bool, machine: bool) -> Self {
		Self {
			service,
			browser,
			machine,
			kept: Arc::default(),
			started: Mutex::default(),
		}
	}

	/// The sign-in a saved login asks for; `None` when it isn't one of Entra's.
	pub(crate) fn login(
		&self,
		user: &User,
		address: &ServerAddress,
		auth: &AuthMethod,
		secret: Option<Secret>,
	) -> Result<Option<EntraLogin>> {
		let cloud = Cloud::of(address);
		let place = |given: Option<&str>| {
			let directory = directory(given);
			if is_directory(&directory) {
				Ok(EntraPlace { cloud, directory })
			} else {
				Err(Error::Invalid(format!(
					"`{directory}` is not the name or id of a directory"
				)))
			}
		};
		let guid = |id: &str| {
			let id = id.trim();
			if is_client_id(id) {
				Ok(id.to_ascii_lowercase())
			} else {
				Err(Error::Invalid(format!("`{id}` is not a client id: that is a GUID")))
			}
		};
		Ok(Some(match auth {
			AuthMethod::EntraInteractive { user_hint, tenant } => EntraLogin::Person {
				owner: user.id,
				place: place(tenant.as_deref())?,
				account: user_hint.as_deref().unwrap_or_default().trim().to_lowercase(),
			},
			AuthMethod::EntraServicePrincipal { client_id, tenant } => {
				if tenant.trim().is_empty() {
					return Err(Error::Invalid(
						"a service principal needs its directory (tenant)".into(),
					));
				}
				EntraLogin::Program {
					place: place(Some(tenant))?,
					client_id: guid(client_id)?,
					secret: secret.ok_or_else(|| Error::Invalid("password required".into()))?,
				}
			}
			AuthMethod::EntraManagedIdentity { client_id } => {
				if !self.machine {
					return Err(Error::Invalid(
						"signing in as the computer SSMW runs on is off: whoever runs this SSMW can turn it on with \
						 SSMW_MANAGED_IDENTITY"
							.into(),
					));
				}
				EntraLogin::Machine {
					cloud,
					client_id: client_id
						.as_deref()
						.filter(|id| !id.trim().is_empty())
						.map(guid)
						.transpose()?,
				}
			}
			_ => return Ok(None),
		}))
	}

	/// Starts signing a person in, for the login they are about to use.
	pub async fn start(
		&self,
		user: &User,
		address: &ServerAddress,
		auth: &AuthMethod,
		with_code: bool,
	) -> Result<(u32, Prompt)> {
		let login = self.login(user, address, auth, None)?;
		let Some(login @ EntraLogin::Person { .. }) = login else {
			return Err(Error::Invalid("nobody signs in for this kind of login".into()));
		};
		let EntraLogin::Person { place, account, .. } = &login else {
			return Err(Error::NotFound);
		};
		let way = if self.browser && !with_code {
			EntraWay::Browser
		} else {
			EntraWay::Code
		};
		// Before Entra is asked, so that nobody makes SSMW ask without end.
		{
			let mut started = self.started.lock().await;
			// Nobody asked how these went.
			started.retain(|_, s| s.since.elapsed() < UNASKED);
			let waiting = |s: &&Started| s.owner == user.id && !s.task.is_finished();
			if started.values().filter(waiting).count() >= MAX_STARTED {
				return Err(Error::Conflict(
					"too many sign-ins are waiting: finish or close one of them".into(),
				));
			}
		}
		let begun = self.service.start(place, account, way).await?;
		let kept = Arc::clone(&self.kept);
		let task = tokio::spawn(async move {
			let token = begun.token.await?;
			*entry(&kept, &login).await.lock().await = Kept::of(token);
			Ok(())
		});
		let id = next_id();
		self.started.lock().await.insert(
			id,
			Started {
				owner: user.id,
				since: Instant::now(),
				task: AbortOnDropHandle::new(task),
			},
		);
		Ok((id, begun.prompt))
	}

	/// Until the person has signed in. When nobody waits any more, the sign-in is over.
	pub async fn wait(&self, user: &User, id: u32, cancel: &CancellationToken) -> Result<()> {
		let started = {
			let mut all = self.started.lock().await;
			match all.get(&id) {
				Some(s) if s.owner == user.id => all.remove(&id),
				_ => None,
			}
		};
		let started = started.ok_or(Error::NotFound)?;
		tokio::select! {
			done = started.task => done.map_err(|e| Error::Internal(e.to_string()))?,
			() = cancel.cancelled() => Err(Error::Cancelled),
		}
	}

	/// A token that lasts a while.
	async fn access(&self, login: &EntraLogin) -> Result<Secret> {
		let entry = entry(&self.kept, login).await;
		let mut kept = entry.lock().await;
		kept.used = Instant::now();
		if let Some(access) = kept.access(SPARE) {
			return Ok(access.clone());
		}
		let new = match login {
			EntraLogin::Program {
				place,
				client_id,
				secret,
			} => self.service.program(place, client_id, secret).await,
			EntraLogin::Machine { cloud, client_id } => self.service.machine(*cloud, client_id.as_deref()).await,
			EntraLogin::Person { place, .. } => {
				let Some(refresh) = kept.token.as_ref().and_then(|t| t.refresh.clone()) else {
					return Err(Error::EntraSignIn);
				};
				match self.service.refresh(place, &refresh).await {
					// Entra doesn't have to give a new one.
					Ok(mut token) => {
						token.refresh = token.refresh.or(Some(refresh));
						Ok(token)
					}
					Err(Error::EntraSignIn) => {
						*kept = Kept::nobody();
						return Err(Error::EntraSignIn);
					}
					Err(e) => Err(e),
				}
			}
		};
		match new {
			Ok(token) => {
				let access = token.access.clone();
				*kept = Kept::of(token);
				Ok(access)
			}
			// Entra doesn't answer, but the old one still counts.
			Err(e) => kept.access(Duration::from_secs(30)).cloned().ok_or(e),
		}
	}

	/// Signs a person in from what a login remembers, unless they are already.
	pub(crate) async fn restore(&self, login: &EntraLogin, refresh: Secret) {
		let entry = entry(&self.kept, login).await;
		let mut kept = entry.lock().await;
		if kept.token.is_none() {
			*kept = Kept::of(EntraToken {
				access: Secret(String::new()),
				lasts: Duration::ZERO,
				refresh: Some(refresh),
			});
		}
	}

	/// What a login has to remember to sign this person in again.
	pub(crate) async fn to_remember(&self, login: &EntraLogin) -> Option<Secret> {
		let entry = entry(&self.kept, login).await;
		let kept = entry.lock().await;
		kept.token.as_ref()?.refresh.clone()
	}
}

/// Opens connections with a token that still counts, however old the connection's window is.
pub struct WithTokens {
	entra: Arc<Entra>,
	inner: Arc<dyn SqlSessionFactory>,
}

impl std::fmt::Debug for WithTokens {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("WithTokens")
	}
}

impl WithTokens {
	pub fn new(entra: Arc<Entra>, inner: Arc<dyn SqlSessionFactory>) -> Self {
		Self { entra, inner }
	}
}

#[async_trait]
impl SqlSessionFactory for WithTokens {
	async fn open(&self, mut request: ConnectRequest) -> Result<Box<dyn SqlSession>> {
		if let SqlCredential::Entra(login) = &request.credential {
			let token = self.entra.access(login).await?;
			request.credential = SqlCredential::AccessToken(token.into_inner());
		}
		self.inner.open(request).await
	}

	async fn reach(&self, address: &ServerAddress) -> Result<Option<Duration>> {
		self.inner.reach(address).await
	}
}

#[cfg(test)]
mod tests {
	use std::sync::atomic::Ordering;

	use ssmw_domain::Id;
	use ssmw_domain::identity::{Role, Username};

	use super::*;
	use crate::testing::FakeEntra;

	fn user(n: u128) -> User {
		User {
			id: UserId(Id::from_u128(n)),
			username: Username::new(&format!("u{n}")).expect("name"),
			display_name: "U".into(),
			role: Role::Operator,
			disabled: false,
		}
	}

	fn server() -> ServerAddress {
		ServerAddress::parse("shop.database.windows.net").expect("address")
	}

	fn person() -> AuthMethod {
		AuthMethod::EntraInteractive {
			user_hint: None,
			tenant: Some("contoso.com".into()),
		}
	}

	#[tokio::test(start_paused = true)]
	async fn a_token_is_used_until_shortly_before_its_end() {
		let service = Arc::new(FakeEntra::default());
		let entra = Entra::new(service.clone(), false, true);
		let machine = entra
			.login(
				&user(1),
				&server(),
				&AuthMethod::EntraManagedIdentity { client_id: None },
				None,
			)
			.expect("allowed")
			.expect("entra");
		let access = async || entra.access(&machine).await.map(Secret::into_inner);
		assert_eq!(access().await.expect("first"), "access 1");
		tokio::time::advance(Duration::from_mins(50)).await;
		assert_eq!(access().await.expect("kept"), "access 1");
		// Entra is down: the old one still counts for a few minutes.
		tokio::time::advance(Duration::from_mins(6)).await;
		service.down.store(true, Ordering::Relaxed);
		assert_eq!(access().await.expect("still good"), "access 1");
		service.down.store(false, Ordering::Relaxed);
		assert_eq!(access().await.expect("new"), "access 2");
		tokio::time::advance(Duration::from_hours(2)).await;
		service.down.store(true, Ordering::Relaxed);
		assert!(access().await.is_err());
	}

	#[tokio::test(start_paused = true)]
	async fn a_person_who_is_gone_signs_in_again() {
		let service = Arc::new(FakeEntra::default());
		let entra = Entra::new(service, false, false);
		let login = entra
			.login(&user(1), &server(), &person(), None)
			.expect("login")
			.expect("entra");
		entra.restore(&login, Secret("gone".into())).await;
		assert!(matches!(entra.access(&login).await, Err(Error::EntraSignIn)));
		assert!(entra.to_remember(&login).await.is_none());
		// Another user of this SSMW is another person, whatever they call themselves.
		entra.restore(&login, Secret("refresh 1".into())).await;
		entra.access(&login).await.expect("signed in");
		let other = entra
			.login(&user(2), &server(), &person(), None)
			.expect("login")
			.expect("entra");
		assert!(matches!(entra.access(&other).await, Err(Error::EntraSignIn)));
		// Unused for a day: forgotten.
		tokio::time::advance(UNUSED * 2).await;
		let _ = entra.access(&other).await;
		assert!(entra.to_remember(&login).await.is_none());
	}

	#[tokio::test(start_paused = true)]
	async fn a_sign_in_ends_with_the_page_that_asked() {
		let entra = Entra::new(Arc::new(FakeEntra::default()), false, false);
		let me = user(1);
		let start = async || entra.start(&me, &server(), &person(), false).await;
		let (id, _) = start().await.expect("start");
		let gone = CancellationToken::new();
		gone.cancel();
		assert!(matches!(entra.wait(&me, id, &gone).await, Err(Error::Cancelled)));
		assert!(matches!(entra.wait(&me, id, &gone).await, Err(Error::NotFound)));
		for _ in 0..MAX_STARTED {
			start().await.expect("start");
		}
		assert!(matches!(start().await, Err(Error::Conflict(_))));
		let sql = AuthMethod::SqlServer { user: "sa".into() };
		assert!(entra.start(&me, &server(), &sql, false).await.is_err());
	}
}
