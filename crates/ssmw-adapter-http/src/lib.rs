//! HTTP and WebSocket adapter for SSMW.
//!
//! Builds the Axum router: health endpoints, `/api/auth/*`, the `/ws` protocol endpoint and the embedded web UI,
//! wrapped in security headers. Business logic stays in `ssmw-application`; this crate only translates transport.

mod api;
pub mod assets;
mod audit;
mod auth;
mod dispatch;
mod door;
mod headers;
mod metrics;
mod parking;
mod programs;
mod share_fs;
mod shares;
mod stop;
mod ws;

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};
use ssmw_application::agent::Agent;
use ssmw_application::audit::AuditLog;
use ssmw_application::auth::Auth;
use ssmw_application::backups::Backups;
use ssmw_application::catalog::Catalog;
use ssmw_application::connections::Connections;
use ssmw_application::diagnostics::Diagnostics;
use ssmw_application::entra::Entra;
use ssmw_application::explorer::Explorer;
use ssmw_application::queries::QueryService;
use ssmw_application::scripts::Scripts;
use ssmw_application::security::Security;
use ssmw_application::server_admin::ServerAdmin;
use ssmw_application::settings::Settings;
use ssmw_application::shares::Shares;
use ssmw_application::transfer::Transfer;
use ssmw_application::uploads::Uploads;
use ssmw_protocol::ServerInfo;

pub use assets::{Asset, Stored};
pub use door::Door;
pub use stop::Stop;
pub use ws::Keepalive;

/// Settings the router needs from the composition root.
#[derive(Debug, Clone)]
pub struct HttpConfig {
	/// Externally visible origin (`https://ssmw.example.com`). When `None`, `Origin` must match the request's `Host`.
	pub public_origin: Option<String>,
	/// Mark the session cookie `Secure` (HTTPS deployments).
	pub secure_cookies: bool,
	/// Shown to the browser after the handshake.
	pub server_info: ServerInfo,
	/// Embedded web UI files.
	pub assets: &'static [Asset],
	/// Extra CSP `script-src` sources for inline boot scripts, e.g. `'sha256-…'`.
	pub csp_script_hashes: &'static str,
	/// Reverse proxies whose user header is believed (`SSMW_TRUSTED_PROXIES`).
	pub trusted_proxies: Vec<ssmw_application::targets::Cidr>,
	/// `SSMW_AUTH_MODE=proxy`: the header the proxy names the signed-in user in (`SSMW_PROXY_USER_HEADER`).
	pub proxy_user_header: Option<axum::http::HeaderName>,
	/// Largest backup file accepted by an upload (`SSMW_MAX_UPLOAD_MB`).
	pub max_upload_bytes: u64,
	/// WebSocket pings, silence limit and session re-checks.
	pub keepalive: Keepalive,
	/// How long a tab's SQL Server connections are kept after its socket is lost, for a reconnect
	/// (`SSMW_SESSION_GRACE`); zero closes them with the socket.
	pub session_grace: std::time::Duration,
	/// Ends the sockets, and says when they are gone.
	pub stop: Stop,
	/// What monitoring shows for `/metrics` (`SSMW_METRICS_TOKEN`); without one there is no such page.
	pub metrics_token: Option<ssmw_domain::Secret>,
	/// Only windows let in by this door get an answer (the desktop app).
	pub door: Option<Arc<Door>>,
}

/// The use cases the transport exposes.
#[derive(Debug, Clone)]
pub struct Services {
	pub auth: Arc<Auth>,
	pub catalog: Arc<Catalog>,
	pub connections: Arc<Connections>,
	pub entra: Arc<Entra>,
	pub explorer: Arc<Explorer>,
	pub backups: Arc<Backups>,
	pub diagnostics: Arc<Diagnostics>,
	pub agent: Arc<Agent>,
	pub security: Arc<Security>,
	pub server_admin: Arc<ServerAdmin>,
	pub transfer: Arc<Transfer>,
	pub queries: Arc<QueryService>,
	pub scripts: Arc<Scripts>,
	pub settings: Arc<Settings>,
	pub shares: Arc<Shares>,
	pub audit: Arc<AuditLog>,
}

/// Everything the handlers share.
#[derive(Debug)]
pub struct AppState {
	pub(crate) config: HttpConfig,
	pub(crate) auth: Arc<Auth>,
	pub(crate) catalog: Arc<Catalog>,
	pub(crate) connections: Arc<Connections>,
	pub(crate) entra: Arc<Entra>,
	pub(crate) explorer: Arc<Explorer>,
	pub(crate) backups: Arc<Backups>,
	pub(crate) diagnostics: Arc<Diagnostics>,
	pub(crate) agent: Arc<Agent>,
	pub(crate) security: Arc<Security>,
	pub(crate) server_admin: Arc<ServerAdmin>,
	pub(crate) transfer: Arc<Transfer>,
	pub(crate) queries: Arc<QueryService>,
	pub(crate) scripts: Arc<Scripts>,
	pub(crate) settings: Arc<Settings>,
	pub(crate) shares: Arc<Shares>,
	pub(crate) audit: Arc<AuditLog>,
	/// Who is uploading into the shares now.
	pub(crate) uploads: Arc<Uploads>,
	/// Scripts programs run now, by whose token they came with.
	pub(crate) programs: programs::Running,
	/// Workspaces of lost sockets, kept for a reconnect.
	pub(crate) parking: Arc<parking::Parking>,
	pub(crate) metrics: metrics::Metrics,
}

/// Builds the complete router.
pub fn router(config: HttpConfig, services: Services) -> Router {
	let csp = headers::csp(config.csp_script_hashes, config.door.is_some());
	let door = config.door.clone();
	let Services {
		auth,
		catalog,
		connections,
		entra,
		explorer,
		backups,
		diagnostics,
		agent,
		security,
		server_admin,
		transfer,
		queries,
		scripts,
		settings,
		shares,
		audit,
	} = services;
	let parking = parking::Parking::new(config.session_grace);
	let state = Arc::new(AppState {
		config,
		auth,
		catalog,
		connections,
		entra,
		explorer,
		backups,
		diagnostics,
		agent,
		security,
		server_admin,
		transfer,
		queries,
		scripts,
		settings,
		shares,
		audit,
		uploads: Arc::default(),
		programs: programs::Running::default(),
		parking,
		metrics: metrics::Metrics::default(),
	});
	let router = Router::new()
		.route("/healthz", get(|| async { "ok" }))
		.route("/readyz", get(ready))
		.route(metrics::PATH, get(metrics::metrics))
		.route("/api/auth/status", get(auth::status))
		.route("/api/auth/login", post(auth::login))
		.route("/api/auth/setup", post(auth::setup))
		.route("/api/auth/logout", post(auth::logout))
		.route(ssmw_protocol::http::SERVICE_START, get(auth::service_start))
		.route(ssmw_protocol::http::SERVICE_BACK, get(auth::service_back))
		.route("/api/auth/password", post(auth::change_password))
		.route("/api/audit.csv", get(audit::export))
		.route("/api/shares", get(shares::list))
		.route("/api/shares/download", get(shares::download))
		.route(
			"/api/shares/upload",
			post(shares::begin_upload)
				.put(shares::upload)
				.delete(shares::discard_upload),
		)
		.route("/api/v1/servers", get(programs::servers))
		.route("/api/v1/servers/{id}/query", post(programs::query))
		.route("/ws", get(ws::upgrade))
		.fallback(assets::serve)
		.layer(axum::middleware::from_fn_with_state(Arc::clone(&state), auth::guard))
		.with_state(Arc::clone(&state));
	if state.parking.enabled() {
		tokio::spawn(sweep_parked(Arc::downgrade(&state)));
		let guard = state.config.stop.guard();
		tokio::spawn(end_parked(Arc::downgrade(&state), state.config.stop.clone(), guard));
	}
	let folders = state.shares.local_folders();
	if !folders.is_empty() {
		tokio::spawn(sweep_uploads(Arc::downgrade(&state), folders));
	}
	// The door is the first thing a request meets.
	let router = match door {
		Some(door) => router.layer(axum::middleware::from_fn_with_state(door, door::guard)),
		None => router,
	};
	headers::apply(router, &csp)
}

/// When SSMW stops, nobody comes back for what lost sockets left.
async fn end_parked(state: std::sync::Weak<AppState>, stop: Stop, guard: stop::Guard) {
	stop.begun().await;
	if let Some(state) = state.upgrade() {
		for (token, ..) in state.parking.parked() {
			if let Some(workspace) = state.parking.take(&token) {
				workspace.close_all().await;
			}
		}
	}
	drop(guard);
}

/// How often parked workspaces are checked against their owner's session.
const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// Closes parked workspaces whose session ended (expired, signed out elsewhere) or whose user changed (disabled,
/// another role): nobody can claim them, and they would hold their locks and transactions until the grace period
/// ended.
async fn sweep_parked(state: std::sync::Weak<AppState>) {
	let mut every = tokio::time::interval(SWEEP_EVERY);
	every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
	loop {
		every.tick().await;
		let Some(state) = state.upgrade() else {
			return;
		};
		for (token, owner, user) in state.parking.parked() {
			let holds = matches!(
				state.auth.recheck(owner.user, owner.session.as_deref(), false).await,
				Ok(Some(now)) if now == user
			);
			if !holds && let Some(workspace) = state.parking.take(&token) {
				tracing::info!(user = %user.username.as_str(), "session ended; closing the tab it left for a reconnect");
				workspace.close_all().await;
			}
		}
	}
}

/// Deletes uploads left unfinished for a day (now, and every hour).
async fn sweep_uploads(state: std::sync::Weak<AppState>, folders: Vec<std::path::PathBuf>) {
	let mut every = tokio::time::interval(std::time::Duration::from_hours(1));
	every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
	loop {
		every.tick().await;
		if state.strong_count() == 0 {
			return;
		}
		let folders = folders.clone();
		let removed =
			tokio::task::spawn_blocking(move || folders.iter().map(|f| share_fs::clean_stale_uploads(f)).sum::<usize>())
				.await
				.unwrap_or_default();
		if removed > 0 {
			tracing::info!(removed, "unfinished uploads deleted");
		}
	}
}

/// `/readyz`: SSMW can serve requests — its own store answers. (`/healthz` only says the process is up.)
async fn ready(axum::extract::State(state): axum::extract::State<Arc<AppState>>) -> axum::response::Response {
	use axum::response::IntoResponse;
	match state.auth.status().await {
		Ok(_) => "ready".into_response(),
		Err(err) => {
			tracing::warn!(%err, "not ready: the store does not answer");
			(axum::http::StatusCode::SERVICE_UNAVAILABLE, "not ready").into_response()
		}
	}
}
