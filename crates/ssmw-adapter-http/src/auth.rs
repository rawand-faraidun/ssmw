//! `/api/auth/*`: status, first-run setup, sign-in and sign-out; session cookie handling.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ssmw_application::auth::{AuthMode, IssuedSession};
use ssmw_domain::identity::User;
use ssmw_protocol::ErrorKind;
use ssmw_protocol::http::{self as dto, LoginRequest, PasswordChange, SetupRequest};

use crate::AppState;
use crate::api::{HttpError, Postcard, body};

pub(crate) const COOKIE: &str = "ssmw_session";

/// The session token from the `Cookie` header.
pub(crate) fn session_token(headers: &HeaderMap) -> Option<String> {
	headers
		.get_all(header::COOKIE)
		.iter()
		.filter_map(|v| v.to_str().ok())
		.flat_map(|v| v.split(';'))
		.find_map(|pair| {
			let (name, value) = pair.trim().split_once('=')?;
			(name == COOKIE).then(|| value.to_owned())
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
	if state.auth.mode() == AuthMode::None && !host_allowed(request.headers(), state.config.public_origin.as_deref()) {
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

fn signed_in(state: &AppState, issued: IssuedSession, now_ms: i64) -> Response {
	let max_age = ((issued.expires_at.0 - now_ms) / 1000).max(0);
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
	};
	let mut res = Postcard(dto::AuthStatus {
		mode,
		setup_required: status.setup_required,
		user,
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
		.await?;
	Ok(signed_in(&state, issued, now_ms()))
}

pub(crate) async fn setup(
	State(state): State<Arc<AppState>>,
	headers: HeaderMap,
	bytes: Bytes,
) -> Result<Response, HttpError> {
	require_origin(&state, &headers)?;
	let req: SetupRequest = body(&headers, &bytes)?;
	let issued = state.auth.setup(&req.token, &req.username, &req.password).await?;
	Ok(signed_in(&state, issued, now_ms()))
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
