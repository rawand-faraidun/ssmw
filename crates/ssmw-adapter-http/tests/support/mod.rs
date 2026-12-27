//! Shared test wiring: real Auth + Catalog over in-memory SQLite, Argon2 and the vault; no SQL Server.

use std::sync::Arc;

use async_trait::async_trait;
use ssmw_adapter_crypto::{Argon2Hasher, OsIds, PassphraseBundle, SystemClock, Vault};
use ssmw_adapter_http::{Asset, HttpConfig, Keepalive, Services, router};
use ssmw_adapter_sqlite::SqliteStore;
use ssmw_application::auth::{Auth, AuthDeps, AuthMode, SessionPolicy};
use ssmw_application::catalog::Catalog;
use ssmw_application::connections::Connections;
use ssmw_application::explorer::Explorer;
use ssmw_application::ports::{ConnectRequest, SqlSession, SqlSessionFactory};
use ssmw_application::transfer::Transfer;
use ssmw_application::{Error, Result};
use ssmw_protocol::ServerInfo;

pub(crate) const ADMIN: (&str, &str) = ("admin", "correct horse battery");

struct NoSqlServer;

#[async_trait]
impl SqlSessionFactory for NoSqlServer {
	async fn open(&self, _request: ConnectRequest) -> Result<Box<dyn SqlSession>> {
		Err(Error::Connection("no SQL Server in this test".into()))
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
		Keepalive::default(),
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

async fn app_with(
	mode: AuthMode,
	assets: &'static [Asset],
	csp: &'static str,
	factory: Arc<dyn SqlSessionFactory>,
	keepalive: Keepalive,
) -> axum::Router {
	let store = Arc::new(SqliteStore::open_in_memory().expect("store"));
	let auth = Arc::new(Auth::new(
		mode,
		SessionPolicy::default(),
		AuthDeps {
			users: store.clone(),
			sessions: store.clone(),
			hasher: Arc::new(Argon2Hasher::default()),
			clock: Arc::new(SystemClock),
			ids: Arc::new(OsIds),
		},
	));
	auth.bootstrap(Some(ADMIN)).await.expect("bootstrap");
	let catalog = Arc::new(Catalog::new(
		store.clone(),
		Arc::new(Vault::from_key(&[1; 32])),
		Arc::new(SystemClock),
		Arc::new(OsIds),
	));
	let connections = Arc::new(Connections::new(Arc::clone(&catalog), Arc::clone(&factory)));
	let queries = Arc::new(ssmw_application::queries::QueryService::new(
		factory,
		ssmw_application::queries::QueryDeps {
			history: Arc::clone(&store) as Arc<dyn ssmw_application::ports::QueryHistory>,
			vault: Arc::new(Vault::from_key(&[1; 32])),
			clock: Arc::new(SystemClock),
			ids: Arc::new(OsIds),
		},
	));
	let catalog_for_transfer = Arc::clone(&catalog);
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
				own_user: None,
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
			door: None,
		},
		Services {
			auth,
			catalog,
			connections,
			explorer: Arc::new(Explorer::new(sql_server.clone())),
			backups: Arc::new(ssmw_application::backups::Backups::new(sql_server.clone())),
			diagnostics: Arc::new(ssmw_application::diagnostics::Diagnostics::new(sql_server.clone())),
			agent: Arc::new(ssmw_application::agent::Agent::new(sql_server.clone())),
			security: Arc::new(ssmw_application::security::Security::new(sql_server.clone())),
			server_admin: Arc::new(ssmw_application::server_admin::ServerAdmin::new(
				sql_server.clone(),
				sql_server,
			)),
			transfer: Arc::new(Transfer::new(
				Arc::clone(&catalog_for_transfer),
				Arc::new(PassphraseBundle),
			)),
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
