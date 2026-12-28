//! Command line and environment configuration. Every setting is a `SSMW_*` environment variable;
//! The README's *Settings* documents them and must stay in sync with this file.

use std::net::SocketAddr;

use clap::{Args, Parser, Subcommand, ValueEnum};
use ssmw_domain::audit::AuditLevel;

#[derive(Debug, Parser)]
#[command(
	name = "ssmw",
	version,
	about = "Web-based management for Microsoft SQL Server and Azure SQL"
)]
pub(crate) struct Cli {
	#[command(subcommand)]
	pub(crate) command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
	/// Run the web server (default).
	Serve(Box<ServeArgs>),
	/// Exit 0 when the server answers `GET /healthz` (used by the container HEALTHCHECK).
	Healthcheck {
		#[arg(long, env = "SSMW_HEALTHCHECK_URL", default_value = "http://127.0.0.1:8080/healthz")]
		url: String,
		/// The server speaks HTTPS then, whatever the address says. Its own certificate isn't checked: this only asks
		/// whether it answers.
		#[arg(long, env = "SSMW_TLS_CERT")]
		tls_cert: Option<std::path::PathBuf>,
	},
	/// Manage SSMW accounts from the host, e.g. when nobody can sign in (`docker exec -it ssmw /ssmw admin …`).
	Admin(AdminArgs),
}

#[derive(Debug, Clone, Args)]
pub(crate) struct AdminArgs {
	/// Directory for SSMW's own data: the same as the server's.
	#[arg(long, env = "SSMW_DATA_DIR", default_value = "./.data", global = true)]
	pub(crate) data_dir: std::path::PathBuf,

	/// Whether the command goes into the audit trail (`off` leaves it out), as for the server.
	#[arg(long, env = "SSMW_AUDIT", default_value = "admin", value_parser = audit_level, global = true)]
	pub(crate) audit: AuditLevel,

	#[command(subcommand)]
	pub(crate) action: AdminAction,
}

#[derive(Debug, Clone, Subcommand)]
pub(crate) enum AdminAction {
	/// Set a new password for a user and end their sessions. Without `--password-stdin` a random one is made up and
	/// printed once.
	ResetPassword {
		/// The user name.
		username: String,
		/// Read the new password from the first line of standard input.
		#[arg(long)]
		password_stdin: bool,
		/// Also let a disabled account sign in again.
		#[arg(long)]
		enable: bool,
	},
	/// Create a user. Without `--password-stdin` a random password is made up and printed once.
	CreateUser {
		/// The user name (letters, digits, `.`, `_`, `-`).
		username: String,
		#[arg(long, value_enum, default_value_t = RoleArg::Operator)]
		role: RoleArg,
		/// Name shown in SSMW (default: the user name).
		#[arg(long, default_value = "")]
		display_name: String,
		/// Read the password from the first line of standard input.
		#[arg(long)]
		password_stdin: bool,
	},
	/// Seal every saved password, script and history entry with a new vault key (SSMW must be stopped). With the key
	/// file, a new one replaces it; with `SSMW_SECRET_KEY`, give the new key on standard input.
	RotateKey {
		/// The current key, when it is given this way instead of `<data dir>/secret.key`.
		#[arg(long, env = "SSMW_SECRET_KEY", hide_env_values = true)]
		secret_key: Option<String>,
		/// Read the new key (base64 of 32 bytes) from standard input instead of making one up.
		#[arg(long)]
		new_key_stdin: bool,
	},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum RoleArg {
	Reader,
	Operator,
	Admin,
}

impl Default for Command {
	fn default() -> Self {
		Self::Serve(Box::new(ServeArgs::parse_from_env()))
	}
}

#[derive(Debug, Clone, Args)]
#[allow(clippy::struct_excessive_bools, reason = "each one is a setting of its own")]
pub(crate) struct ServeArgs {
	/// Address to listen on.
	#[arg(long, env = "SSMW_BIND", default_value = "127.0.0.1:8080")]
	pub(crate) bind: SocketAddr,

	/// Directory for SSMW's own data (SQLite store, vault key, temporary exports).
	#[arg(long, env = "SSMW_DATA_DIR", default_value = "./.data")]
	pub(crate) data_dir: std::path::PathBuf,

	/// Externally visible origin, e.g. `https://ssmw.example.com`; used for WebSocket/CSRF origin checks.
	#[arg(long, env = "SSMW_PUBLIC_URL")]
	pub(crate) public_url: Option<String>,

	/// Log filter (`tracing` env-filter syntax).
	#[arg(long, env = "SSMW_LOG", default_value = "info")]
	pub(crate) log: String,

	/// Log output format.
	#[arg(long, env = "SSMW_LOG_FORMAT", value_enum, default_value_t = LogFormat::Pretty)]
	pub(crate) log_format: LogFormat,

	/// `none` (default: no sign-in, for a single user on a trusted machine), `local` (SSMW accounts with sign-in),
	/// `oidc` (people sign in with a service they have an account at, `SSMW_OIDC_ISSUER`) or `proxy` (a reverse proxy
	/// signs people in and names them in `SSMW_PROXY_USER_HEADER`).
	#[arg(long, env = "SSMW_AUTH_MODE", value_enum, default_value_t = AuthModeArg::None)]
	pub(crate) auth_mode: AuthModeArg,

	/// Create this administrator on first start (with `SSMW_ADMIN_PASSWORD`) instead of the setup page. Behind a
	/// proxy: the user name it sends for the first administrator (no password needed).
	#[arg(long, env = "SSMW_ADMIN_USER")]
	pub(crate) admin_user: Option<String>,

	/// Password for `SSMW_ADMIN_USER` (at least 10 characters).
	#[arg(long, env = "SSMW_ADMIN_PASSWORD", hide_env_values = true, requires = "admin_user")]
	pub(crate) admin_password: Option<String>,

	/// Master key for saved credentials: base64 of 32 bytes. Default: generated into `<data dir>/secret.key`.
	#[arg(long, env = "SSMW_SECRET_KEY", hide_env_values = true)]
	pub(crate) secret_key: Option<String>,

	/// SQL Servers SSMW may connect to: `*`, host names, `*.suffix`, IPs, CIDRs (comma separated). Link-local and
	/// cloud metadata addresses are always refused unless listed as IP/CIDR.
	#[arg(long, env = "SSMW_ALLOWED_TARGETS", default_value = "*")]
	pub(crate) allowed_targets: String,

	/// Where `localhost` / `127.0.0.1` connections go. Default: `host.docker.internal` when SSMW runs in a container
	/// (so `localhost` means your machine, not the container), otherwise unchanged. Set to `off` to disable.
	#[arg(long, env = "SSMW_LOOPBACK_HOST")]
	pub(crate) loopback_host: Option<String>,

	/// The Microsoft Entra application people sign in to for SQL Server (its client id). Default: the one Microsoft's
	/// own libraries use for tools.
	#[arg(long, env = "SSMW_ENTRA_CLIENT_ID")]
	pub(crate) entra_client_id: Option<String>,

	/// Another Microsoft Entra sign-in service, for a private Azure (`https://login.example.com`).
	#[arg(long, env = "SSMW_ENTRA_AUTHORITY")]
	pub(crate) entra_authority: Option<String>,

	/// Let logins sign in to SQL Server with the managed identity of the Azure computer SSMW runs on. Everybody who
	/// uses this SSMW can then do what that identity may.
	#[arg(long, env = "SSMW_MANAGED_IDENTITY", default_value = "false", action = clap::ArgAction::Set, value_parser = clap::builder::BoolishValueParser::new())]
	pub(crate) managed_identity: bool,

	/// Let logins sign in to SQL Server with SSMW's own Windows account: Kerberos, from the keytab in
	/// `KRB5_CLIENT_KTNAME`. Everybody who uses this SSMW can then do what that account may.
	#[arg(long, env = "SSMW_KERBEROS", default_value = "false", action = clap::ArgAction::Set, value_parser = clap::builder::BoolishValueParser::new())]
	pub(crate) kerberos: bool,

	/// What the audit trail records: `off`, `admin` (sign-ins, account changes, secrets used, sessions killed, files
	/// moved…) or `all` (also every script run, with its text).
	#[arg(long, env = "SSMW_AUDIT", default_value = "admin", value_parser = audit_level)]
	pub(crate) audit: AuditLevel,

	/// Days the audit trail keeps an entry. 0: for good.
	#[arg(long, env = "SSMW_AUDIT_KEEP_DAYS", default_value_t = 90)]
	pub(crate) audit_keep_days: u32,

	/// Keep each user's query history (scripts can contain secrets such as passwords in `CREATE LOGIN`).
	#[arg(long, env = "SSMW_QUERY_HISTORY", default_value = "on", action = clap::ArgAction::Set, value_parser = clap::builder::BoolishValueParser::new())]
	pub(crate) query_history: bool,

	/// Backup shares: `server_path=local_path` pairs (`;`-separated), folders both SQL Server and SSMW reach, for
	/// downloading and uploading backup files in the browser.
	#[arg(long, env = "SSMW_BACKUP_SHARES", default_value = "")]
	pub(crate) backup_shares: String,

	/// Largest backup file an upload may be, in MB.
	#[arg(long, env = "SSMW_MAX_UPLOAD_MB", default_value_t = 20_480)]
	pub(crate) max_upload_mb: u64,

	/// Most rows a query window keeps per result set, whatever it asks for (it says when rows were left out).
	#[arg(long, env = "SSMW_MAX_ROWS", default_value_t = 10_000_000, value_parser = clap::value_parser!(u64).range(1..))]
	pub(crate) max_rows: u64,

	/// Seconds a script in a query window may run before it is stopped as if cancelled. 0: no limit.
	#[arg(long, env = "SSMW_QUERY_TIMEOUT", default_value_t = 0)]
	pub(crate) query_timeout: u64,

	/// Seconds a browser tab's SQL Server connections are kept after its connection to SSMW is lost, so a reconnect
	/// finds its open transactions and temp tables. 0 closes them at once.
	#[arg(long, env = "SSMW_SESSION_GRACE", default_value_t = 300)]
	pub(crate) session_grace: u64,

	/// Reverse proxies (IPs/CIDRs) whose user header SSMW believes with `SSMW_AUTH_MODE=proxy`.
	#[arg(long, env = "SSMW_TRUSTED_PROXIES", default_value = "")]
	pub(crate) trusted_proxies: String,

	/// `SSMW_AUTH_MODE=proxy`: the request header the proxy names the signed-in user in. Believed only from
	/// `SSMW_TRUSTED_PROXIES`.
	#[arg(long, env = "SSMW_PROXY_USER_HEADER", default_value = "Remote-User")]
	pub(crate) proxy_user_header: String,

	/// `SSMW_AUTH_MODE=proxy`: people the proxy lets in that SSMW doesn't know get an account with this role
	/// (`off`: an administrator adds them first).
	#[arg(long, env = "SSMW_PROXY_NEW_USERS", value_enum, default_value_t = ProxyNewUsers::Off)]
	pub(crate) proxy_new_users: ProxyNewUsers,

	/// `SSMW_AUTH_MODE=oidc`: the sign-in service's address (issuer), such as `https://id.example.com/realms/work`.
	#[arg(long, env = "SSMW_OIDC_ISSUER")]
	pub(crate) oidc_issuer: Option<String>,

	/// The client id SSMW has at the service. Its redirect address there is `SSMW_PUBLIC_URL` followed by
	/// `/api/auth/oidc/callback`.
	#[arg(long, env = "SSMW_OIDC_CLIENT_ID")]
	pub(crate) oidc_client_id: Option<String>,

	/// The client secret that belongs to it. Without one SSMW is a public client (PKCE only).
	#[arg(long, env = "SSMW_OIDC_CLIENT_SECRET", hide_env_values = true)]
	pub(crate) oidc_client_secret: Option<String>,

	/// What the button on the sign-in page calls the service.
	#[arg(long, env = "SSMW_OIDC_NAME", default_value = "")]
	pub(crate) oidc_name: String,

	/// What SSMW asks the service for besides `openid`; some give groups only with a scope of their own.
	#[arg(long, env = "SSMW_OIDC_SCOPES", default_value = "profile email")]
	pub(crate) oidc_scopes: String,

	/// The claim that holds a person's groups or roles; a path such as `realm_access.roles` works too.
	#[arg(long, env = "SSMW_OIDC_ROLE_CLAIM", default_value = "groups")]
	pub(crate) oidc_role_claim: String,

	/// Groups (comma separated) whose people are administrators of SSMW. With this or `SSMW_OIDC_OPERATORS` the service
	/// decides about roles at every sign-in; with neither, new people are readers and an administrator gives roles.
	#[arg(long, env = "SSMW_OIDC_ADMINS", default_value = "")]
	pub(crate) oidc_admins: String,

	/// Groups whose people are operators.
	#[arg(long, env = "SSMW_OIDC_OPERATORS", default_value = "")]
	pub(crate) oidc_operators: String,

	/// Groups that may sign in, as readers, besides those two. Default: everybody the service lets in.
	#[arg(long, env = "SSMW_OIDC_ALLOWED", default_value = "")]
	pub(crate) oidc_allowed: String,

	/// Everyone acts as a reader: browse, and run only statements that read, over `ApplicationIntent=ReadOnly`
	/// connections. Account management waits until it is off (or uses `ssmw admin`).
	#[arg(long, env = "SSMW_READ_ONLY", default_value = "false", action = clap::ArgAction::Set, value_parser = clap::builder::BoolishValueParser::new())]
	pub(crate) read_only: bool,

	/// Certificate for HTTPS (PEM, followed by those between it and the root). With `SSMW_TLS_KEY` SSMW answers with
	/// HTTPS only. Both files are read again when they change.
	#[arg(long, env = "SSMW_TLS_CERT")]
	pub(crate) tls_cert: Option<std::path::PathBuf>,

	/// The certificate's key: PEM, PKCS#8, without a passphrase.
	#[arg(long, env = "SSMW_TLS_KEY")]
	pub(crate) tls_key: Option<std::path::PathBuf>,

	/// Turns on `/metrics` (Prometheus) for whoever sends this token: at least 16 characters.
	#[arg(long, env = "SSMW_METRICS_TOKEN", hide_env_values = true)]
	pub(crate) metrics_token: Option<String>,

	/// Mark the session cookie `Secure`. Default: on with HTTPS (`SSMW_TLS_CERT`, or `SSMW_PUBLIC_URL` starts with
	/// `https://`).
	#[arg(long, env = "SSMW_SECURE_COOKIES")]
	pub(crate) secure_cookies: Option<bool>,
}

impl ServeArgs {
	/// The role of accounts made for people the proxy lets in.
	pub(crate) const fn new_proxy_users(&self) -> Option<ssmw_domain::identity::Role> {
		use ssmw_domain::identity::Role;
		match self.proxy_new_users {
			ProxyNewUsers::Off => None,
			ProxyNewUsers::Reader => Some(Role::Reader),
			ProxyNewUsers::Operator => Some(Role::Operator),
		}
	}

	/// `SSMW_ADMIN_USER` and its password; behind a proxy (the only mode `run` lets through without one) none.
	pub(crate) fn first_admin(&self) -> Option<ssmw_host::FirstAdmin> {
		Some(ssmw_host::FirstAdmin {
			username: self.admin_user.clone()?,
			password: ssmw_domain::Secret(self.admin_password.clone().unwrap_or_default()),
		})
	}

	fn parse_from_env() -> Self {
		#[derive(Parser)]
		struct Only {
			#[command(flatten)]
			args: ServeArgs,
		}
		Only::parse_from(["ssmw"]).args
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum AuthModeArg {
	Local,
	None,
	Oidc,
	Proxy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ProxyNewUsers {
	Off,
	Reader,
	Operator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum LogFormat {
	Pretty,
	Json,
}

fn audit_level(text: &str) -> Result<AuditLevel, String> {
	AuditLevel::parse(text).ok_or_else(|| format!("`{text}`: use off, admin or all"))
}

#[cfg(test)]
mod tests {
	use clap::CommandFactory;

	use super::*;

	#[test]
	fn cli_definition_is_valid() {
		Cli::command().debug_assert();
	}

	#[test]
	fn admin_password_requires_user() {
		assert!(Cli::try_parse_from(["ssmw", "serve", "--admin-password", "long enough"]).is_err());
		// Behind a proxy the administrator has no password; with SSMW's own sign-in the server asks for one.
		assert!(Cli::try_parse_from(["ssmw", "serve", "--admin-user", "root"]).is_ok());
		assert!(
			Cli::try_parse_from([
				"ssmw",
				"serve",
				"--admin-user",
				"root",
				"--admin-password",
				"long enough"
			])
			.is_ok()
		);
	}

	#[test]
	fn admin_commands_parse() {
		let cli = Cli::parse_from([
			"ssmw",
			"admin",
			"create-user",
			"ana",
			"--role",
			"admin",
			"--data-dir",
			"/d",
		]);
		let Some(Command::Admin(args)) = cli.command else {
			panic!("expected admin")
		};
		assert_eq!(args.data_dir, std::path::PathBuf::from("/d"));
		assert!(matches!(
			args.action,
			AdminAction::CreateUser {
				role: RoleArg::Admin,
				..
			}
		));
		let cli = Cli::parse_from(["ssmw", "admin", "reset-password", "ana", "--enable", "--password-stdin"]);
		assert!(matches!(
			cli.command,
			Some(Command::Admin(AdminArgs {
				action: AdminAction::ResetPassword {
					enable: true,
					password_stdin: true,
					..
				},
				..
			}))
		));
	}

	#[test]
	fn serve_flags_parse() {
		let cli = Cli::parse_from(["ssmw", "serve", "--bind", "0.0.0.0:9000", "--log-format", "json"]);
		let Some(Command::Serve(args)) = cli.command else {
			panic!("expected serve")
		};
		assert_eq!(args.bind.port(), 9000);
		assert_eq!(args.log_format, LogFormat::Json);
	}
}
