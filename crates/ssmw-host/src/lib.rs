//! One way to start SSMW, for the web product and for the desktop app.
//!
//! [`start`] takes a listener and a [`HostConfig`], opens the data folder and serves the screens until it is stopped.
//! It reads no command line and no environment: the product says where things are and who may sign in.

pub mod audit;
pub mod key;
pub mod logging;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use crate::key::KEY_FILE;
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request};
pub use axum::http::HeaderName;
use axum::serve::{IncomingStream, Listener};
use ssmw_adapter_crypto::{Argon2Hasher, KeySource, OsIds, PassphraseBundle, SystemClock, Vault};
use ssmw_adapter_entra::EntraClient;
pub use ssmw_adapter_entra::EntraOptions;
use ssmw_adapter_http::{Door, HttpConfig, Services, Stop, router};
use ssmw_adapter_mssql::{MssqlBrowser, MssqlFactory, in_container};
use ssmw_adapter_oidc::OidcClient;
pub use ssmw_adapter_oidc::OidcOptions;
use ssmw_adapter_sqlite::SqliteStore;
use ssmw_application::agent::Agent;
use ssmw_application::audit::{AuditLog, AuditRecorder};
use ssmw_application::auth::{Auth, AuthDeps, AuthMode, SessionPolicy, SingleSignOn};
pub use ssmw_application::auth::{Bootstrap, ServiceRules};
use ssmw_application::backups::Backups;
use ssmw_application::catalog::Catalog;
use ssmw_application::connections::Connections;
use ssmw_application::diagnostics::Diagnostics;
use ssmw_application::entra::{Entra, WithTokens};
use ssmw_application::explorer::Explorer;
use ssmw_application::ports::{IdGenerator as _, QueryHistory, SecretVault, SqlSessionFactory};
use ssmw_application::queries::{HistoryOff, QueryDeps, QueryLimits, QueryService};
use ssmw_application::scripts::Scripts;
use ssmw_application::server_admin::ServerAdmin;
use ssmw_application::settings::Settings;
use ssmw_application::shares::Shares;
use ssmw_application::targets::{Cidr, TargetPolicy};
use ssmw_application::transfer::Transfer;
use ssmw_domain::Secret;
use ssmw_domain::audit::AuditLevel;
use ssmw_domain::connection::{Offers, OwnUser};
use ssmw_domain::identity::Role;
use ssmw_protocol::ServerInfo;
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

mod embedded {
	include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

/// The version both products share.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Build identifier (git SHA in CI, `dev` locally).
pub const BUILD: &str = match option_env!("SSMW_BUILD") {
	Some(b) => b,
	None => "dev",
};
/// SSMW's own database in the data folder.
pub const DATABASE_FILE: &str = "ssmw.db";

/// Where the key to the saved passwords is.
#[derive(Clone)]
pub enum VaultKey {
	/// In the data folder, made at the first start.
	File,
	/// Kept somewhere else: base64 of 32 bytes, and what messages call that place.
	Given {
		text: Zeroizing<String>,
		place: &'static str,
	},
}

/// A new key as text, for [`VaultKey::Given`].
pub fn new_vault_key() -> Result<Zeroizing<String>, String> {
	Vault::new_key_text().map_err(|e| e.to_string())
}

impl std::fmt::Debug for VaultKey {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::File => f.write_str("File"),
			Self::Given { place, .. } => f.debug_struct("Given").field("place", place).finish_non_exhaustive(),
		}
	}
}

/// The administrator made on the first start: name and password (none behind a proxy).
#[derive(Debug, Clone)]
pub struct FirstAdmin {
	pub username: String,
	pub password: Secret,
}

/// Who may use SSMW.
#[derive(Debug, Clone)]
pub enum SignIn {
	/// Off: whoever reaches SSMW is its only user.
	Off,
	/// SSMW's own accounts.
	Accounts { first_admin: Option<FirstAdmin> },
	/// A reverse proxy signs people in and names them in a header, which only `trusted` addresses may send.
	Proxy {
		header: HeaderName,
		trusted: Vec<Cidr>,
		first_admin: Option<FirstAdmin>,
		/// The role of accounts made for people SSMW doesn't know yet; none: they are refused.
		new_users: Option<Role>,
	},
	/// A service people have an account at (OIDC). Administrators can have a password as well.
	Service {
		service: OidcOptions,
		/// What the sign-in page calls it.
		name: String,
		rules: ServiceRules,
		first_admin: Option<FirstAdmin>,
	},
	/// Whoever is signed in to the computer, through the windows of the app that starts SSMW: nothing else is answered
	/// ([`Running::window_address`]).
	OwnWindows,
}

impl SignIn {
	const fn mode(&self) -> AuthMode {
		match self {
			Self::Off | Self::OwnWindows => AuthMode::None,
			Self::Accounts { .. } => AuthMode::Local,
			Self::Proxy { .. } => AuthMode::Proxy,
			Self::Service { .. } => AuthMode::Service,
		}
	}

	fn first_admin(&self) -> Option<(&str, &str)> {
		let (Self::Accounts { first_admin } | Self::Proxy { first_admin, .. } | Self::Service { first_admin, .. }) = self
		else {
			return None;
		};
		first_admin.as_ref().map(|a| (a.username.as_str(), a.password.expose()))
	}
}

/// Everything a product decides about its SSMW.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools, reason = "settings, each on its own")]
pub struct HostConfig {
	/// SSMW's own data (SQLite file, key file, lock). Made when missing, closed to other users of the computer.
	pub data_dir: PathBuf,
	pub vault_key: VaultKey,
	pub sign_in: SignIn,
	/// Everyone acts as a reader.
	pub read_only: bool,
	/// The address people open, when it isn't the listener's.
	pub public_origin: Option<String>,
	/// Mark the session cookie `Secure`.
	pub secure_cookies: bool,
	/// SQL Servers SSMW may connect to.
	pub targets: TargetPolicy,
	/// Where connections to `localhost` go instead ([`container_loopback`]).
	pub loopback_alias: Option<String>,
	pub audit: AuditLevel,
	/// Days the audit trail keeps an entry; 0: for good.
	pub audit_keep_days: u32,
	/// Whether each user's query history is kept. Off deletes what is there.
	pub query_history: bool,
	/// Folders both SQL Server and SSMW reach.
	pub shares: Shares,
	pub max_upload_bytes: u64,
	/// Most rows a query window keeps for one result set.
	pub max_rows: u64,
	/// How long a script may run.
	pub query_timeout: Option<Duration>,
	/// How long a page's connections wait for it to come back.
	pub session_grace: Duration,
	/// How people sign in to Microsoft Entra.
	pub entra: EntraOptions,
	/// Whether every login may sign in as the computer SSMW runs on (Azure's managed identity).
	pub managed_identity: bool,
	/// Whether every login may sign in as SSMW's own Windows account (Kerberos, from a keytab).
	pub kerberos: bool,
	/// Turns `/metrics` on, for whoever shows it.
	pub metrics_token: Option<Secret>,
}

impl HostConfig {
	/// The defaults of both products, for a data folder.
	pub fn new(data_dir: PathBuf) -> Self {
		Self {
			data_dir,
			vault_key: VaultKey::File,
			sign_in: SignIn::Off,
			read_only: false,
			public_origin: None,
			secure_cookies: false,
			targets: TargetPolicy::default(),
			loopback_alias: None,
			audit: AuditLevel::Admin,
			audit_keep_days: 90,
			query_history: true,
			shares: Shares::default(),
			max_upload_bytes: 20_480 * 1_048_576,
			max_rows: 10_000_000,
			query_timeout: None,
			session_grace: Duration::from_secs(300),
			entra: EntraOptions::default(),
			managed_identity: false,
			kerberos: false,
			metrics_token: None,
		}
	}
}

/// `localhost` as seen from inside a container: the computer the container runs on. `None` outside of one.
pub fn container_loopback() -> Option<String> {
	in_container().then(|| "host.docker.internal".to_owned())
}

/// A running SSMW.
#[derive(Debug)]
pub struct Running {
	addr: SocketAddr,
	bootstrap: Bootstrap,
	stop: StopHandle,
	door: Option<Arc<Door>>,
	served: JoinHandle<Result<(), String>>,
	/// The data folder is this SSMW's until it has stopped.
	_hold: key::Hold,
}

/// Stops a running SSMW from anywhere.
#[derive(Debug, Clone)]
pub struct StopHandle(Stop);

impl StopHandle {
	/// Takes no more requests and closes every page's SQL Server connections; [`Running::wait`] then returns.
	pub fn stop(&self) {
		self.0.begin();
	}
}

impl Running {
	pub const fn addr(&self) -> SocketAddr {
		self.addr
	}

	/// The address for one new window with [`SignIn::OwnWindows`]. It lets one window in, once: never log or keep it.
	pub fn window_address(&self) -> Option<String> {
		self.door.as_ref().map(|door| door.ticket())
	}

	/// What the start did about accounts.
	pub const fn bootstrap(&self) -> &Bootstrap {
		&self.bootstrap
	}

	pub fn stop_handle(&self) -> StopHandle {
		self.stop.clone()
	}

	/// Until it has stopped: by [`StopHandle::stop`], or because serving failed.
	pub async fn wait(self) -> Result<(), String> {
		let served = self.served.await.map_err(|e| e.to_string())?;
		// Sockets outlive the server that accepted them. A script that doesn't end must not keep the program open.
		if tokio::time::timeout(LAST_CALLS, self.stop.0.finished()).await.is_err() {
			tracing::warn!("some connections did not close in time");
		}
		audit::flush().await;
		served
	}
}

/// How long stopping waits for the pages' connections to close.
const LAST_CALLS: Duration = Duration::from_secs(5);

/// Opens the data folder and serves SSMW on `listener`: a [`tokio::net::TcpListener`], or one that speaks TLS.
pub async fn start<L>(listener: L, config: HostConfig) -> Result<Running, String>
where
	L: Listener<Addr = SocketAddr>,
	L::Io: Send,
{
	if config.kerberos && cfg!(target_env = "musl") {
		return Err("SSMW_KERBEROS needs the image with Kerberos in it (its tags end in `-kerberos`)".into());
	}
	let addr = listener.local_addr().map_err(|e| e.to_string())?;
	make_private(&config.data_dir)?;
	let hold = key::hold(&config.data_dir)?;
	let (services, bootstrap) = prepare(&config).await?;
	if config.read_only {
		tracing::info!("read-only: everyone acts as a reader");
	}

	let stop = Stop::default();
	tokio::spawn(purge_sessions(Arc::clone(&services.auth), stop.clone()));
	let door = matches!(config.sign_in, SignIn::OwnWindows).then(|| Arc::new(Door::new(addr, random_text)));
	let (trusted_proxies, proxy_user_header) = match config.sign_in {
		SignIn::Proxy { header, trusted, .. } => (trusted, Some(header)),
		_ => (Vec::new(), None),
	};
	let app = router(
		HttpConfig {
			public_origin: config.public_origin,
			secure_cookies: config.secure_cookies,
			server_info: ServerInfo {
				version: VERSION.to_owned(),
				build: BUILD.to_owned(),
				offers: Offers {
					own_user: if door.is_some() {
						Some(ssmw_adapter_mssql::own_user())
					} else {
						config.kerberos.then_some(OwnUser::Service)
					},
					managed_identity: config.managed_identity,
				},
			},
			assets: &embedded::ASSETS,
			csp_script_hashes: embedded::CSP_SCRIPT_HASHES,
			trusted_proxies,
			proxy_user_header,
			max_upload_bytes: config.max_upload_bytes,
			keepalive: ssmw_adapter_http::Keepalive::default(),
			session_grace: config.session_grace,
			stop: stop.clone(),
			metrics_token: config.metrics_token,
			door: door.clone(),
		},
		services,
	);
	let stopping = stop.clone();
	let served = tokio::spawn(async move {
		let app = app.layer(axum::middleware::map_request(from_peer));
		axum::serve(Any(listener), app.into_make_service_with_connect_info::<Peer>())
			.with_graceful_shutdown(async move { stopping.begun().await })
			.await
			.map_err(|e| e.to_string())
	});
	Ok(Running {
		addr,
		bootstrap,
		stop: StopHandle(stop),
		door,
		served,
		_hold: hold,
	})
}

/// Who calls, whatever kind of listener took the connection.
#[derive(Debug, Clone, Copy)]
struct Peer(SocketAddr);

/// Any of them, as a type of this crate: what a caller's address is can only be said for one's own types.
struct Any<L>(L);

impl<L: Listener<Addr = SocketAddr>> Listener for Any<L> {
	type Io = L::Io;
	type Addr = SocketAddr;

	async fn accept(&mut self) -> (Self::Io, Self::Addr) {
		self.0.accept().await
	}

	fn local_addr(&self) -> std::io::Result<Self::Addr> {
		self.0.local_addr()
	}
}

impl<L: Listener<Addr = SocketAddr>> Connected<IncomingStream<'_, Any<L>>> for Peer {
	fn connect_info(stream: IncomingStream<'_, Any<L>>) -> Self {
		Self(*stream.remote_addr())
	}
}

async fn from_peer(ConnectInfo(Peer(from)): ConnectInfo<Peer>, mut request: Request) -> Request {
	request.extensions_mut().insert(ConnectInfo(from));
	request
}

/// 256 random bits as text.
fn random_text() -> String {
	format!("{:032x}{:032x}", OsIds.new_id().as_u128(), OsIds.new_id().as_u128())
}

/// Makes the data folder, for this user of the computer only.
fn make_private(data_dir: &std::path::Path) -> Result<(), String> {
	std::fs::create_dir_all(data_dir).map_err(|e| format!("cannot create {}: {e}", data_dir.display()))?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		if let Err(err) = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700)) {
			tracing::warn!(%err, "could not restrict permissions of the data directory");
		}
	}
	Ok(())
}

/// Drops expired sign-in sessions, every hour.
async fn purge_sessions(auth: Arc<Auth>, stop: Stop) {
	let mut every = tokio::time::interval(Duration::from_hours(1));
	loop {
		tokio::select! {
			_ = every.tick() => {}
			() = stop.begun() => return,
		}
		if let Err(err) = auth.purge_expired().await {
			tracing::warn!(%err, "session cleanup failed");
		}
	}
}

/// SSMW's own sign-in, as configured.
fn sign_in(config: &HostConfig, store: &Arc<SqliteStore>, vault: &Arc<dyn SecretVault>) -> Result<Auth, String> {
	let new_users = match &config.sign_in {
		SignIn::Proxy { new_users, .. } => *new_users,
		_ => None,
	};
	let auth = Auth::new(
		config.sign_in.mode(),
		SessionPolicy::default(),
		AuthDeps {
			users: store.clone(),
			sessions: store.clone(),
			tokens: store.clone(),
			hasher: Arc::new(Argon2Hasher::default()),
			clock: Arc::new(SystemClock),
			ids: Arc::new(OsIds),
		},
	)
	.with_new_proxy_users(new_users)
	.with_read_only(config.read_only);
	let SignIn::Service {
		service, name, rules, ..
	} = &config.sign_in
	else {
		return Ok(auth);
	};
	let origin = config
		.public_origin
		.as_deref()
		.ok_or("signing in with a service needs the address people open: it sends them back there")?;
	let back = format!("{}{}", origin.trim_end_matches('/'), ssmw_protocol::http::SERVICE_BACK);
	let client = Arc::new(OidcClient::new(service.clone()).map_err(|e| format!("sign-in service: {e}"))?);
	tracing::info!(
		issuer = service.issuer,
		back,
		"sign-in with a service (register this address there)"
	);
	let asked = Arc::clone(&client);
	tokio::spawn(async move {
		// Not a reason to stop: it may start after SSMW, and administrators have passwords.
		if let Err(err) = asked.check().await {
			tracing::warn!(%err, "the sign-in service isn't ready");
		}
	});
	Ok(auth.with_service(SingleSignOn {
		service: client,
		vault: Arc::clone(vault),
		rules: rules.clone(),
		back,
		name: name.clone(),
	}))
}

/// Opens storage and the vault.
async fn open(config: &HostConfig) -> Result<(Arc<SqliteStore>, Arc<dyn SecretVault>), String> {
	let store = Arc::new(SqliteStore::open(&config.data_dir.join(DATABASE_FILE)).map_err(|e| e.to_string())?);
	let given = match &config.vault_key {
		VaultKey::File => None,
		VaultKey::Given { text, place } => Some((text.as_str(), *place)),
	};
	key::settle(&store, &config.data_dir, given.is_some()).await?;
	let (vault, source) = Vault::load(given.map(|(text, _)| text), &config.data_dir.join(key::KEY_FILE))
		.map_err(|e| format!("credential vault: {e}"))?;
	key::check(&store, &vault, given.map(|(_, place)| place)).await?;
	match (source, given) {
		(KeySource::GeneratedFile, _) => {
			tracing::warn!("generated a new credential vault key in the data directory — back it up together with it");
		}
		(_, Some((_, place))) => tracing::info!("credential vault key from {place}"),
		(_, None) => tracing::info!("credential vault key loaded from data directory"),
	}
	Ok((store, Arc::new(vault)))
}

/// Opens storage and the vault, and builds the use cases.
async fn prepare(config: &HostConfig) -> Result<(Services, Bootstrap), String> {
	let (store, vault) = open(config).await?;
	let (recorder, audit) = audit_trail(config, &store, &vault);
	let auth = Arc::new(sign_in(config, &store, &vault)?);
	let catalog = Arc::new(Catalog::new(
		store.clone(),
		vault.clone(),
		Arc::new(SystemClock),
		Arc::new(OsIds),
	));
	let factory = MssqlFactory::new(config.targets.clone(), config.loopback_alias.clone());
	// Only an app of one person signs in as that person.
	let own_user = matches!(config.sign_in, SignIn::OwnWindows);
	let factory = match (own_user, config.kerberos) {
		(true, _) => factory.for_own_user(),
		(false, true) => factory.for_service_account(),
		(false, false) => factory,
	};
	let service = EntraClient::new(config.entra.clone()).map_err(|e| format!("Microsoft Entra: {e}"))?;
	// Its page comes back to this computer, so the browser has to be on it.
	let entra = Arc::new(Entra::new(Arc::new(service), own_user, config.managed_identity));
	let factory: Arc<dyn SqlSessionFactory> = Arc::new(WithTokens::new(Arc::clone(&entra), Arc::new(factory)));
	let connections = Arc::new(Connections::new(
		Arc::clone(&catalog),
		Arc::clone(&factory),
		Arc::clone(&entra),
	));
	let history: Arc<dyn QueryHistory> = if config.query_history {
		store.clone()
	} else {
		// Off means none kept: what earlier runs recorded is deleted too.
		store.purge().await.map_err(|e| format!("query history: {e}"))?;
		tracing::info!("query history is off; stored history deleted");
		Arc::new(HistoryOff)
	};
	for (server, local) in config.shares.server_folders().iter().zip(config.shares.local_folders()) {
		tracing::info!(server = %server, local = %local.display(), "backup share");
	}
	let queries = Arc::new(
		QueryService::new(
			factory,
			QueryDeps {
				history,
				vault: vault.clone(),
				clock: Arc::new(SystemClock),
				ids: Arc::new(OsIds),
			},
		)
		.with_limits(QueryLimits {
			max_rows: config.max_rows,
			timeout: config.query_timeout,
		})
		.with_audit(recorder),
	);
	let bootstrap = auth
		.bootstrap(config.sign_in.first_admin())
		.await
		.map_err(|e| format!("bootstrap: {e}"))?;

	let transfer =
		Arc::new(Transfer::new(Arc::clone(&catalog), Arc::new(PassphraseBundle)).for_own_user(own_user || config.kerberos));
	let settings = Arc::new(Settings::new(store.clone(), Arc::new(SystemClock)));
	let scripts = Arc::new(Scripts::new(store, vault, Arc::new(SystemClock), Arc::new(OsIds)));
	// One adapter answers every SQL Server port.
	let sql_server = Arc::new(MssqlBrowser);
	Ok((
		Services {
			auth,
			catalog,
			connections,
			entra,
			explorer: Arc::new(Explorer::new(sql_server.clone())),
			backups: Arc::new(Backups::new(sql_server.clone())),
			diagnostics: Arc::new(Diagnostics::new(sql_server.clone())),
			agent: Arc::new(Agent::new(sql_server.clone())),
			security: Arc::new(ssmw_application::security::Security::new(sql_server.clone())),
			server_admin: Arc::new(ServerAdmin::new(sql_server.clone(), sql_server)),
			transfer,
			queries,
			scripts,
			settings,
			shares: Arc::new(config.shares.clone()),
			audit,
		},
		bootstrap,
	))
}

/// The audit trail: its recorder and its reader.
fn audit_trail(
	config: &HostConfig,
	store: &Arc<SqliteStore>,
	vault: &Arc<dyn SecretVault>,
) -> (AuditRecorder, Arc<AuditLog>) {
	let (level, keep) = (config.audit, config.audit_keep_days);
	tracing::info!(level = level.code(), keep_days = keep, "audit trail");
	let recorder = audit::start(store, Arc::clone(vault), level, keep);
	(
		recorder,
		Arc::new(AuditLog::new(store.clone(), Arc::clone(vault), level, keep)),
	)
}
