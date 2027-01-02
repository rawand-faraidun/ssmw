//! `ssmw`: the web product. Options and environment, `ssmw admin`, the health check and signals; what they start is
//! `ssmw-host`.

mod config;
mod tls;

use std::io::{IsTerminal as _, Read as _};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use ssmw_adapter_crypto::{Argon2Hasher, OsIds, SystemClock};
use ssmw_adapter_sqlite::SqliteStore;
use ssmw_application::audit::TARGET as AUDIT;
use ssmw_application::auth::{Auth, AuthDeps, AuthMode, SessionPolicy};
use ssmw_application::shares::{Shares, parse_shares};
use ssmw_application::targets::{Cidr, TargetPolicy};
use ssmw_domain::Secret;
use ssmw_domain::identity::Role;
use ssmw_host::{
	BUILD, Bootstrap, EntraOptions, HeaderName, HostConfig, OidcOptions, ServiceRules, SignIn, VERSION, VaultKey, audit,
	key, logging,
};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

use crate::config::{AdminAction, AdminArgs, AuthModeArg, Cli, Command, LogFormat, RoleArg, ServeArgs};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
	let cli = Cli::parse();
	match cli.command.unwrap_or_default() {
		Command::Serve(args) => serve(*args),
		Command::Healthcheck { url, tls_cert } => healthcheck(&url, tls_cert.is_some()),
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
			.with(logging::AuditLayer::filtered())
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
	let db = args.data_dir.join(ssmw_host::DATABASE_FILE);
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
			sessions: store.clone(),
			tokens: store,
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
	if user.disabled {
		eprintln!("This user is disabled and can't sign in: add --enable to let them in again");
	}
	let name = user.username.as_str();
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
	if let Ok(store) = SqliteStore::open(&args.data_dir.join(ssmw_host::DATABASE_FILE)) {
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
	let config = host_config(&args)?;
	let sign_in_off = matches!(config.sign_in, SignIn::Off);
	if let SignIn::Proxy { header, .. } = &config.sign_in {
		tracing::info!(
			"sign-in by a proxy (SSMW_AUTH_MODE=proxy): the {header} header names the user, believed only from \
			 SSMW_TRUSTED_PROXIES"
		);
	}
	let listener = TcpListener::bind(args.bind)
		.await
		.map_err(|e| format!("cannot listen on {}: {e}", args.bind))?;
	let files = tls_files(&args)?;
	let scheme = if files.is_some() { "https" } else { "http" };
	let running = match files {
		Some(files) => ssmw_host::start(tls::TlsListener::new(listener, files)?, config).await?,
		None => ssmw_host::start(listener, config).await?,
	};
	let addr = running.addr();
	let base = args
		.public_url
		.clone()
		.unwrap_or_else(|| format!("{scheme}://{}", as_opened(addr)));
	match running.bootstrap() {
		Bootstrap::Ready => {}
		Bootstrap::AdminCreated(user) => tracing::info!(user = user.as_str(), "created administrator from SSMW_ADMIN_USER"),
		Bootstrap::SetupToken(token) => {
			tracing::warn!("no SSMW account exists yet — finish setup at {base}/setup?token={token}");
		}
	}
	if sign_in_off {
		tracing::warn!(
			"sign-in is off (SSMW_AUTH_MODE=none): anyone who can reach {addr} can use SSMW and its saved servers. \
			 Publish the port only on 127.0.0.1, or set SSMW_AUTH_MODE=local"
		);
	}
	tracing::info!(version = VERSION, build = BUILD, %addr, "ssmw listening on {base}");
	let stop = running.stop_handle();
	tokio::spawn(async move {
		shutdown_signal().await;
		stop.stop();
	});
	running.wait().await
}

/// The certificate and its key: both, or neither.
fn tls_files(args: &ServeArgs) -> Result<Option<tls::Files>, String> {
	match (args.tls_cert.clone(), args.tls_key.clone()) {
		(None, None) => Ok(None),
		(Some(cert), Some(key)) => Ok(Some(tls::Files { cert, key })),
		_ => Err("HTTPS needs both SSMW_TLS_CERT and SSMW_TLS_KEY".to_owned()),
	}
}

/// What the options and the environment say, checked, as the host takes it.
fn host_config(args: &ServeArgs) -> Result<HostConfig, String> {
	if args.metrics_token.as_ref().is_some_and(|token| token.len() < 16) {
		return Err("SSMW_METRICS_TOKEN: at least 16 characters (openssl rand -hex 32 makes one)".to_owned());
	}
	let targets = TargetPolicy::parse(&args.allowed_targets).map_err(|e| format!("SSMW_ALLOWED_TARGETS: {e}"))?;
	let shares = parse_shares(&args.backup_shares)
		.and_then(Shares::checked)
		.map_err(|e| format!("SSMW_BACKUP_SHARES: {e}"))?;
	Ok(HostConfig {
		data_dir: args.data_dir.clone(),
		vault_key: args.secret_key.as_ref().map_or(VaultKey::File, |text| VaultKey::Given {
			text: Zeroizing::new(text.clone()),
			place: "SSMW_SECRET_KEY",
		}),
		sign_in: sign_in(args)?,
		read_only: args.read_only,
		public_origin: args.public_url.clone(),
		secure_cookies: args.secure_cookies.unwrap_or_else(|| {
			args.tls_cert.is_some() || args.public_url.as_deref().is_some_and(|u| u.starts_with("https://"))
		}),
		targets,
		loopback_alias: loopback_alias(args),
		audit: args.audit,
		audit_keep_days: args.audit_keep_days,
		query_history: args.query_history,
		shares,
		max_upload_bytes: args.max_upload_mb.saturating_mul(1_048_576),
		max_rows: args.max_rows,
		query_timeout: (args.query_timeout > 0).then(|| Duration::from_secs(args.query_timeout)),
		session_grace: Duration::from_secs(args.session_grace),
		entra: EntraOptions {
			client_id: args.entra_client_id.clone(),
			authority: args.entra_authority.clone(),
		},
		managed_identity: args.managed_identity,
		kerberos: args.kerberos,
		metrics_token: args.metrics_token.clone().map(ssmw_domain::Secret),
	})
}

/// Who may use this SSMW (`SSMW_AUTH_MODE` and what belongs to it).
fn sign_in(args: &ServeArgs) -> Result<SignIn, String> {
	let first_admin = args.first_admin();
	Ok(match args.auth_mode {
		AuthModeArg::None => SignIn::Off,
		AuthModeArg::Local => {
			admin_has_password(args)?;
			SignIn::Accounts { first_admin }
		}
		AuthModeArg::Oidc => {
			admin_has_password(args)?;
			service(args, first_admin)?
		}
		AuthModeArg::Proxy => {
			let trusted = Cidr::parse_list(&args.trusted_proxies).map_err(|e| format!("SSMW_TRUSTED_PROXIES: {e}"))?;
			SignIn::Proxy {
				header: proxy_header(args, &trusted)?,
				trusted,
				first_admin,
				new_users: args.new_proxy_users(),
			}
		}
	})
}

fn admin_has_password(args: &ServeArgs) -> Result<(), String> {
	if args.admin_user.is_some() && args.admin_password.is_none() {
		return Err("SSMW_ADMIN_USER needs SSMW_ADMIN_PASSWORD (only behind a proxy has an account no password)".into());
	}
	Ok(())
}

/// `SSMW_AUTH_MODE=oidc`: the service, and what its groups mean here.
fn service(args: &ServeArgs, first_admin: Option<ssmw_host::FirstAdmin>) -> Result<SignIn, String> {
	// An empty setting is none.
	let said = |text: &Option<String>| {
		text
			.as_deref()
			.map(str::trim)
			.filter(|t| !t.is_empty())
			.map(str::to_owned)
	};
	let list = |text: &str| -> Vec<String> {
		text
			.split(',')
			.map(str::trim)
			.filter(|t| !t.is_empty())
			.map(str::to_owned)
			.collect()
	};
	let (Some(issuer), Some(client_id)) = (said(&args.oidc_issuer), said(&args.oidc_client_id)) else {
		return Err("SSMW_AUTH_MODE=oidc needs SSMW_OIDC_ISSUER and SSMW_OIDC_CLIENT_ID".into());
	};
	let Some(public_url) = said(&args.public_url) else {
		return Err(
			"SSMW_AUTH_MODE=oidc needs SSMW_PUBLIC_URL (the address people open): the service sends them back there".into(),
		);
	};
	if public_url.starts_with("http://") {
		tracing::warn!("SSMW_PUBLIC_URL isn't https: whoever is in between can take over a sign-in");
	}
	if list(&args.oidc_allowed).is_empty() {
		tracing::warn!(
			issuer,
			"everyone who has an account there can sign in, as a reader at least: SSMW_OIDC_ALLOWED names the groups that may"
		);
	}
	let name = args.oidc_name.trim();
	let host = issuer.split_once("://").map_or(issuer.as_str(), |(_, rest)| rest);
	let host = host.split('/').next().unwrap_or_default().to_owned();
	Ok(SignIn::Service {
		name: if name.is_empty() { host } else { name.to_owned() },
		service: OidcOptions {
			client_id,
			client_secret: said(&args.oidc_client_secret).map(Secret),
			scopes: args.oidc_scopes.split_whitespace().map(str::to_owned).collect(),
			role_claim: args.oidc_role_claim.trim().to_owned(),
			issuer,
		},
		rules: ServiceRules {
			allowed: list(&args.oidc_allowed),
			admins: list(&args.oidc_admins),
			operators: list(&args.oidc_operators),
		},
		first_admin,
	})
}

/// `SSMW_AUTH_MODE=proxy`: the header that names the user, after checking what would let anyone else name one.
fn proxy_header(args: &ServeArgs, trusted: &[Cidr]) -> Result<HeaderName, String> {
	let name = HeaderName::from_bytes(args.proxy_user_header.trim().as_bytes()).map_err(|_| {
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
	Ok(name)
}

/// `SSMW_LOOPBACK_HOST`, or `host.docker.internal` inside a container.
fn loopback_alias(args: &ServeArgs) -> Option<String> {
	match args.loopback_host.as_deref().map(str::trim) {
		Some("" | "off" | "none") => None,
		Some(host) => Some(host.to_owned()),
		None => ssmw_host::container_loopback(),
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

fn init_tracing(filter: &str, format: LogFormat) {
	use tracing_subscriber::layer::SubscriberExt as _;
	use tracing_subscriber::util::SubscriberInitExt as _;
	use tracing_subscriber::{EnvFilter, Layer as _};
	let filter = logging::filter(filter);
	let filter = EnvFilter::try_new(&filter).unwrap_or_else(|_| EnvFilter::new(logging::filter("info")));
	let lines = match format {
		LogFormat::Json => tracing_subscriber::fmt::layer()
			.with_target(false)
			.json()
			.flatten_event(true)
			.boxed(),
		LogFormat::Pretty => tracing_subscriber::fmt::layer()
			.with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
			.with_target(false)
			.boxed(),
	};
	tracing_subscriber::registry()
		.with(lines.with_filter(filter))
		.with(logging::AuditLayer::filtered())
		.init();
}

/// A connection, encrypted or not.
trait ReadWrite: std::io::Read + std::io::Write {}

impl<T: std::io::Read + std::io::Write> ReadWrite for T {}

/// Minimal HTTP/1.1 GET used by the container `HEALTHCHECK` (the image has no curl).
fn healthcheck(url: &str, https: bool) -> ExitCode {
	use std::io::{Read, Write};
	let (rest, https) = match (url.strip_prefix("http://"), url.strip_prefix("https://")) {
		(Some(rest), _) => (rest, https),
		(_, Some(rest)) => (rest, true),
		_ => {
			eprintln!("healthcheck only supports http:// and https:// addresses");
			return ExitCode::FAILURE;
		}
	};
	let (authority, path) = match rest.find('/') {
		Some(i) => (&rest[..i], &rest[i..]),
		None => (rest, "/"),
	};
	let result = (|| -> std::io::Result<bool> {
		let addr = std::net::ToSocketAddrs::to_socket_addrs(authority)?
			.next()
			.ok_or_else(|| std::io::Error::other("cannot resolve"))?;
		let plain = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
		plain.set_read_timeout(Some(Duration::from_secs(3)))?;
		let mut stream: Box<dyn ReadWrite> = if https {
			let host = authority.rsplit_once(':').map_or(authority, |(host, _)| host);
			tls::to_server(host.trim_matches(['[', ']']), plain)?
		} else {
			Box::new(plain)
		};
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

/// The address as a browser on this computer opens it: `0.0.0.0` stands for every address of it, and not every browser
/// goes there.
fn as_opened(addr: std::net::SocketAddr) -> String {
	if addr.ip().is_unspecified() || addr.ip().is_loopback() {
		format!("localhost:{}", addr.port())
	} else {
		addr.to_string()
	}
}

#[cfg(test)]
mod tests {
	use super::as_opened;

	#[test]
	fn the_log_names_an_address_that_opens() {
		let opened = |addr: &str| as_opened(addr.parse().expect("address"));
		assert_eq!(opened("0.0.0.0:8080"), "localhost:8080");
		assert_eq!(opened("[::]:80"), "localhost:80");
		assert_eq!(opened("127.0.0.1:9000"), "localhost:9000");
		assert_eq!(opened("192.168.1.20:8080"), "192.168.1.20:8080");
	}
}
