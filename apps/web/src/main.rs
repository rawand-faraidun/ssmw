//! `ssmw` — the SSMW server binary (composition root).

mod audit;
mod config;
mod key;

use std::io::{IsTerminal as _, Read as _};
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use ssmw_adapter_crypto::{Argon2Hasher, KeySource, OsIds, PassphraseBundle, SystemClock, Vault};
use ssmw_adapter_http::{HttpConfig, Services, router};
use ssmw_adapter_mssql::{MssqlBrowser, MssqlFactory, in_container};
use ssmw_adapter_sqlite::SqliteStore;
use ssmw_application::agent::Agent;
use ssmw_application::audit::{AuditLog, AuditRecorder};
use ssmw_application::auth::{Auth, AuthDeps, AuthMode, Bootstrap, SessionPolicy};
use ssmw_application::backups::Backups;
use ssmw_application::catalog::Catalog;
use ssmw_application::connections::Connections;
use ssmw_application::diagnostics::Diagnostics;
use ssmw_application::explorer::Explorer;
use ssmw_application::ports::{QueryHistory, SecretVault, SqlSessionFactory};
use ssmw_application::queries::{HistoryOff, QueryDeps, QueryLimits, QueryService};
use ssmw_application::scripts::Scripts;
use ssmw_application::server_admin::ServerAdmin;
use ssmw_application::settings::Settings;
use ssmw_application::targets::TargetPolicy;
use ssmw_application::transfer::Transfer;
use ssmw_domain::Secret;
use ssmw_domain::identity::Role;
use ssmw_protocol::ServerInfo;
use tokio::net::TcpListener;

use crate::config::{AdminAction, AdminArgs, AuthModeArg, Cli, Command, LogFormat, RoleArg, ServeArgs};
use ssmw_application::audit::TARGET as AUDIT;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod embedded {
	include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

/// Version shown in the UI and `--version`.
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Build identifier (git SHA in CI, `dev` locally).
const BUILD: &str = match option_env!("SSMW_BUILD") {
	Some(b) => b,
	None => "dev",
};

fn main() -> ExitCode {
	let cli = Cli::parse();
	match cli.command.unwrap_or_default() {
		Command::Serve(args) => serve(*args),
		Command::Healthcheck { url } => healthcheck(&url),
		Command::Admin(args) => admin(args),
	}
}

/// `ssmw admin …`: account changes from the host, on the server's data directory (the running server sees them at
/// once: they share the SQLite file).
#[allow(clippy::print_stdout, reason = "the command's answer")]
fn admin(args: AdminArgs) -> ExitCode {
	// The audit lines go to stderr: stdout is the answer (a made-up password), for scripts. And into the trail.
	{
		use tracing_subscriber::Layer as _;
		use tracing_subscriber::layer::SubscriberExt as _;
		use tracing_subscriber::util::SubscriberInitExt as _;
		tracing_subscriber::registry()
			.with(
				tracing_subscriber::fmt::layer()
					.with_writer(std::io::stderr)
					.with_target(false)
					.with_filter(tracing_subscriber::EnvFilter::new("warn,audit=info")),
			)
			.with(audit::AuditLayer::filtered())
			.init();
	}
	let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
		Ok(rt) => rt,
		Err(err) => {
			eprintln!("cannot start runtime: {err}");
			return ExitCode::FAILURE;
		}
	};
	let result = runtime.block_on(async {
		let result = run_admin(args).await;
		audit::flush().await;
		result
	});
	match result {
		Ok(message) => {
			println!("{message}");
			ExitCode::SUCCESS
		}
		Err(err) => {
			eprintln!("ssmw admin: {err}");
			ExitCode::FAILURE
		}
	}
}

async fn run_admin(args: AdminArgs) -> Result<String, String> {
	let db = args.data_dir.join("ssmw.db");
	// Not through a link: run as root, opening it would chmod and write wherever the link points.
	match std::fs::symlink_metadata(&db) {
		Ok(meta) if meta.file_type().is_file() => {}
		Ok(_) => return Err(format!("{} is not a plain file", db.display())),
		Err(_) => {
			return Err(format!(
				"no SSMW data in {} (set SSMW_DATA_DIR)",
				args.data_dir.display()
			));
		}
	}
	if let AdminAction::RotateKey {
		secret_key,
		new_key_stdin,
	} = &args.action
	{
		return rotate_key(&args, secret_key.as_deref(), *new_key_stdin).await;
	}
	let store = Arc::new(SqliteStore::open(&db).map_err(|e| e.to_string())?);
	audit::start_console(&store, args.audit);
	let auth = Auth::new(
		AuthMode::Local,
		SessionPolicy::default(),
		AuthDeps {
			users: store.clone(),
			sessions: store,
			hasher: Arc::new(Argon2Hasher::default()),
			clock: Arc::new(SystemClock),
			ids: Arc::new(OsIds),
		},
	);
	// Piped in, or made up: 24 hex digits (96 random bits).
	let password = |from_stdin: bool| -> Result<(Secret, bool), String> {
		if !from_stdin {
			return Ok((Secret(auth.random_token()[..24].to_owned()), true));
		}
		let stdin = std::io::stdin();
		if stdin.is_terminal() {
			return Err(
				"--password-stdin reads a pipe (typed here, the password would show); leave it out for a made-up one".into(),
			);
		}
		let mut line = Secret(String::new());
		std::io::BufRead::read_line(&mut stdin.lock().take(4_097), &mut line.0)
			.map_err(|e| format!("reading the password: {e}"))?;
		let end = line.0.trim_end_matches(['\r', '\n']).len();
		line.0.truncate(end);
		Ok((line, false))
	};
	let (user, (secret, made_up)) = match args.action {
		AdminAction::ResetPassword {
			username,
			password_stdin,
			enable,
		} => {
			let (secret, made_up) = password(password_stdin)?;
			let user = auth
				.console_reset_password(&username, secret.expose(), enable)
				.await
				.map_err(|e| match e {
					ssmw_application::Error::NotFound => format!("there is no user named {username}"),
					e => e.to_string(),
				})?;
			(user, (secret, made_up))
		}
		AdminAction::CreateUser {
			username,
			role,
			display_name,
			password_stdin,
		} => {
			let (secret, made_up) = password(password_stdin)?;
			let role = match role {
				RoleArg::Reader => Role::Reader,
				RoleArg::Operator => Role::Operator,
				RoleArg::Admin => Role::Admin,
			};
			let user = auth
				.console_create_user(&username, &display_name, role, secret.expose())
				.await
				.map_err(|e| e.to_string())?;
			(user, (secret, made_up))
		}
		AdminAction::RotateKey { .. } => unreachable!("handled above"),
	};
	let name = user.username.as_str();
	if user.disabled {
		eprintln!("{name} is disabled and can't sign in: add --enable to let them in again");
	}
	Ok(if made_up {
		format!(
			"{name}: password set to {} (shown once; change it in Settings → Account right after signing in)",
			secret.expose()
		)
	} else {
		format!("{name}: password set")
	})
}

/// `ssmw admin rotate-key`, into the audit trail.
async fn rotate_key(args: &AdminArgs, secret_key: Option<&str>, new_key_stdin: bool) -> Result<String, String> {
	let rotated = key::rotate(&args.data_dir, secret_key, new_key_stdin).await;
	// Only now the database is opened for the trail: the rotation holds the data directory's lock while it works.
	if let Ok(store) = SqliteStore::open(&args.data_dir.join("ssmw.db")) {
		audit::start_console(&Arc::new(store), args.audit);
	}
	match &rotated {
		Ok(_) => tracing::info!(target: AUDIT, user = "console", "vault key rotated"),
		Err(error) => tracing::warn!(target: AUDIT, user = "console", error, "vault key rotation: refused"),
	}
	rotated
}

fn serve(args: ServeArgs) -> ExitCode {
	init_tracing(&args.log, args.log_format);
	let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
		Ok(rt) => rt,
		Err(err) => {
			eprintln!("failed to start async runtime: {err}");
			return ExitCode::FAILURE;
		}
	};
	match runtime.block_on(run(args)) {
		Ok(()) => ExitCode::SUCCESS,
		Err(err) => {
			tracing::error!("{err}");
			ExitCode::FAILURE
		}
	}
}

async fn run(args: ServeArgs) -> Result<(), String> {
	let mode = match args.auth_mode {
		AuthModeArg::Local => AuthMode::Local,
		AuthModeArg::None => AuthMode::None,
		AuthModeArg::Proxy => AuthMode::Proxy,
	};
	if mode == AuthMode::Local && args.admin_user.is_some() && args.admin_password.is_none() {
		return Err("SSMW_ADMIN_USER needs SSMW_ADMIN_PASSWORD (only behind a proxy has an account no password)".into());
	}
	let trusted_proxies = ssmw_application::targets::Cidr::parse_list(&args.trusted_proxies)
		.map_err(|e| format!("SSMW_TRUSTED_PROXIES: {e}"))?;
	let proxy_user_header = proxy_header(&args, mode, &trusted_proxies)?;

	let (services, bootstrap) = prepare(&args, mode).await?;
	let auth = Arc::clone(&services.auth);

	let listener = TcpListener::bind(args.bind)
		.await
		.map_err(|e| format!("cannot listen on {}: {e}", args.bind))?;
	let addr = listener.local_addr().map_err(|e| e.to_string())?;
	let base = args.public_url.clone().unwrap_or_else(|| format!("http://{addr}"));
	match bootstrap {
		Bootstrap::Ready => {}
		Bootstrap::AdminCreated(user) => tracing::info!(user = user.as_str(), "created administrator from SSMW_ADMIN_USER"),
		Bootstrap::SetupToken(token) => {
			tracing::warn!("no SSMW account exists yet — finish setup at {base}/setup?token={token}");
		}
	}
	if args.read_only {
		tracing::info!("read-only (SSMW_READ_ONLY): everyone acts as a reader");
	}
	if mode == AuthMode::None {
		tracing::warn!(
			"sign-in is off (SSMW_AUTH_MODE=none): anyone who can reach {addr} can use SSMW and its saved servers. \
			 Publish the port only on 127.0.0.1, or set SSMW_AUTH_MODE=local"
		);
	}

	let purge = Arc::clone(&auth);
	tokio::spawn(async move {
		let mut every = tokio::time::interval(Duration::from_secs(3600));
		loop {
			every.tick().await;
			if let Err(err) = purge.purge_expired().await {
				tracing::warn!(%err, "session cleanup failed");
			}
		}
	});

	let secure_cookies = args.secure_cookies.unwrap_or_else(|| base.starts_with("https://"));
	if let Some(name) = &proxy_user_header {
		tracing::info!(
			"sign-in by a proxy (SSMW_AUTH_MODE=proxy): the {name} header names the user, believed only from \
			 SSMW_TRUSTED_PROXIES"
		);
	}
	let app = router(
		HttpConfig {
			public_origin: args.public_url.clone(),
			secure_cookies,
			server_info: ServerInfo {
				version: VERSION.to_owned(),
				build: BUILD.to_owned(),
			},
			assets: embedded::ASSETS,
			csp_script_hashes: embedded::CSP_SCRIPT_HASHES,
			trusted_proxies,
			proxy_user_header,
			max_upload_bytes: args.max_upload_mb.saturating_mul(1_048_576),
			keepalive: ssmw_adapter_http::Keepalive::default(),
			session_grace: Duration::from_secs(args.session_grace),
		},
		services,
	);
	tracing::info!(version = VERSION, build = BUILD, %addr, "ssmw listening on {base}");
	let served = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
		.with_graceful_shutdown(shutdown_signal())
		.await
		.map_err(|e| e.to_string());
	audit::flush().await;
	served
}

/// `SSMW_AUTH_MODE=proxy`: the header that names the user, after checking what would let anyone else name one.
fn proxy_header(
	args: &ServeArgs,
	mode: AuthMode,
	trusted: &[ssmw_application::targets::Cidr],
) -> Result<Option<axum::http::HeaderName>, String> {
	if mode != AuthMode::Proxy {
		return Ok(None);
	}
	let name = axum::http::HeaderName::from_bytes(args.proxy_user_header.trim().as_bytes()).map_err(|_| {
		format!(
			"SSMW_PROXY_USER_HEADER: `{}` is not a header name",
			args.proxy_user_header
		)
	})?;
	// Headers a browser sets or a proxy passes along on its own can't name the user.
	let reserved = [
		"host",
		"cookie",
		"authorization",
		"connection",
		"origin",
		"referer",
		"user-agent",
	];
	if reserved.contains(&name.as_str())
		|| name.as_str().starts_with("x-forwarded-for")
		|| name.as_str().starts_with("sec-")
	{
		return Err(format!("SSMW_PROXY_USER_HEADER: {name} can't name the user"));
	}
	if trusted.is_empty() {
		return Err(format!(
			"SSMW_AUTH_MODE=proxy needs SSMW_TRUSTED_PROXIES: the proxy's addresses, the only ones whose {name} header \
			 SSMW believes"
		));
	}
	if trusted.iter().any(|net| net.prefix() == 0) {
		return Err(
			"SSMW_TRUSTED_PROXIES: with SSMW_AUTH_MODE=proxy, list the proxy's own address, not every address".into(),
		);
	}
	if trusted
		.iter()
		.any(|net| net.prefix() < if net.is_ipv4() { 24 } else { 64 })
	{
		tracing::warn!(
			"SSMW_TRUSTED_PROXIES trusts a wide network: anything in it can name any user. List the proxy's own address"
		);
	}
	if args.public_url.is_none() {
		return Err("SSMW_AUTH_MODE=proxy needs SSMW_PUBLIC_URL (the address people open), for the origin checks".into());
	}
	Ok(Some(name))
}

/// SSMW's own sign-in, as configured.
fn sign_in(args: &ServeArgs, mode: AuthMode, store: &Arc<SqliteStore>) -> Auth {
	Auth::new(
		mode,
		SessionPolicy::default(),
		AuthDeps {
			users: store.clone(),
			sessions: store.clone(),
			hasher: Arc::new(Argon2Hasher::default()),
			clock: Arc::new(SystemClock),
			ids: Arc::new(OsIds),
		},
	)
	.with_new_proxy_users(args.new_proxy_users())
	.with_read_only(args.read_only)
}

/// Opens storage and the vault, and builds the use cases.
async fn prepare(args: &ServeArgs, mode: AuthMode) -> Result<(Services, Bootstrap), String> {
	std::fs::create_dir_all(&args.data_dir).map_err(|e| format!("cannot create {}: {e}", args.data_dir.display()))?;
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		if let Err(err) = std::fs::set_permissions(&args.data_dir, std::fs::Permissions::from_mode(0o700)) {
			tracing::warn!(%err, "could not restrict permissions of the data directory");
		}
	}
	key::hold(&args.data_dir)?;
	let store = Arc::new(SqliteStore::open(&args.data_dir.join("ssmw.db")).map_err(|e| e.to_string())?);
	key::settle(&store, &args.data_dir, args.secret_key.as_deref()).await?;
	let (vault, key_source) = Vault::load(args.secret_key.as_deref(), &args.data_dir.join(key::KEY_FILE))
		.map_err(|e| format!("credential vault: {e}"))?;
	key::check(&store, &vault, key_source == KeySource::Environment).await?;
	match key_source {
		KeySource::Environment => tracing::info!("credential vault key from SSMW_SECRET_KEY"),
		KeySource::ExistingFile => tracing::info!("credential vault key loaded from data directory"),
		KeySource::GeneratedFile => {
			tracing::warn!("generated a new credential vault key in the data directory — back it up together with it");
		}
	}
	let vault: Arc<dyn SecretVault> = Arc::new(vault);
	let (recorder, audit) = audit_trail(args, &store, &vault);

	let auth = Arc::new(sign_in(args, mode, &store));
	let policy = TargetPolicy::parse(&args.allowed_targets).map_err(|e| format!("SSMW_ALLOWED_TARGETS: {e}"))?;
	let catalog = Arc::new(Catalog::new(
		store.clone(),
		vault.clone(),
		Arc::new(SystemClock),
		Arc::new(OsIds),
	));
	let factory: Arc<dyn SqlSessionFactory> = Arc::new(MssqlFactory::new(policy, loopback_alias(args)));
	let connections = Arc::new(Connections::new(Arc::clone(&catalog), Arc::clone(&factory)));
	let history: Arc<dyn QueryHistory> = if args.query_history {
		store.clone()
	} else {
		// Off means none kept: what earlier runs recorded is deleted too.
		store.purge().await.map_err(|e| format!("query history: {e}"))?;
		tracing::info!("query history is off (SSMW_QUERY_HISTORY); stored history deleted");
		Arc::new(HistoryOff)
	};
	let shares =
		ssmw_application::shares::parse_shares(&args.backup_shares).map_err(|e| format!("SSMW_BACKUP_SHARES: {e}"))?;
	let shares = ssmw_application::shares::Shares::checked(shares).map_err(|e| format!("SSMW_BACKUP_SHARES: {e}"))?;
	for (server, local) in shares.server_folders().iter().zip(shares.local_folders()) {
		tracing::info!(server = %server, local = %local.display(), "backup share");
	}
	let shares = Arc::new(shares);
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
			max_rows: args.max_rows,
			timeout: (args.query_timeout > 0).then(|| Duration::from_secs(args.query_timeout)),
		})
		.with_audit(recorder),
	);
	let admin = args.first_admin();
	let bootstrap = auth.bootstrap(admin).await.map_err(|e| format!("bootstrap: {e}"))?;

	let transfer = Arc::new(Transfer::new(Arc::clone(&catalog), Arc::new(PassphraseBundle)));
	let settings = Arc::new(Settings::new(store.clone(), Arc::new(SystemClock)));
	let scripts = Arc::new(Scripts::new(store, vault, Arc::new(SystemClock), Arc::new(OsIds)));
	// One adapter answers every SQL Server port.
	let sql_server = Arc::new(MssqlBrowser);
	Ok((
		Services {
			auth,
			catalog,
			connections,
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
			shares,
			audit,
		},
		bootstrap,
	))
}

/// The audit trail (`SSMW_AUDIT`, `SSMW_AUDIT_KEEP_DAYS`): its recorder and its reader.
fn audit_trail(
	args: &ServeArgs,
	store: &Arc<SqliteStore>,
	vault: &Arc<dyn SecretVault>,
) -> (AuditRecorder, Arc<AuditLog>) {
	let (level, keep) = (args.audit, args.audit_keep_days);
	tracing::info!(
		level = level.code(),
		keep_days = keep,
		"audit trail (SSMW_AUDIT, SSMW_AUDIT_KEEP_DAYS)"
	);
	let recorder = audit::start(store, Arc::clone(vault), level, keep);
	(
		recorder,
		Arc::new(AuditLog::new(store.clone(), Arc::clone(vault), level, keep)),
	)
}

/// `SSMW_LOOPBACK_HOST`, or `host.docker.internal` inside a container.
fn loopback_alias(args: &ServeArgs) -> Option<String> {
	match args.loopback_host.as_deref().map(str::trim) {
		Some("" | "off" | "none") => None,
		Some(host) => Some(host.to_owned()),
		None if in_container() => Some("host.docker.internal".to_owned()),
		None => None,
	}
}

async fn shutdown_signal() {
	let ctrl_c = async {
		let _ = tokio::signal::ctrl_c().await;
	};
	#[cfg(unix)]
	let terminate = async {
		match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
			Ok(mut s) => {
				s.recv().await;
			}
			Err(_) => std::future::pending::<()>().await,
		}
	};
	#[cfg(not(unix))]
	let terminate = std::future::pending::<()>();
	tokio::select! {
		() = ctrl_c => {},
		() = terminate => {},
	}
	tracing::info!("shutdown signal received, draining connections");
}

/// `SSMW_LOG` with SSMW's own defaults, each unless `SSMW_LOG` names it. The audit lines stay on whatever the level (the
/// trail records them either way). SQL Server's driver stays silent: it logs a line per row, and the text of every
/// statement, which can hold passwords.
fn log_filter(asked: &str) -> String {
	let mut filter = asked.to_owned();
	for (target, default) in [("audit", "audit=info"), ("mssql_tds", "mssql_tds=off")] {
		if !asked.contains(target) {
			filter.push(',');
			filter.push_str(default);
		}
	}
	filter
}

fn init_tracing(filter: &str, format: LogFormat) {
	use tracing_subscriber::layer::SubscriberExt as _;
	use tracing_subscriber::util::SubscriberInitExt as _;
	use tracing_subscriber::{EnvFilter, Layer as _};
	let filter = log_filter(filter);
	let filter = EnvFilter::try_new(&filter).unwrap_or_else(|_| EnvFilter::new(log_filter("info")));
	let lines = match format {
		LogFormat::Json => tracing_subscriber::fmt::layer()
			.with_target(false)
			.json()
			.flatten_event(true)
			.boxed(),
		LogFormat::Pretty => tracing_subscriber::fmt::layer().with_target(false).boxed(),
	};
	tracing_subscriber::registry()
		.with(lines.with_filter(filter))
		.with(audit::AuditLayer::filtered())
		.init();
}

/// Minimal HTTP/1.1 GET used by the container `HEALTHCHECK` (the image has no curl).
fn healthcheck(url: &str) -> ExitCode {
	use std::io::{Read, Write};
	let Some(rest) = url.strip_prefix("http://") else {
		eprintln!("healthcheck only supports http:// URLs");
		return ExitCode::FAILURE;
	};
	let (authority, path) = match rest.find('/') {
		Some(i) => (&rest[..i], &rest[i..]),
		None => (rest, "/"),
	};
	let result = (|| -> std::io::Result<bool> {
		let addr = std::net::ToSocketAddrs::to_socket_addrs(authority)?
			.next()
			.ok_or_else(|| std::io::Error::other("cannot resolve"))?;
		let mut stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
		stream.set_read_timeout(Some(Duration::from_secs(3)))?;
		write!(
			stream,
			"GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
		)?;
		let mut buf = [0u8; 32];
		let n = stream.read(&mut buf)?;
		Ok(buf[..n].starts_with(b"HTTP/1.1 200"))
	})();
	match result {
		Ok(true) => ExitCode::SUCCESS,
		Ok(false) => ExitCode::FAILURE,
		Err(err) => {
			eprintln!("healthcheck failed: {err}");
			ExitCode::FAILURE
		}
	}
}

#[cfg(test)]
mod tests {
	use super::log_filter;

	#[test]
	fn the_log_leaves_the_driver_out_unless_it_is_named() {
		assert_eq!(log_filter("info"), "info,audit=info,mssql_tds=off");
		assert_eq!(log_filter("debug,audit=off"), "debug,audit=off,mssql_tds=off");
		assert_eq!(log_filter("info,mssql_tds=debug"), "info,mssql_tds=debug,audit=info");
	}
}
