//! Shared test wiring: real Auth + Catalog over in-memory SQLite, Argon2 and the vault; no SQL Server.

use std::sync::Arc;

use async_trait::async_trait;
use ssmw_adapter_crypto::{Argon2Hasher, OsIds, PassphraseBundle, SystemClock, Vault};
use ssmw_adapter_entra::{EntraClient, EntraOptions};
use ssmw_adapter_http::{Asset, HttpConfig, Keepalive, Services, router};
use ssmw_adapter_sqlite::SqliteStore;
use ssmw_application::auth::{Auth, AuthDeps, AuthMode, ServiceRules, SessionPolicy, SingleSignOn};
use ssmw_application::catalog::Catalog;
use ssmw_application::connections::Connections;
use ssmw_application::entra::{Entra, WithTokens};
use ssmw_application::explorer::Explorer;
use ssmw_application::ports::{
	BegunSignIn, ConnectRequest, KnownAs, Person, SignInService, SqlSession, SqlSessionFactory,
};
use ssmw_application::transfer::Transfer;
use ssmw_application::{Error, Result};
use ssmw_domain::Secret;
use ssmw_protocol::ServerInfo;

pub(crate) const ADMIN: (&str, &str) = ("admin", "correct horse battery");
#[allow(dead_code, reason = "not every file of tests asks for the numbers")]
pub(crate) const METRICS_TOKEN: &str = "numbers for tests";

struct NoSqlServer;

#[async_trait]
impl SqlSessionFactory for NoSqlServer {
	async fn open(&self, _request: ConnectRequest) -> Result<Box<dyn SqlSession>> {
		Err(Error::Connection("no SQL Server in this test".into()))
	}
}

/// A sign-in service: the code says who comes back.
struct Service;

#[async_trait]
impl SignInService for Service {
	async fn begin(&self, back: &str) -> Result<BegunSignIn> {
		Ok(BegunSignIn {
			url: format!("https://id.example.com/authorize?redirect_uri={back}&state=st"),
			state: Secret("st".into()),
			nonce: Secret("no".into()),
			verifier: Secret("ve".into()),
		})
	}

	async fn finish(&self, _back: &str, code: &Secret, _begun: &BegunSignIn) -> Result<Person> {
		if code.expose() == "broken" {
			return Err(Error::Connection("no answer".into()));
		}
		Ok(Person {
			known: KnownAs {
				issuer: "https://id.example.com".into(),
				subject: code.expose().to_owned(),
			},
			user_name: code.expose().to_owned(),
			display_name: String::new(),
			belongs_to: (code.expose() != "stranger")
				.then(|| "staff".to_owned())
				.into_iter()
				.collect(),
		})
	}
}

pub(crate) async fn app(mode: AuthMode, assets: &'static [Asset], csp: &'static str) -> axum::Router {
	app_with(mode, assets, csp, Arc::new(NoSqlServer), Keepalive::default()).await
}

/// Same, with the WebSocket's housekeeping sped up so tests can watch it.
#[allow(dead_code, reason = "used by some test binaries only")]
pub(crate) async fn app_with_keepalive(keepalive: Keepalive) -> axum::Router {
	app_with(AuthMode::Local, &[], "", Arc::new(NoSqlServer), keepalive).await
}

/// Same, with a real SQL Server driver.
#[allow(dead_code, reason = "used by some test binaries only")]
pub(crate) async fn app_with_sql_server() -> axum::Router {
	app_with(
		AuthMode::Local,
		&[],
		"",
		Arc::new(ssmw_adapter_mssql::MssqlFactory::default()),
		Keepalive {
			recheck_every: std::time::Duration::from_secs(1),
			..Keepalive::default()
		},
	)
	.await
}

/// A temporary backup share for the HTTP tests (`/var/opt/mssql/backup` on the SQL Server side).
#[allow(dead_code, reason = "used by some test binaries only")]
pub(crate) fn share_dir() -> std::path::PathBuf {
	let dir = std::env::temp_dir().join(format!("ssmw-http-share-{}", std::process::id()));
	let _ = std::fs::create_dir_all(&dir);
	dir
}

fn shares() -> Vec<ssmw_application::shares::Share> {
	vec![ssmw_application::shares::Share {
		server_path: "/var/opt/mssql/backup".into(),
		local: share_dir(),
	}]
}

/// Microsoft Entra, which no test here asks for anything.
fn with_entra(factory: Arc<dyn SqlSessionFactory>) -> (Arc<Entra>, Arc<dyn SqlSessionFactory>) {
	let client = EntraClient::new(EntraOptions::default()).expect("client");
	let entra = Arc::new(Entra::new(Arc::new(client), false, false));
	let factory = Arc::new(WithTokens::new(Arc::clone(&entra), factory));
	(entra, factory)
}

/// SSMW's own sign-in, and the service of [`AuthMode::Service`].
fn sign_in(mode: AuthMode, store: &Arc<SqliteStore>) -> Auth {
	Auth::new(
		mode,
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
	.with_service(SingleSignOn {
		service: Arc::new(Service),
		vault: Arc::new(Vault::from_key(&[1; 32])),
		rules: ServiceRules {
			allowed: vec!["staff".into()],
			..ServiceRules::default()
		},
		back: "https://ssmw.example.com/api/auth/oidc/callback".into(),
		name: "Example".into(),
	})
}

async fn app_with(
	mode: AuthMode,
	assets: &'static [Asset],
	csp: &'static str,
	factory: Arc<dyn SqlSessionFactory>,
	keepalive: Keepalive,
) -> axum::Router {
	let store = Arc::new(SqliteStore::open_in_memory().expect("store"));
	let auth = Arc::new(sign_in(mode, &store));
	auth.bootstrap(Some(ADMIN)).await.expect("bootstrap");
	let catalog = Arc::new(Catalog::new(
		store.clone(),
		Arc::new(Vault::from_key(&[1; 32])),
		Arc::new(SystemClock),
		Arc::new(OsIds),
	));
	let (entra, factory) = with_entra(factory);
	let connections = Arc::new(Connections::new(
		Arc::clone(&catalog),
		Arc::clone(&factory),
		Arc::clone(&entra),
	));
	let queries = Arc::new(ssmw_application::queries::QueryService::new(
		factory,
		ssmw_application::queries::QueryDeps {
			history: Arc::clone(&store) as Arc<dyn ssmw_application::ports::QueryHistory>,
			vault: Arc::new(Vault::from_key(&[1; 32])),
			clock: Arc::new(SystemClock),
			ids: Arc::new(OsIds),
		},
	));
	let scripts = Arc::new(ssmw_application::scripts::Scripts::new(
		store.clone(),
		Arc::new(Vault::from_key(&[1; 32])),
		Arc::new(SystemClock),
		Arc::new(OsIds),
	));
	let settings = Arc::new(ssmw_application::settings::Settings::new(
		store.clone(),
		Arc::new(SystemClock),
	));
	let sql_server = Arc::new(ssmw_adapter_mssql::MssqlBrowser);
	router(
		HttpConfig {
			public_origin: None,
			secure_cookies: false,
			server_info: ServerInfo {
				version: "9.9.9".into(),
				build: "test".into(),
				offers: ssmw_domain::connection::Offers::default(),
			},
			assets,
			csp_script_hashes: csp,
			// Behind a proxy: only 10.0.0.1 may name the user.
			trusted_proxies: if mode == AuthMode::Proxy {
				ssmw_application::targets::Cidr::parse_list("10.0.0.1").expect("proxy")
			} else {
				Vec::new()
			},
			proxy_user_header: (mode == AuthMode::Proxy).then(|| axum::http::HeaderName::from_static("remote-user")),
			max_upload_bytes: 1_048_576,
			keepalive,
			session_grace: std::time::Duration::from_secs(300),
			stop: ssmw_adapter_http::Stop::default(),
			metrics_token: Some(ssmw_domain::Secret(METRICS_TOKEN.to_owned())),
			door: None,
		},
		Services {
			auth,
			catalog: Arc::clone(&catalog),
			connections,
			entra,
			explorer: Arc::new(Explorer::new(sql_server.clone())),
			backups: Arc::new(ssmw_application::backups::Backups::new(sql_server.clone())),
			diagnostics: Arc::new(ssmw_application::diagnostics::Diagnostics::new(sql_server.clone())),
			agent: Arc::new(ssmw_application::agent::Agent::new(sql_server.clone())),
			security: Arc::new(ssmw_application::security::Security::new(sql_server.clone())),
			server_admin: Arc::new(ssmw_application::server_admin::ServerAdmin::new(
				sql_server.clone(),
				sql_server,
			)),
			transfer: Arc::new(Transfer::new(catalog, Arc::new(PassphraseBundle))),
			queries,
			scripts,
			settings,
			shares: Arc::new(ssmw_application::shares::Shares::checked(shares()).expect("share folder")),
			audit: Arc::new(ssmw_application::audit::AuditLog::new(
				store.clone(),
				Arc::new(Vault::from_key(&[1; 32])),
				ssmw_domain::audit::AuditLevel::Admin,
				0,
			)),
		},
	)
}
