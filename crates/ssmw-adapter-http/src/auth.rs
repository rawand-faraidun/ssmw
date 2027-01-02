//! `/api/auth/*`: status, first-run setup, sign-in (with a password, or with a sign-in service) and sign-out; session
//! cookie handling.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ssmw_application::auth::{AuthMode, IssuedSession};
use ssmw_domain::Secret;
use ssmw_domain::identity::User;
use ssmw_protocol::ErrorKind;
use ssmw_protocol::http::{self as dto, LoginRequest, PasswordChange, SetupRequest, SignInProblem};

use crate::AppState;
use crate::api::{HttpError, Postcard, body};

pub(crate) const COOKIE: &str = "ssmw_session";

/// What a browser keeps while its user is on the page of the sign-in service.
const AWAY_COOKIE: &str = "ssmw_signin";

/// The session token from the `Cookie` header.
pub(crate) fn session_token(headers: &HeaderMap) -> Option<String> {
	cookie_value(headers, COOKIE)
}

fn cookie_value(headers: &HeaderMap, wanted: &str) -> Option<String> {
	headers
		.get_all(header::COOKIE)
		.iter()
		.filter_map(|v| v.to_str().ok())
		.flat_map(|v| v.split(';'))
		.find_map(|pair| {
			let (name, value) = pair.trim().split_once('=')?;
			(name == wanted).then(|| value.to_owned())
		})
}

/// The signed-in user for a request, if any.
pub(crate) async fn current_user(state: &AppState, headers: &HeaderMap) -> Result<Option<User>, HttpError> {
	if state.auth.mode() == AuthMode::Proxy {
		return Ok(state.auth.authenticate_proxy(proxy_user(state, headers)).await?);
	}
	Ok(state.auth.authenticate(session_token(headers).as_deref()).await?)
}

/// The user name a trusted proxy sent ([`guard`] drops the header from everyone else). Sent twice: nobody.
fn proxy_user<'a>(state: &AppState, headers: &'a HeaderMap) -> Option<&'a str> {
	let name = state.config.proxy_user_header.as_ref()?;
	let mut values = headers.get_all(name).iter();
	let value = values.next()?;
	if values.next().is_some() {
		return None;
	}
	value.to_str().ok()
}

/// Whether a request comes straight from one of `SSMW_TRUSTED_PROXIES`.
fn from_trusted_proxy(state: &AppState, extensions: &Extensions) -> bool {
	extensions.get::<ConnectInfo<SocketAddr>>().is_some_and(|c| {
		let ip = c.0.ip().to_canonical();
		state.config.trusted_proxies.iter().any(|net| net.contains(ip))
	})
}

/// Same-origin check against `SSMW_PUBLIC_URL`, or the `Host` header when no public URL is configured. Used for
/// WebSocket upgrades and every state-changing request (CSRF defence in addition to `SameSite=Strict`).
pub(crate) fn origin_allowed(headers: &HeaderMap, public_origin: Option<&str>) -> bool {
	let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
		return false;
	};
	if let Some(expected) = public_origin {
		return origin.eq_ignore_ascii_case(expected.trim_end_matches('/'));
	}
	let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
		return false;
	};
	let origin_host = origin.split_once("://").map_or("", |(_, rest)| rest);
	origin_host.eq_ignore_ascii_case(host)
}

/// The host name of a `Host` header value (`[::1]:8080` → `::1`, `localhost:8080` → `localhost`).
fn host_name(host: &str) -> &str {
	if let Some(rest) = host.strip_prefix('[') {
		return rest.split(']').next().unwrap_or_default();
	}
	match host.split_once(':') {
		Some((name, port)) if !port.contains(':') => name,
		_ => host,
	}
}

/// With sign-in off anyone who reaches SSMW is the administrator, so a web page must not reach it through DNS
/// rebinding (its own name resolving to 127.0.0.1): only IP addresses, `localhost` and the `SSMW_PUBLIC_URL` host
/// are accepted as `Host`.
pub(crate) fn host_allowed(headers: &HeaderMap, public_origin: Option<&str>) -> bool {
	let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
		return false;
	};
	let name = host_name(host).to_ascii_lowercase();
	if name == "localhost" || name.ends_with(".localhost") || name.parse::<std::net::IpAddr>().is_ok() {
		return true;
	}
	public_origin
		.and_then(|o| o.split_once("://"))
		.is_some_and(|(_, rest)| host_name(rest.trim_end_matches('/')).eq_ignore_ascii_case(&name))
}

/// Every request: behind a sign-in proxy, the user header counts only from the proxy (anyone else reaching SSMW
/// directly could name any user); without sign-in, only local names reach SSMW.
pub(crate) async fn guard(
	axum::extract::State(state): axum::extract::State<Arc<AppState>>,
	mut request: axum::extract::Request,
	next: axum::middleware::Next,
) -> Response {
	if state.auth.mode() == AuthMode::Proxy
		&& let Some(name) = &state.config.proxy_user_header
		&& !from_trusted_proxy(&state, request.extensions())
	{
		request.headers_mut().remove(name);
	}
	// Monitoring calls SSMW by its name in the network, with a token that no web page knows.
	let monitoring = request.uri().path() == crate::metrics::PATH;
	if state.auth.mode() == AuthMode::None
		&& !monitoring
		&& !host_allowed(request.headers(), state.config.public_origin.as_deref())
	{
		return (
			StatusCode::MISDIRECTED_REQUEST,
			"Sign-in is off, so SSMW answers only to localhost and IP addresses. Set SSMW_PUBLIC_URL to use this name.",
		)
			.into_response();
	}
	next.run(request).await
}

fn require_origin(state: &AppState, headers: &HeaderMap) -> Result<(), HttpError> {
	if origin_allowed(headers, state.config.public_origin.as_deref()) {
		Ok(())
	} else {
		Err(HttpError(
			StatusCode::FORBIDDEN,
			ErrorKind::Forbidden,
			"cross-origin request refused".into(),
		))
	}
}

fn cookie(state: &AppState, value: &str, max_age_secs: i64) -> HeaderValue {
	let secure = if state.config.secure_cookies { "; Secure" } else { "" };
	let text = format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_secs}{secure}");
	HeaderValue::from_str(&text).unwrap_or_else(|_| HeaderValue::from_static("ssmw_session=; Max-Age=0"))
}

/// The cookie of a sign-in that goes on at the service. `Lax`: the service's page brings the browser back here, which a
/// `Strict` one wouldn't come along with.
fn away_cookie(state: &AppState, value: &str, max_age_secs: i64) -> HeaderValue {
	let secure = if state.config.secure_cookies { "; Secure" } else { "" };
	let path = "/api/auth/oidc";
	let text = format!("{AWAY_COOKIE}={value}; Path={path}; HttpOnly; SameSite=Lax; Max-Age={max_age_secs}{secure}");
	HeaderValue::from_str(&text).unwrap_or_else(|_| HeaderValue::from_static("ssmw_signin=; Max-Age=0"))
}

fn max_age(issued: &IssuedSession) -> i64 {
	((issued.expires_at.0 - now_ms()) / 1000).max(0)
}

fn signed_in(state: &AppState, issued: IssuedSession) -> Response {
	let max_age = max_age(&issued);
	let mut res = Postcard(issued.user).into_response();
	res
		.headers_mut()
		.insert(header::SET_COOKIE, cookie(state, &issued.token, max_age));
	res
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	res
}

fn now_ms() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub(crate) fn client_address(extensions: &Extensions) -> String {
	extensions
		.get::<ConnectInfo<SocketAddr>>()
		.map_or_else(|| "unknown".to_owned(), |c| c.0.ip().to_string())
}

pub(crate) async fn status(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Response, HttpError> {
	let status = state.auth.status().await?;
	let user = current_user(&state, &headers).await?;
	let mode = match status.mode {
		AuthMode::Local => dto::AuthMode::Local,
		AuthMode::None => dto::AuthMode::None,
		AuthMode::Proxy => dto::AuthMode::Proxy,
		AuthMode::Service => dto::AuthMode::Oidc,
	};
	let has_password = match &user {
		Some(user) => state.auth.has_password(user).await?,
		None => false,
	};
	let mut res = Postcard(dto::AuthStatus {
		mode,
		setup_required: status.setup_required,
		user,
		service: state.auth.service_name().map(str::to_owned),
		has_password,
		read_only: status.read_only,
	})
	.into_response();
	res
		.headers_mut()
		.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	Ok(res)
}

pub(crate) async fn login(
	State(state): State<Arc<AppState>>,
	extensions: Extensions,
	headers: HeaderMap,
	bytes: Bytes,
) -> Result<Response, HttpError> {
	require_origin(&state, &headers)?;
	let req: LoginRequest = body(&headers, &bytes)?;
	let issued = state
		.auth
		.login(&req.username, &req.password, &client_address(&extensions))
		.await;
	state.metrics.signed_in(&issued);
	Ok(signed_in(&state, issued?))
}

/// To another address; nobody keeps the answer.
fn go_to(address: &str, cookies: &[HeaderValue]) -> Response {
	let mut res = StatusCode::SEE_OTHER.into_response();
	let headers = res.headers_mut();
	headers.insert(
		header::LOCATION,
		HeaderValue::from_str(address).unwrap_or_else(|_| HeaderValue::from_static("/")),
	);
	headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	for cookie in cookies {
		headers.append(header::SET_COOKIE, cookie.clone());
	}
	res
}

/// Back to the sign-in page, which says what is wrong in the reader's language.
fn no_sign_in(state: &AppState, problem: SignInProblem) -> Response {
	go_to(&format!("/?signin={}", problem.code()), &[away_cookie(state, "", 0)])
}

fn problem_of(err: &ssmw_application::Error) -> SignInProblem {
	use ssmw_application::Error;
	match err {
		Error::Forbidden => SignInProblem::NotAllowed,
		Error::Cancelled => SignInProblem::Expired,
		_ => SignInProblem::Failed,
	}
}

/// `GET /api/auth/oidc/start`: to the page of the sign-in service.
pub(crate) async fn service_start(State(state): State<Arc<AppState>>) -> Result<Response, HttpError> {
	match state.auth.begin_service().await {
		Ok(started) => Ok(go_to(
			&started.url,
			&[away_cookie(&state, started.kept.expose(), started.seconds)],
		)),
		Err(ssmw_application::Error::NotFound) => Err(ssmw_application::Error::NotFound.into()),
		Err(err) => {
			tracing::warn!(%err, "sign-in with the service can't start");
			Ok(no_sign_in(&state, problem_of(&err)))
		}
	}
}

/// What the service sends people back with.
#[derive(serde::Deserialize)]
pub(crate) struct Back {
	code: Option<Secret>,
	state: Option<String>,
	error: Option<String>,
	error_description: Option<String>,
}

/// `GET /api/auth/oidc/callback`: back from the sign-in service. The page this browser came from is another site's: what
/// it says counts only with the cookie that was set on the way there.
pub(crate) async fn service_back(
	State(state): State<Arc<AppState>>,
	extensions: Extensions,
	headers: HeaderMap,
	Query(back): Query<Back>,
) -> Result<Response, HttpError> {
	if state.auth.mode() != AuthMode::Service {
		return Err(ssmw_application::Error::NotFound.into());
	}
	let Some(code) = back.code else {
		let said = |text: Option<String>| text.unwrap_or_default().chars().take(300).collect::<String>();
		let (error, why) = (said(back.error), said(back.error_description));
		tracing::warn!(?error, ?why, "the sign-in service signed nobody in");
		let problem = if error == "access_denied" {
			SignInProblem::Denied
		} else {
			SignInProblem::Failed
		};
		return Ok(no_sign_in(&state, problem));
	};
	let kept = cookie_value(&headers, AWAY_COOKIE).unwrap_or_default();
	let begun = back.state.unwrap_or_default();
	let issued = state
		.auth
		.finish_service(&kept, &begun, &code, &client_address(&extensions))
		.await;
	state.metrics.signed_in(&issued);
	match issued {
		Ok(issued) => {
			let session = cookie(&state, &issued.token, max_age(&issued));
			Ok(go_to("/", &[session, away_cookie(&state, "", 0)]))
		}
		Err(err) => {
			tracing::warn!(%err, "sign-in with the service failed");
			Ok(no_sign_in(&state, problem_of(&err)))
		}
	}
}

pub(crate) async fn setup(
	State(state): State<Arc<AppState>>,
	headers: HeaderMap,
	bytes: Bytes,
) -> Result<Response, HttpError> {
	require_origin(&state, &headers)?;
	let req: SetupRequest = body(&headers, &bytes)?;
	let issued = state.auth.setup(&req.token, &req.username, &req.password).await?;
	Ok(signed_in(&state, issued))
}

/// The signed-in user changes their own password; their other sessions end, this one stays.
pub(crate) async fn change_password(
	State(state): State<Arc<AppState>>,
	headers: HeaderMap,
	bytes: Bytes,
) -> Result<Response, HttpError> {
	require_origin(&state, &headers)?;
	let token = session_token(&headers).unwrap_or_default();
	let user = state
		.auth
		.authenticate(Some(&token))
		.await?
		.ok_or(ssmw_application::Error::Unauthorized)?;
	let req: PasswordChange = body(&headers, &bytes)?;
	state
		.auth
		.change_password(&user, &token, req.current.expose(), req.new.expose())
		.await?;
	Ok(StatusCode::NO_CONTENT.into_response())
}

pub(crate) async fn logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Response, HttpError> {
	require_origin(&state, &headers)?;
	if let Some(token) = session_token(&headers) {
		// What this session's lost sockets left for a reconnect goes with it — first, so a storage error below can't
		// leave it holding its locks and open transactions until the grace period ends.
		for workspace in state.parking.end_session(&token) {
			workspace.close_all().await;
		}
		state.auth.logout(&token).await?;
	}
	let mut res = StatusCode::NO_CONTENT.into_response();
	res.headers_mut().insert(header::SET_COOKIE, cookie(&state, "", 0));
	Ok(res)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_session_cookie() {
		let mut h = HeaderMap::new();
		h.append(
			header::COOKIE,
			HeaderValue::from_static("a=1; ssmw_session=abc123; b=2"),
		);
		assert_eq!(session_token(&h).as_deref(), Some("abc123"));
		let mut h = HeaderMap::new();
		h.append(header::COOKIE, HeaderValue::from_static("xssmw_session=nope"));
		assert_eq!(session_token(&h), None);
	}

	fn headers(origin: &str, host: &str) -> HeaderMap {
		let mut h = HeaderMap::new();
		h.insert(header::ORIGIN, HeaderValue::from_str(origin).expect("origin"));
		h.insert(header::HOST, HeaderValue::from_str(host).expect("host"));
		h
	}

	#[test]
	fn origin_must_match_host_or_public_url() {
		assert!(origin_allowed(
			&headers("http://localhost:8080", "localhost:8080"),
			None
		));
		assert!(!origin_allowed(&headers("http://evil.example", "localhost:8080"), None));
		assert!(origin_allowed(
			&headers("https://ssmw.example.com", "10.0.0.2:8080"),
			Some("https://ssmw.example.com/")
		));
		assert!(!origin_allowed(
			&headers("https://other.example.com", "x"),
			Some("https://ssmw.example.com")
		));
		assert!(!origin_allowed(&HeaderMap::new(), None));
	}

	#[test]
	fn only_local_names_and_addresses_without_sign_in() {
		let host = |h: &str| {
			let mut headers = HeaderMap::new();
			headers.insert(header::HOST, HeaderValue::from_str(h).expect("header"));
			headers
		};
		for ok in [
			"localhost:8080",
			"127.0.0.1:8080",
			"[::1]:8080",
			"192.168.1.20",
			"app.localhost",
		] {
			assert!(host_allowed(&host(ok), None), "{ok}");
		}
		assert!(!host_allowed(&host("evil.test:8080"), None));
		assert!(host_allowed(&host("ssmw.lan:8080"), Some("http://ssmw.lan:8080")));
		assert!(!host_allowed(&host("evil.test"), Some("http://ssmw.lan:8080")));
		assert!(!host_allowed(&HeaderMap::new(), None));
	}
}
