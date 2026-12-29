//! Identity & Access use cases: first-run setup, sign-in, sessions, sign-out.

mod accounts;
mod limiter;
mod service;
mod tokens;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use ssmw_domain::identity::{Role, User, Username};

pub use self::accounts::UserChange;
pub use self::service::{ServiceRules, SingleSignOn, Started};
pub use self::tokens::NewToken;
use ssmw_domain::{Id, Timestamp, UserId};

use self::limiter::LoginLimiter;
use crate::audit::TARGET as AUDIT;
use crate::ports::{Clock, IdGenerator, PasswordHasher, Session, SessionStore, TokenHash, TokenStore, UserStore};
use crate::{Error, Result};

/// How SSMW authenticates its own users.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
	/// Accounts stored in SSMW (default).
	Local,
	/// No sign-in: everyone is the built-in local admin. Only allowed on a loopback address.
	None,
	/// A reverse proxy in front signs people in and names them in a header (believed only from
	/// `SSMW_TRUSTED_PROXIES`). Accounts still live in SSMW, for roles; they have no passwords.
	Proxy,
	/// A sign-in service people have an account at (OIDC) says who they are. Administrators with a password
	/// can use that too: a way in when the service can't be reached.
	Service,
}

impl AuthMode {
	/// Whether there are accounts with passwords and a sign-in page of SSMW's own.
	pub const fn has_sign_in(self) -> bool {
		matches!(self, Self::Local | Self::Service)
	}
}

/// Session lifetimes (milliseconds).
#[derive(Debug, Clone, Copy)]
pub struct SessionPolicy {
	pub idle_ms: i64,
	pub absolute_ms: i64,
}

impl Default for SessionPolicy {
	fn default() -> Self {
		Self {
			idle_ms: 12 * 3_600_000,
			absolute_ms: 7 * 24 * 3_600_000,
		}
	}
}

/// Password rules for SSMW accounts.
pub const MIN_PASSWORD_CHARS: usize = 10;
const MAX_PASSWORD_CHARS: usize = 1_024;
/// How a refusal by the sign-in rate limit starts.
const TOO_MANY: &str = "too many attempts";
/// Avoid a database write on every request: refresh `last_seen_at` at most this often.
const TOUCH_EVERY_MS: i64 = 60_000;
/// The password hash of an account that can't sign in with a password (the built-in user, people behind a proxy).
const NO_PASSWORD: &str = "!";
/// The built-in user of `AuthMode::None` that nobody took over yet (the first administrator takes it over, keeping
/// its id and the servers saved with it, under their own name).
pub(crate) fn is_builtin(user: &User) -> bool {
	user.id == LOCAL_USER_ID && user.username.as_str() == "local"
}

/// Id of the built-in user used in `AuthMode::None`.
pub const LOCAL_USER_ID: UserId = UserId(Id::from_u128(1));

/// A freshly created session: the raw token goes into the cookie, nowhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedSession {
	pub token: String,
	pub user: User,
	pub expires_at: Timestamp,
}

/// What the sign-in page needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthStatus {
	pub mode: AuthMode,
	/// No account exists yet: show the first-run setup form.
	pub setup_required: bool,
	/// `SSMW_READ_ONLY`: everyone is a reader, whatever their role.
	pub read_only: bool,
}

/// Result of [`Auth::bootstrap`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bootstrap {
	/// Accounts already exist (or `AuthMode::None`).
	Ready,
	/// The admin from `SSMW_ADMIN_USER`/`SSMW_ADMIN_PASSWORD` was created.
	AdminCreated(Username),
	/// No account and no bootstrap credentials: the first-run page needs this one-time token (log it).
	SetupToken(String),
}

/// The authentication service.
pub struct Auth {
	mode: AuthMode,
	policy: SessionPolicy,
	users: Arc<dyn UserStore>,
	sessions: Arc<dyn SessionStore>,
	tokens: Arc<dyn TokenStore>,
	hasher: Arc<dyn PasswordHasher>,
	clock: Arc<dyn Clock>,
	ids: Arc<dyn IdGenerator>,
	limiter: Mutex<LoginLimiter>,
	setup_token: Mutex<Option<String>>,
	dummy_hash: Mutex<Option<String>>,
	/// Held while a change could leave SSMW without an enabled administrator.
	admins: tokio::sync::Mutex<()>,
	/// `AuthMode::Proxy`: the role an account is made with when the proxy names someone SSMW doesn't know yet
	/// (`None`: they are refused until an administrator adds them).
	proxy_new_users: Option<Role>,
	/// `AuthMode::Service`: the service, and what it decides.
	service: Option<SingleSignOn>,
	/// `SSMW_READ_ONLY`: every user acts as a reader (their stored role stays, for when it is turned off).
	read_only: bool,
}

impl std::fmt::Debug for Auth {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Auth").field("mode", &self.mode).finish_non_exhaustive()
	}
}

/// Dependencies of [`Auth`].
#[allow(missing_debug_implementations, reason = "holds trait objects")]
pub struct AuthDeps {
	pub users: Arc<dyn UserStore>,
	pub sessions: Arc<dyn SessionStore>,
	pub tokens: Arc<dyn TokenStore>,
	pub hasher: Arc<dyn PasswordHasher>,
	pub clock: Arc<dyn Clock>,
	pub ids: Arc<dyn IdGenerator>,
}

impl Auth {
	pub fn new(mode: AuthMode, policy: SessionPolicy, deps: AuthDeps) -> Self {
		Self {
			mode,
			policy,
			users: deps.users,
			sessions: deps.sessions,
			tokens: deps.tokens,
			hasher: deps.hasher,
			clock: deps.clock,
			ids: deps.ids,
			limiter: Mutex::new(LoginLimiter::default()),
			setup_token: Mutex::new(None),
			dummy_hash: Mutex::new(None),
			admins: tokio::sync::Mutex::new(()),
			proxy_new_users: None,
			service: None,
			read_only: false,
		}
	}

	/// `SSMW_READ_ONLY`: everyone acts as a reader — browses, and runs only statements that read, over read-only
	/// connections. SSMW's own accounts can't be managed then either (only from the host's command line).
	#[must_use]
	pub const fn with_read_only(mut self, read_only: bool) -> Self {
		self.read_only = read_only;
		self
	}

	/// The user as they act now: a reader in read-only mode.
	fn acting(&self, mut user: User) -> User {
		if self.read_only {
			user.role = Role::Reader;
		}
		user
	}

	/// `AuthMode::Proxy`: people the proxy names that SSMW doesn't know get an account with this role.
	#[must_use]
	pub const fn with_new_proxy_users(mut self, role: Option<Role>) -> Self {
		self.proxy_new_users = role;
		self
	}

	/// `AuthMode::Service`: who says who people are.
	#[must_use]
	pub fn with_service(mut self, service: SingleSignOn) -> Self {
		self.service = Some(service);
		self
	}

	pub const fn mode(&self) -> AuthMode {
		self.mode
	}

	/// Prepares accounts at startup.
	pub async fn bootstrap(&self, admin: Option<(&str, &str)>) -> Result<Bootstrap> {
		let now = self.clock.now();
		if self.mode == AuthMode::None {
			if self.users.get(LOCAL_USER_ID).await?.is_none() {
				let user = User {
					id: LOCAL_USER_ID,
					username: Username::new("local").map_err(|e| Error::Internal(e.to_string()))?,
					display_name: "Local user".into(),
					role: Role::Admin,
					disabled: false,
				};
				// Unusable hash: this account can never sign in with a password.
				self.users.create(&user, NO_PASSWORD, now).await?;
			}
			return Ok(Bootstrap::Ready);
		}
		if !self.needs_setup().await? {
			return Ok(Bootstrap::Ready);
		}
		if self.mode == AuthMode::Proxy {
			// Whoever the proxy lets in first must not become the administrator: it is named here.
			let Some((name, password)) = admin else {
				return Err(Error::Invalid(
					"SSMW_AUTH_MODE=proxy needs SSMW_ADMIN_USER on the first start: the user name the proxy sends for \
					 the first administrator"
						.into(),
				));
			};
			let user = self.new_admin(name, password).await?;
			return Ok(Bootstrap::AdminCreated(user.username));
		}
		if let Some((name, password)) = admin {
			let user = self.new_admin(name, password).await?;
			return Ok(Bootstrap::AdminCreated(user.username));
		}
		let token = self.random_token();
		*lock(&self.setup_token)? = Some(token.clone());
		Ok(Bootstrap::SetupToken(token))
	}

	pub async fn status(&self) -> Result<AuthStatus> {
		let setup_required = self.mode.has_sign_in() && self.needs_setup().await?;
		Ok(AuthStatus {
			mode: self.mode,
			setup_required,
			read_only: self.read_only,
		})
	}

	/// First-run: creates the first admin when the one-time setup token matches.
	pub async fn setup(&self, token: &str, username: &str, password: &str) -> Result<IssuedSession> {
		let result = self.try_setup(token, username, password).await;
		match &result {
			Ok(issued) => {
				tracing::info!(target: AUDIT, user = issued.user.username.as_str(), "first administrator created");
			}
			// Asked again after setup: nothing to record.
			Err(Error::Conflict(_)) => {}
			Err(error) => tracing::warn!(target: AUDIT, user = "-", %error, "setup refused"),
		}
		result
	}

	async fn try_setup(&self, token: &str, username: &str, password: &str) -> Result<IssuedSession> {
		if !self.mode.has_sign_in() || !self.needs_setup().await? {
			return Err(Error::Conflict("SSMW is already set up".into()));
		}
		let expected = lock(&self.setup_token)?.clone().ok_or(Error::Unauthorized)?;
		if !constant_time_eq(expected.as_bytes(), token.trim().as_bytes()) {
			return Err(Error::Unauthorized);
		}
		let user = self.new_admin(username, password).await?;
		*lock(&self.setup_token)? = None;
		self.issue(user).await
	}

	/// Signs in with user name and password. `client` (e.g. the IP address) feeds brute-force protection.
	pub async fn login(&self, username: &str, password: &str, client: &str) -> Result<IssuedSession> {
		let result = self.try_login(username, password, client).await;
		match &result {
			Ok(issued) => tracing::info!(target: AUDIT, user = issued.user.username.as_str(), client, "signed in"),
			// Answered by the rate limit, before any check: cheap to send, so not recorded one by one.
			Err(Error::Invalid(m)) if m.starts_with(TOO_MANY) => {
				tracing::debug!(client, "sign-in refused by the rate limit");
			}
			Err(error) => {
				// Only an account's name: what else was typed there may be a password.
				let account = match Username::new(username) {
					Ok(name) => self.users.find_by_username(&name).await.ok().flatten(),
					Err(_) => None,
				};
				let account = account.as_ref().map_or("(unknown)", |a| a.user.username.as_str());
				tracing::warn!(target: AUDIT, user = "-", account, client, %error, "sign-in refused");
			}
		}
		result
	}

	async fn try_login(&self, username: &str, password: &str, client: &str) -> Result<IssuedSession> {
		if !self.mode.has_sign_in() {
			return Err(Error::Invalid("sign-in is disabled".into()));
		}
		let now = self.clock.now();
		let user_key = format!("user:{}", username.trim().to_ascii_lowercase());
		let client_key = format!("client:{client}");
		{
			let limiter = lock(&self.limiter)?;
			if let Some(ms) = limiter
				.retry_after(&user_key, now)
				.or_else(|| limiter.retry_after(&client_key, now))
			{
				return Err(Error::Invalid(format!(
					"{TOO_MANY}; try again in {} s",
					(ms + 999) / 1000
				)));
			}
		}
		let stored = match Username::new(username) {
			// Over-long passwords are rejected before hashing (Argon2 cost grows with input size).
			Ok(name) if password.len() <= MAX_PASSWORD_CHARS * 4 => self.users.find_by_username(&name).await?,
			_ => None,
		};
		let ok = match &stored {
			// With a sign-in service, a password is the administrators' way back in and nobody else's.
			Some(s) if !s.user.disabled && (self.mode == AuthMode::Local || s.user.role == Role::Admin) => {
				self.hasher.verify(password, &s.password_hash).await.unwrap_or(false)
			}
			_ => {
				// Same cost as a real check so timing doesn't reveal which user names exist.
				let dummy = self.dummy_hash().await?;
				let probe = password
					.get(..password.len().min(MAX_PASSWORD_CHARS * 4))
					.unwrap_or_default();
				let _ = self.hasher.verify(probe, &dummy).await;
				false
			}
		};
		{
			let mut limiter = lock(&self.limiter)?;
			if !ok {
				limiter.failure(&user_key, now);
				limiter.failure(&client_key, now);
				return Err(Error::Unauthorized);
			}
			limiter.success(&user_key);
			limiter.success(&client_key);
		}
		self.issue(stored.map(|s| s.user).ok_or(Error::Unauthorized)?).await
	}

	/// Resolves a cookie token to its user; `None` when missing, expired or the user is disabled. Counts as activity
	/// (pushes the idle timeout back).
	pub async fn authenticate(&self, token: Option<&str>) -> Result<Option<User>> {
		self.resolve(token, true).await
	}

	/// Like [`Self::authenticate`] for a connection that is already open (the WebSocket re-checks its session):
	/// `active` says whether the user did anything since the last check — an idle open tab must not keep a session
	/// alive forever. `user` opened it: behind a sign-in proxy there is no session, only the account, as stored now.
	pub async fn recheck(&self, user: UserId, token: Option<&str>, active: bool) -> Result<Option<User>> {
		if self.mode == AuthMode::Proxy {
			return Ok(
				self
					.users
					.get(user)
					.await?
					.filter(|u| !u.disabled)
					.map(|u| self.acting(u)),
			);
		}
		self.resolve(token, active).await
	}

	/// `AuthMode::Proxy`: the account of the user name the trusted proxy sent (`name`; the transport drops the header
	/// of anyone else). Someone SSMW doesn't know yet gets an account when new users are let in.
	pub async fn authenticate_proxy(&self, name: Option<&str>) -> Result<Option<User>> {
		Ok(self.proxy_account(name).await?.map(|u| self.acting(u)))
	}

	async fn proxy_account(&self, name: Option<&str>) -> Result<Option<User>> {
		if self.mode != AuthMode::Proxy {
			return Ok(None);
		}
		let Some(name) = name.and_then(|n| Username::new(n).ok()) else {
			return Ok(None);
		};
		// The passwordless built-in user of running without sign-in is nobody's account.
		let usable = |u: User| (!u.disabled && !is_builtin(&u)).then_some(u);
		if let Some(stored) = self.users.find_by_username(&name).await? {
			return Ok(usable(stored.user));
		}
		// Read-only mode adds no accounts either.
		let Some(role) = self.proxy_new_users.filter(|_| !self.read_only) else {
			// Every request of theirs comes here: not an audit line each time.
			tracing::debug!(user = name.as_str(), "proxy user without an SSMW account refused");
			return Ok(None);
		};
		let user = User {
			id: UserId(self.ids.new_id()),
			display_name: name.as_str().to_owned(),
			username: name,
			role,
			disabled: false,
		};
		match self.users.create(&user, NO_PASSWORD, self.clock.now()).await {
			Ok(()) => {
				tracing::info!(target: AUDIT, user = user.username.as_str(), role = accounts::role_code(role), "account created for a proxy user");
				Ok(Some(user))
			}
			// Two first requests at once: the other one made it.
			Err(e) => match self.users.find_by_username(&user.username).await? {
				Some(s) => Ok(usable(s.user)),
				None => Err(e),
			},
		}
	}

	async fn resolve(&self, token: Option<&str>, touch: bool) -> Result<Option<User>> {
		Ok(self.session_user(token, touch).await?.map(|u| self.acting(u)))
	}

	async fn session_user(&self, token: Option<&str>, touch: bool) -> Result<Option<User>> {
		if self.mode == AuthMode::None {
			// After sign-in was used and turned off again, the built-in user may have been renamed; it keeps its id.
			return self.users.get(LOCAL_USER_ID).await;
		}
		if self.mode == AuthMode::Proxy {
			// Sessions left from SSMW's own sign-in count for nothing behind a proxy.
			return Ok(None);
		}
		let Some(token) = token.filter(|t| !t.is_empty() && t.len() <= 128) else {
			return Ok(None);
		};
		let hash = hash_token(token);
		let Some(session) = self.sessions.get(&hash).await? else {
			return Ok(None);
		};
		let now = self.clock.now();
		if session.expires_at <= now || session.last_seen_at.0 + self.policy.idle_ms <= now.0 {
			self.sessions.delete(&hash).await?;
			return Ok(None);
		}
		let user = match self.users.get(session.user).await? {
			Some(u) if !u.disabled => u,
			_ => return Ok(None),
		};
		if touch && now.0 - session.last_seen_at.0 >= TOUCH_EVERY_MS {
			self.sessions.touch(&hash, now).await?;
		}
		Ok(Some(user))
	}

	pub async fn logout(&self, token: &str) -> Result<()> {
		self.sessions.delete(&hash_token(token)).await
	}

	/// Housekeeping: drop expired sessions.
	pub async fn purge_expired(&self) -> Result<u64> {
		let now = self.clock.now();
		self
			.sessions
			.delete_expired(now, Timestamp(now.0 - self.policy.idle_ms))
			.await
	}

	/// No account can sign in yet: none exists, or only the passwordless built-in user from running without sign-in.
	async fn needs_setup(&self) -> Result<bool> {
		match self.users.count().await? {
			0 => Ok(true),
			1 => Ok(self.placeholder().await?.is_some()),
			_ => Ok(false),
		}
	}

	/// The built-in user of `AuthMode::None`, if it still has no password.
	async fn placeholder(&self) -> Result<Option<User>> {
		let Ok(name) = Username::new("local") else {
			return Ok(None);
		};
		Ok(
			self
				.users
				.find_by_username(&name)
				.await?
				.filter(|s| s.user.id == LOCAL_USER_ID && s.password_hash == NO_PASSWORD)
				.map(|s| s.user),
		)
	}

	/// The first administrator. Behind a proxy without a password (`password` empty): the proxy signs them in.
	async fn new_admin(&self, username: &str, password: &str) -> Result<User> {
		let hash = self.new_hash(password).await?;
		// Turning sign-in on after running without it: the built-in user becomes the administrator and keeps the
		// servers saved so far.
		if let Some(mut user) = self.placeholder().await? {
			user.username = Username::new(username).map_err(|e| Error::Invalid(e.to_string()))?;
			user.display_name = username.trim().to_owned();
			self.users.rename(user.id, &user.username).await?;
			self.users.update(&user).await?;
			self.users.set_password_hash(user.id, &hash).await?;
			return Ok(user);
		}
		let user = User {
			id: UserId(self.ids.new_id()),
			username: Username::new(username).map_err(|e| Error::Invalid(e.to_string()))?,
			display_name: username.trim().to_owned(),
			role: Role::Admin,
			disabled: false,
		};
		self.users.create(&user, &hash, self.clock.now()).await?;
		Ok(user)
	}

	/// The stored hash of a new account's password; behind a proxy an account may have none.
	async fn new_hash(&self, password: &str) -> Result<String> {
		if self.mode == AuthMode::Proxy && password.is_empty() {
			return Ok(NO_PASSWORD.to_owned());
		}
		check_password(password)?;
		self.hasher.hash(password).await
	}

	async fn issue(&self, user: User) -> Result<IssuedSession> {
		self.issue_for(user, self.policy.absolute_ms).await
	}

	async fn issue_for(&self, user: User, lasts_ms: i64) -> Result<IssuedSession> {
		let token = self.random_token();
		let now = self.clock.now();
		let expires_at = Timestamp(now.0 + lasts_ms);
		self
			.sessions
			.create(&Session {
				token_hash: hash_token(&token),
				user: user.id,
				created_at: now,
				last_seen_at: now,
				expires_at,
			})
			.await?;
		Ok(IssuedSession {
			token,
			user: self.acting(user),
			expires_at,
		})
	}

	/// 256 random bits as 64 hex characters (session tokens, setup links, socket resume tokens).
	pub fn random_token(&self) -> String {
		let mut out = String::with_capacity(64);
		for _ in 0..2 {
			let _ = write!(out, "{:032x}", self.ids.new_id().as_u128());
		}
		out
	}

	async fn dummy_hash(&self) -> Result<String> {
		if let Some(h) = lock(&self.dummy_hash)?.clone() {
			return Ok(h);
		}
		let h = self.hasher.hash(&self.random_token()).await?;
		*lock(&self.dummy_hash)? = Some(h.clone());
		Ok(h)
	}
}

/// Validates a new SSMW password.
pub fn check_password(password: &str) -> Result<()> {
	let n = password.chars().count();
	if n < MIN_PASSWORD_CHARS {
		return Err(Error::Invalid(format!(
			"password must have at least {MIN_PASSWORD_CHARS} characters"
		)));
	}
	if n > MAX_PASSWORD_CHARS {
		return Err(Error::Invalid("password is too long".into()));
	}
	Ok(())
}

pub(crate) fn hash_token(token: &str) -> TokenHash {
	Sha256::digest(token.as_bytes()).into()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
	a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn lock<T>(m: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>> {
	m.lock().map_err(|_| Error::Internal("lock poisoned".into()))
}

#[cfg(test)]
mod tests;
