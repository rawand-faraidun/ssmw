//! In-memory fakes of the ports, for use-case tests.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use async_trait::async_trait;
use ssmw_domain::identity::{ApiToken, Role, User, Username};
use ssmw_domain::{ApiTokenId, Id, Timestamp, UserId};

use crate::ports::{
	Clock, IdGenerator, KnownAs, PasswordHasher, Session, SessionStore, StoredUser, TokenHash, TokenStore, UserStore,
};
use crate::{Error, Result};

#[derive(Default)]
pub(crate) struct MemUsers(pub(crate) Mutex<Vec<StoredUser>>, Mutex<Vec<(KnownAs, UserId)>>);

#[async_trait]
impl UserStore for MemUsers {
	async fn count(&self) -> Result<u64> {
		Ok(self.0.lock().expect("lock").len() as u64)
	}

	async fn create(&self, user: &User, password_hash: &str, _now: Timestamp) -> Result<()> {
		let mut v = self.0.lock().expect("lock");
		if v.iter().any(|s| s.user.username == user.username) {
			return Err(Error::Conflict("user name is taken".into()));
		}
		v.push(StoredUser {
			user: user.clone(),
			password_hash: password_hash.to_owned(),
		});
		Ok(())
	}

	async fn create_known(&self, user: &User, known: &KnownAs, now: Timestamp) -> Result<()> {
		self.create(user, "!", now).await?;
		self.1.lock().expect("lock").push((known.clone(), user.id));
		Ok(())
	}

	async fn find_known(&self, known: &KnownAs) -> Result<Option<User>> {
		let id = self
			.1
			.lock()
			.expect("lock")
			.iter()
			.find(|(k, _)| k == known)
			.map(|(_, id)| *id);
		match id {
			Some(id) => self.get(id).await,
			None => Ok(None),
		}
	}

	async fn find_by_username(&self, username: &Username) -> Result<Option<StoredUser>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.find(|s| &s.user.username == username)
				.cloned(),
		)
	}

	async fn get(&self, id: UserId) -> Result<Option<User>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.find(|s| s.user.id == id)
				.map(|s| s.user.clone()),
		)
	}

	async fn list(&self) -> Result<Vec<User>> {
		Ok(self.0.lock().expect("lock").iter().map(|s| s.user.clone()).collect())
	}

	async fn update(&self, user: &User) -> Result<()> {
		let mut v = self.0.lock().expect("lock");
		let s = v.iter_mut().find(|s| s.user.id == user.id).ok_or(Error::NotFound)?;
		s.user = user.clone();
		Ok(())
	}

	async fn set_password_hash(&self, id: UserId, password_hash: &str) -> Result<()> {
		let mut v = self.0.lock().expect("lock");
		let s = v.iter_mut().find(|s| s.user.id == id).ok_or(Error::NotFound)?;
		password_hash.clone_into(&mut s.password_hash);
		Ok(())
	}

	async fn rename(&self, id: UserId, username: &Username) -> Result<()> {
		let mut v = self.0.lock().expect("lock");
		if v.iter().any(|s| s.user.id != id && &s.user.username == username) {
			return Err(Error::Conflict("user name is taken".into()));
		}
		let s = v.iter_mut().find(|s| s.user.id == id).ok_or(Error::NotFound)?;
		s.user.username = username.clone();
		Ok(())
	}

	async fn remove(&self, id: UserId) -> Result<()> {
		let mut v = self.0.lock().expect("lock");
		let before = v.len();
		v.retain(|s| s.user.id != id);
		if v.len() == before {
			Err(Error::NotFound)
		} else {
			Ok(())
		}
	}
}

#[derive(Default)]
pub(crate) struct MemSessions(pub(crate) Mutex<Vec<Session>>);

#[async_trait]
impl SessionStore for MemSessions {
	async fn create(&self, session: &Session) -> Result<()> {
		self.0.lock().expect("lock").push(session.clone());
		Ok(())
	}

	async fn get(&self, token_hash: &TokenHash) -> Result<Option<Session>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.find(|s| &s.token_hash == token_hash)
				.cloned(),
		)
	}

	async fn touch(&self, token_hash: &TokenHash, now: Timestamp) -> Result<()> {
		if let Some(s) = self
			.0
			.lock()
			.expect("lock")
			.iter_mut()
			.find(|s| &s.token_hash == token_hash)
		{
			s.last_seen_at = now;
		}
		Ok(())
	}

	async fn delete(&self, token_hash: &TokenHash) -> Result<()> {
		self.0.lock().expect("lock").retain(|s| &s.token_hash != token_hash);
		Ok(())
	}

	async fn delete_for_user(&self, user: UserId) -> Result<()> {
		self.0.lock().expect("lock").retain(|s| s.user != user);
		Ok(())
	}

	async fn delete_others(&self, user: UserId, keep: &TokenHash) -> Result<()> {
		self
			.0
			.lock()
			.expect("lock")
			.retain(|s| s.user != user || &s.token_hash == keep);
		Ok(())
	}

	async fn delete_expired(&self, now: Timestamp, idle_cutoff: Timestamp) -> Result<u64> {
		let mut v = self.0.lock().expect("lock");
		let before = v.len();
		v.retain(|s| s.expires_at > now && s.last_seen_at > idle_cutoff);
		Ok((before - v.len()) as u64)
	}
}

#[derive(Default)]
pub(crate) struct MemTokens(pub(crate) Mutex<Vec<(UserId, ApiToken, TokenHash)>>);

#[async_trait]
impl TokenStore for MemTokens {
	async fn add_token(&self, user: UserId, token: &ApiToken, hash: &TokenHash) -> Result<()> {
		self.0.lock().expect("lock").push((user, token.clone(), *hash));
		Ok(())
	}

	async fn tokens(&self, user: UserId) -> Result<Vec<ApiToken>> {
		let all = self.0.lock().expect("lock");
		Ok(all.iter().filter(|t| t.0 == user).map(|t| t.1.clone()).collect())
	}

	async fn find_token(&self, hash: &TokenHash) -> Result<Option<(UserId, ApiToken)>> {
		let all = self.0.lock().expect("lock");
		Ok(all.iter().find(|t| t.2 == *hash).map(|t| (t.0, t.1.clone())))
	}

	async fn token_used(&self, id: ApiTokenId, now: Timestamp) -> Result<()> {
		for t in self.0.lock().expect("lock").iter_mut().filter(|t| t.1.id == id) {
			t.1.last_used_at = Some(now);
		}
		Ok(())
	}

	async fn remove_token(&self, user: UserId, id: ApiTokenId) -> Result<bool> {
		let mut all = self.0.lock().expect("lock");
		let before = all.len();
		all.retain(|t| !(t.0 == user && t.1.id == id));
		Ok(all.len() < before)
	}

	async fn remove_tokens(&self, user: UserId) -> Result<()> {
		self.0.lock().expect("lock").retain(|t| t.0 != user);
		Ok(())
	}
}

#[derive(Default)]
pub(crate) struct TestClock(pub(crate) AtomicI64);

impl TestClock {
	pub(crate) fn advance(&self, ms: i64) {
		self.0.fetch_add(ms, Ordering::SeqCst);
	}
}

impl Clock for TestClock {
	fn now(&self) -> Timestamp {
		Timestamp(self.0.load(Ordering::SeqCst))
	}
}

#[derive(Default)]
pub(crate) struct SeqIds(AtomicU64);

impl IdGenerator for SeqIds {
	fn new_id(&self) -> Id {
		Id::from_u128(u128::from(self.0.fetch_add(1, Ordering::SeqCst)) + 1000)
	}
}

/// Settings per user, in memory.
#[derive(Default)]
pub(crate) struct MemSettings(pub(crate) Mutex<Vec<(UserId, ssmw_domain::settings::UserSettings)>>);

#[async_trait]
impl crate::ports::SettingsStore for MemSettings {
	async fn settings(&self, user: UserId) -> Result<Option<ssmw_domain::settings::UserSettings>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.find(|(u, _)| *u == user)
				.map(|(_, s)| s.clone()),
		)
	}

	async fn save_settings(
		&self,
		user: UserId,
		settings: &ssmw_domain::settings::UserSettings,
		_at: Timestamp,
	) -> Result<()> {
		let mut all = self.0.lock().expect("lock");
		all.retain(|(u, _)| *u != user);
		all.push((user, settings.clone()));
		Ok(())
	}
}

/// Saved scripts per user, in memory (paths compare without case, like the SQLite store).
#[derive(Default)]
pub(crate) struct MemScripts(pub(crate) Mutex<Vec<(UserId, crate::ports::StoredScript)>>);

impl MemScripts {
	fn same(a: &ssmw_domain::scripts::ScriptPath, b: &ssmw_domain::scripts::ScriptPath) -> bool {
		a.key() == b.key()
	}
}

#[async_trait]
impl crate::ports::ScriptStore for MemScripts {
	async fn list(&self, user: UserId) -> Result<Vec<ssmw_domain::scripts::ScriptInfo>> {
		let mut found: Vec<_> = self
			.0
			.lock()
			.expect("lock")
			.iter()
			.filter(|(u, _)| *u == user)
			.map(|(_, s)| s.info.clone())
			.collect();
		found.sort_by_key(|i| i.path.key());
		Ok(found)
	}

	async fn get(&self, user: UserId, id: Id) -> Result<Option<crate::ports::StoredScript>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.find(|(u, s)| *u == user && s.info.id == id)
				.map(|(_, s)| s.clone()),
		)
	}

	async fn find(
		&self,
		user: UserId,
		path: &ssmw_domain::scripts::ScriptPath,
	) -> Result<Option<ssmw_domain::scripts::ScriptInfo>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.find(|(u, s)| *u == user && Self::same(&s.info.path, path))
				.map(|(_, s)| s.info.clone()),
		)
	}

	async fn put(
		&self,
		user: UserId,
		script: &crate::ports::StoredScript,
		quota: crate::ports::ScriptQuota,
	) -> Result<bool> {
		let mut all = self.0.lock().expect("lock");
		let others = || all.iter().filter(|(u, s)| *u == user && s.info.id != script.info.id);
		if others().any(|(_, s)| Self::same(&s.info.path, &script.info.path)) {
			return Err(Error::Conflict("path taken".into()));
		}
		let bytes: u64 = others().map(|(_, s)| u64::from(s.info.size)).sum();
		if others().count() >= quota.scripts || bytes + u64::from(script.info.size) > quota.bytes {
			return Ok(false);
		}
		all.retain(|(u, s)| !(*u == user && s.info.id == script.info.id));
		all.push((user, script.clone()));
		Ok(true)
	}

	async fn rename(&self, user: UserId, id: Id, path: &ssmw_domain::scripts::ScriptPath, at: Timestamp) -> Result<()> {
		let mut all = self.0.lock().expect("lock");
		if all
			.iter()
			.any(|(u, s)| *u == user && s.info.id != id && Self::same(&s.info.path, path))
		{
			return Err(Error::Conflict("path taken".into()));
		}
		let (_, script) = all
			.iter_mut()
			.find(|(u, s)| *u == user && s.info.id == id)
			.ok_or(Error::NotFound)?;
		script.info.path = path.clone();
		script.info.updated_at = at;
		Ok(())
	}

	async fn delete(&self, user: UserId, id: Id) -> Result<()> {
		let mut all = self.0.lock().expect("lock");
		let before = all.len();
		all.retain(|(u, s)| !(*u == user && s.info.id == id));
		if all.len() == before {
			Err(Error::NotFound)
		} else {
			Ok(())
		}
	}
}

/// Not a real hash — keeps tests fast.
pub(crate) struct PlainHasher;

#[async_trait]
impl PasswordHasher for PlainHasher {
	async fn hash(&self, password: &str) -> Result<String> {
		Ok(format!("plain:{password}"))
	}

	async fn verify(&self, password: &str, hash: &str) -> Result<bool> {
		Ok(hash.strip_prefix("plain:") == Some(password))
	}
}

use ssmw_domain::connection::{Audience, ServerGroup, ServerRegistration};
use ssmw_domain::entra::{Cloud, Prompt};
use ssmw_domain::server::{Engine, ServerInfo};
use ssmw_domain::{GroupId, LoginProfileId, RegistrationId, Secret};

use tokio_util::sync::CancellationToken;

use crate::ports::{
	BatchOutcome, ConnectRequest, ConnectionCatalog, EntraPlace, EntraService, EntraToken, EntraWay, QuerySink, Rows,
	SealedSecret, SecretVault, ServerSession, SharedRegistration, SqlParam, SqlSession, SqlSessionFactory, StartedSignIn,
};

#[derive(Default)]
pub(crate) struct MemCatalog {
	pub(crate) servers: Mutex<Vec<(UserId, ServerRegistration)>>,
	pub(crate) groups: Mutex<Vec<(UserId, ServerGroup)>>,
	pub(crate) secrets: Mutex<Vec<(UserId, LoginProfileId, SealedSecret)>>,
	pub(crate) shared: Mutex<Vec<(UserId, RegistrationId, Audience)>>,
}

#[async_trait]
impl ConnectionCatalog for MemCatalog {
	async fn list_registrations(&self, owner: UserId) -> Result<Vec<ServerRegistration>> {
		let secrets = self.secrets.lock().expect("lock");
		Ok(
			self
				.servers
				.lock()
				.expect("lock")
				.iter()
				.filter(|(o, _)| *o == owner)
				.map(|(_, r)| {
					let mut r = r.clone();
					for l in &mut r.logins {
						l.has_secret = secrets.iter().any(|(o, id, _)| *o == owner && *id == l.id);
					}
					r
				})
				.collect(),
		)
	}

	async fn get_registration(&self, owner: UserId, id: RegistrationId) -> Result<Option<ServerRegistration>> {
		Ok(self.list_registrations(owner).await?.into_iter().find(|r| r.id == id))
	}

	async fn save_registration(&self, owner: UserId, registration: &ServerRegistration, _now: Timestamp) -> Result<()> {
		let mut v = self.servers.lock().expect("lock");
		v.retain(|(_, r)| r.id != registration.id);
		v.push((owner, registration.clone()));
		Ok(())
	}

	async fn delete_registration(&self, owner: UserId, id: RegistrationId) -> Result<bool> {
		let mut v = self.servers.lock().expect("lock");
		let before = v.len();
		v.retain(|(o, r)| !(*o == owner && r.id == id));
		Ok(v.len() < before)
	}

	async fn touch_registration(&self, _owner: UserId, _id: RegistrationId, _now: Timestamp) -> Result<()> {
		Ok(())
	}

	async fn ordered_by_hand(&self, _owner: UserId) -> Result<bool> {
		Ok(false)
	}

	async fn order_registrations(&self, _owner: UserId, _ids: &[RegistrationId]) -> Result<()> {
		Ok(())
	}

	async fn share_registration(&self, owner: UserId, id: RegistrationId, with: Option<Audience>) -> Result<bool> {
		if self.get_registration(owner, id).await?.is_none() {
			return Ok(false);
		}
		let mut all = self.shared.lock().expect("lock");
		all.retain(|s| s.1 != id);
		all.extend(with.map(|w| (owner, id, w)));
		Ok(true)
	}

	async fn sharing(&self, owner: UserId) -> Result<Vec<(RegistrationId, Audience)>> {
		let all = self.shared.lock().expect("lock");
		Ok(all.iter().filter(|s| s.0 == owner).map(|s| (s.1, s.2)).collect())
	}

	async fn shared_registrations(&self, user: UserId) -> Result<Vec<SharedRegistration>> {
		let all: Vec<_> = self.shared.lock().expect("lock").clone();
		let mut found = Vec::new();
		for (owner, id, with) in all.into_iter().filter(|s| s.0 != user) {
			if let Some(server) = self.get_registration(owner, id).await? {
				found.push(SharedRegistration {
					owner,
					by: "boss".into(),
					with,
					// The tests' reader is number 3.
					asker: if user.0 == Id::from_u128(3) {
						Role::Reader
					} else {
						Role::Operator
					},
					server,
				});
			}
		}
		Ok(found)
	}

	async fn list_groups(&self, owner: UserId) -> Result<Vec<ServerGroup>> {
		Ok(
			self
				.groups
				.lock()
				.expect("lock")
				.iter()
				.filter(|(o, _)| *o == owner)
				.map(|(_, g)| g.clone())
				.collect(),
		)
	}

	async fn save_group(&self, owner: UserId, group: &ServerGroup) -> Result<()> {
		let mut v = self.groups.lock().expect("lock");
		v.retain(|(_, g)| g.id != group.id);
		v.push((owner, group.clone()));
		Ok(())
	}

	async fn order_groups(&self, _owner: UserId, _ids: &[GroupId]) -> Result<()> {
		Ok(())
	}

	async fn delete_group(&self, owner: UserId, id: GroupId) -> Result<bool> {
		let mut v = self.groups.lock().expect("lock");
		let before = v.len();
		v.retain(|(o, g)| !(*o == owner && g.id == id));
		Ok(v.len() < before)
	}

	async fn store_secret(&self, owner: UserId, login: LoginProfileId, secret: &SealedSecret) -> Result<()> {
		let mut v = self.secrets.lock().expect("lock");
		v.retain(|(o, l, _)| !(*o == owner && *l == login));
		v.push((owner, login, secret.clone()));
		Ok(())
	}

	async fn load_secret(&self, owner: UserId, login: LoginProfileId) -> Result<Option<SealedSecret>> {
		Ok(
			self
				.secrets
				.lock()
				.expect("lock")
				.iter()
				.find(|(o, l, _)| *o == owner && *l == login)
				.map(|(_, _, s)| s.clone()),
		)
	}

	async fn delete_secret(&self, owner: UserId, login: LoginProfileId) -> Result<()> {
		self
			.secrets
			.lock()
			.expect("lock")
			.retain(|(o, l, _)| !(*o == owner && *l == login));
		Ok(())
	}
}

/// "Encrypts" by prefixing the context — enough to check that contexts are honoured.
pub(crate) struct FakeVault;

impl SecretVault for FakeVault {
	fn seal(&self, plaintext: &str, context: &[u8]) -> Result<SealedSecret> {
		Ok(SealedSecret([context, b"|", plaintext.as_bytes()].concat()))
	}

	fn open(&self, sealed: &SealedSecret, context: &[u8]) -> Result<String> {
		let rest = sealed
			.0
			.strip_prefix(context)
			.and_then(|r| r.strip_prefix(b"|"))
			.ok_or(Error::Crypto)?;
		String::from_utf8(rest.to_vec()).map_err(|_| Error::Crypto)
	}
}

/// Microsoft Entra: numbers its tokens and says who asked. A refresh token `gone` doesn't count any more.
pub(crate) struct FakeEntra {
	pub(crate) asked: Mutex<Vec<String>>,
	/// A permit lets one person in.
	pub(crate) signs_in: std::sync::Arc<tokio::sync::Semaphore>,
	pub(crate) down: std::sync::atomic::AtomicBool,
}

impl Default for FakeEntra {
	fn default() -> Self {
		Self {
			asked: Mutex::default(),
			signs_in: std::sync::Arc::new(tokio::sync::Semaphore::new(0)),
			down: std::sync::atomic::AtomicBool::default(),
		}
	}
}

impl FakeEntra {
	fn token(&self, who: String, refresh: Option<&str>) -> Result<EntraToken> {
		if self.down.load(Ordering::Relaxed) {
			return Err(Error::Connection("no answer".into()));
		}
		let mut asked = self.asked.lock().expect("lock");
		asked.push(who);
		Ok(EntraToken {
			access: Secret(format!("access {}", asked.len())),
			lasts: std::time::Duration::from_hours(1),
			refresh: refresh.map(|r| Secret(r.to_owned())),
		})
	}
}

#[async_trait]
impl EntraService for FakeEntra {
	async fn program(&self, place: &EntraPlace, client_id: &str, secret: &Secret) -> Result<EntraToken> {
		self.token(format!("{client_id} {} {}", secret.expose(), place.directory), None)
	}

	async fn machine(&self, _cloud: Cloud, client_id: Option<&str>) -> Result<EntraToken> {
		self.token(format!("machine {client_id:?}"), None)
	}

	async fn refresh(&self, _place: &EntraPlace, refresh: &Secret) -> Result<EntraToken> {
		if refresh.expose() == "gone" {
			return Err(Error::EntraSignIn);
		}
		self.token(format!("refresh {}", refresh.expose()), Some("refresh 2"))
	}

	async fn start(&self, _place: &EntraPlace, account: &str, _way: EntraWay) -> Result<StartedSignIn> {
		let token = self.token(format!("start {account}"), Some("refresh 1"));
		let signs_in = std::sync::Arc::clone(&self.signs_in);
		Ok(StartedSignIn {
			prompt: Prompt::Code {
				code: "ABCD".into(),
				url: "https://microsoft.com/devicelogin".into(),
				minutes: 15,
			},
			token: Box::pin(async move {
				signs_in.acquire().await.expect("open").forget();
				token
			}),
		})
	}
}

/// Records connect requests; sessions report a fixed server.
#[derive(Default)]
pub(crate) struct FakeFactory(pub(crate) Mutex<Vec<ConnectRequest>>);

pub(crate) struct FakeSession;

#[async_trait]
impl SqlSession for FakeSession {
	async fn query(&mut self, _sql: &str, _params: &[(&str, SqlParam)], _max_rows: usize) -> Result<Vec<Rows>> {
		Ok(Vec::new())
	}

	async fn server_info(&mut self) -> Result<ServerInfo> {
		Ok(ServerInfo {
			server_name: "fake".into(),
			product_version: "17.0.1.0".into(),
			major_version: 17,
			edition: "Developer".into(),
			engine: Engine::SqlServer,
			product_level: "RTM".into(),
			host_platform: "Linux".into(),
			login: "sa".into(),
		})
	}

	async fn execute(
		&mut self,
		_sql: &str,
		_max_rows: u64,
		_cancel: &CancellationToken,
		_sink: &mut dyn QuerySink,
	) -> Result<BatchOutcome> {
		Ok(BatchOutcome::default())
	}

	async fn prepare_query_window(&mut self) -> Result<ServerSession> {
		Ok(ServerSession {
			spid: 51,
			login_time: "2026-01-01 00:00:00.000".into(),
		})
	}

	async fn open_transactions(&mut self) -> Result<Option<u32>> {
		Ok(Some(0))
	}

	async fn kill(&mut self, _target: &ServerSession) -> Result<bool> {
		Ok(true)
	}

	fn database(&self) -> String {
		"master".into()
	}

	fn is_broken(&self) -> bool {
		false
	}

	async fn close(self: Box<Self>) {}
}

#[async_trait]
impl SqlSessionFactory for FakeFactory {
	async fn open(&self, request: ConnectRequest) -> Result<Box<dyn SqlSession>> {
		self.0.lock().expect("lock").push(request);
		Ok(Box::new(FakeSession))
	}
}

/// The audit trail, in memory.
#[derive(Default)]
pub(crate) struct MemTrail(pub(crate) Mutex<Vec<crate::ports::AuditEntry>>);

#[async_trait]
impl crate::ports::AuditTrail for MemTrail {
	async fn append(&self, entries: Vec<crate::ports::AuditEntry>) -> Result<()> {
		self.0.lock().expect("lock").extend(entries);
		Ok(())
	}

	async fn page(&self, query: crate::ports::AuditQuery) -> Result<Vec<crate::ports::StoredAudit>> {
		let all = self.0.lock().expect("lock");
		Ok(
			all
				.iter()
				.enumerate()
				.map(|(i, e)| (u64::try_from(i).expect("seq") + 1, e))
				.rev()
				.filter(|(seq, e)| {
					let text = query.text.to_ascii_lowercase();
					let has = |field: &str| field.to_ascii_lowercase().contains(&text);
					query.before.is_none_or(|b| *seq < b)
						&& (text.is_empty() || has(&e.user) || has(&e.action) || has(&e.details))
				})
				.take(usize::try_from(query.limit).expect("limit"))
				.map(|(seq, e)| crate::ports::StoredAudit { seq, entry: e.clone() })
				.collect(),
		)
	}

	async fn prune(&self, before: Timestamp, keep: u64) -> Result<u64> {
		let mut all = self.0.lock().expect("lock");
		let n = all.len();
		all.retain(|e| e.at >= before);
		let over = all.len().saturating_sub(usize::try_from(keep).unwrap_or(usize::MAX));
		all.drain(..over);
		Ok(u64::try_from(n - all.len()).expect("count"))
	}
}
