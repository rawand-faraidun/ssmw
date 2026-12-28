//! Router-level tests: security headers, embedded assets, SPA fallback, sign-in.

mod support;

use std::sync::OnceLock;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use ssmw_adapter_http::{Asset, Stored};
use ssmw_application::auth::AuthMode;
use ssmw_protocol::http::{AuthStatus, CONTENT_TYPE, LoginRequest};
use ssmw_protocol::{decode, encode};
use tower::ServiceExt;

static ASSETS: [Asset; 2] = [
	Asset {
		path: "/index.html",
		content_type: "text/html; charset=utf-8",
		etag: "\"idx\"",
		immutable: false,
		// `<html>app</html>`
		stored: Stored::Brotli(b"\xf0\x00\x10<html>app</html>\x03"),
		gzip: OnceLock::new(),
	},
	Asset {
		path: "/ssmw-ui-0123abcd.wasm",
		content_type: "application/wasm",
		etag: "\"wasm\"",
		immutable: true,
		stored: Stored::Plain(b"\0asm"),
		gzip: OnceLock::new(),
	},
];

async fn app() -> axum::Router {
	support::app(AuthMode::Local, &ASSETS, "'sha256-abc='").await
}

async fn send(req: Request<Body>) -> axum::response::Response {
	app().await.oneshot(req).await.expect("response")
}

async fn get(path: &str, accept_encoding: Option<&str>) -> axum::response::Response {
	let mut req = Request::get(path);
	if let Some(enc) = accept_encoding {
		req = req.header(header::ACCEPT_ENCODING, enc);
	}
	send(req.body(Body::empty()).expect("request")).await
}

#[tokio::test]
async fn health_endpoints_respond() {
	assert_eq!(get("/healthz", None).await.status(), StatusCode::OK);
	assert_eq!(get("/readyz", None).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn every_response_has_security_headers() {
	let res = get("/healthz", None).await;
	let csp = res.headers()[header::CONTENT_SECURITY_POLICY].to_str().expect("csp");
	assert!(csp.contains("script-src 'self' 'wasm-unsafe-eval' 'sha256-abc='"));
	assert!(!csp.contains("unsafe-inline"));
	assert!(csp.contains("frame-ancestors 'none'"));
	assert_eq!(res.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
	assert_eq!(res.headers()[header::REFERRER_POLICY], "no-referrer");
}

#[tokio::test]
async fn serves_precompressed_assets_by_accept_encoding() {
	let res = get("/", Some("gzip, br")).await;
	assert_eq!(res.headers()[header::CONTENT_ENCODING], "br");
	assert_eq!(res.headers()[header::CACHE_CONTROL], "no-cache");
	let body = to_bytes(res.into_body(), 1024).await.expect("body");
	assert!(
		body.ends_with(b"<html>app</html>\x03"),
		"one stored brotli block: {body:?}"
	);

	let res = get("/", None).await;
	assert!(res.headers().get(header::CONTENT_ENCODING).is_none());
	assert_eq!(
		to_bytes(res.into_body(), 1024).await.expect("body").as_ref(),
		b"<html>app</html>"
	);
}

#[tokio::test]
async fn hashed_assets_are_immutable() {
	let res = get("/ssmw-ui-0123abcd.wasm", Some("br")).await;
	assert_eq!(res.status(), StatusCode::OK);
	assert_eq!(
		res.headers()[header::CACHE_CONTROL],
		"public, max-age=31536000, immutable"
	);
	assert_eq!(res.headers()[header::CONTENT_TYPE], "application/wasm");
}

#[tokio::test]
async fn client_routes_fall_back_to_the_shell_but_missing_files_404() {
	assert_eq!(get("/servers/42/query", None).await.status(), StatusCode::OK);
	assert_eq!(get("/missing.js", None).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn etag_revalidation() {
	let req = Request::get("/index.html")
		.header(header::IF_NONE_MATCH, "\"idx\"")
		.body(Body::empty());
	assert_eq!(send(req.expect("req")).await.status(), StatusCode::NOT_MODIFIED);
}

fn login_request(origin: &str, username: &str, password: &str) -> Request<Body> {
	let body = encode(&LoginRequest {
		username: username.into(),
		password: password.into(),
	})
	.expect("encode");
	Request::post("/api/auth/login")
		.header(header::HOST, "localhost:8080")
		.header(header::ORIGIN, origin)
		.header(header::CONTENT_TYPE, CONTENT_TYPE)
		.body(Body::from(body))
		.expect("request")
}

async fn status(app: &axum::Router, cookie: Option<&str>) -> AuthStatus {
	let mut req = Request::get("/api/auth/status");
	if let Some(cookie) = cookie {
		req = req.header(header::COOKIE, cookie);
	}
	let res = app
		.clone()
		.oneshot(req.body(Body::empty()).expect("req"))
		.await
		.expect("res");
	decode(&to_bytes(res.into_body(), 4096).await.expect("body")).expect("decode")
}

#[tokio::test]
async fn login_sets_a_strict_http_only_cookie_and_status_sees_the_user() {
	let app = app().await;
	let req = login_request("http://localhost:8080", support::ADMIN.0, support::ADMIN.1);
	let res = app.clone().oneshot(req).await.expect("res");
	assert_eq!(res.status(), StatusCode::OK);
	let cookie = res.headers()[header::SET_COOKIE].to_str().expect("cookie").to_owned();
	assert!(cookie.starts_with("ssmw_session="));
	assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
	let pair = cookie.split(';').next().expect("pair").to_owned();

	let signed_in = status(&app, Some(&pair)).await;
	assert_eq!(
		signed_in.user.map(|u| u.username.as_str().to_owned()).as_deref(),
		Some("admin")
	);
	assert!(!signed_in.setup_required);
	assert!(status(&app, None).await.user.is_none());

	let logout = Request::post("/api/auth/logout")
		.header(header::HOST, "localhost:8080")
		.header(header::ORIGIN, "http://localhost:8080")
		.header(header::COOKIE, &pair)
		.body(Body::empty())
		.expect("req");
	let res = app.clone().oneshot(logout).await.expect("res");
	assert_eq!(res.status(), StatusCode::NO_CONTENT);
	assert!(
		res.headers()[header::SET_COOKIE]
			.to_str()
			.expect("cookie")
			.contains("Max-Age=0")
	);
	assert!(status(&app, Some(&pair)).await.user.is_none(), "session revoked");
}

#[tokio::test]
async fn login_rejects_wrong_password_and_cross_origin() {
	let res = send(login_request("http://localhost:8080", "admin", "wrong password")).await;
	assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
	assert!(res.headers().get(header::SET_COOKIE).is_none());
	let res = send(login_request("http://evil.example", support::ADMIN.0, support::ADMIN.1)).await;
	assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn login_requires_postcard_body() {
	let req = Request::post("/api/auth/login")
		.header(header::HOST, "localhost:8080")
		.header(header::ORIGIN, "http://localhost:8080")
		.header(header::CONTENT_TYPE, "application/json")
		.body(Body::from("{}"))
		.expect("req");
	assert_eq!(send(req).await.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

/// Signs in as the support administrator and returns the `name=value` session cookie.
async fn admin_cookie(app: &axum::Router) -> String {
	let res = app
		.clone()
		.oneshot(login_request(
			"http://localhost:8080",
			support::ADMIN.0,
			support::ADMIN.1,
		))
		.await
		.expect("res");
	res.headers()[header::SET_COOKIE]
		.to_str()
		.expect("cookie")
		.split(';')
		.next()
		.expect("pair")
		.to_owned()
}

fn get_as(path: &str, cookie: Option<&str>) -> Request<Body> {
	let req = Request::get(path);
	let req = match cookie {
		Some(c) => req.header(header::COOKIE, c),
		None => req,
	};
	req.body(Body::empty()).expect("req")
}

#[tokio::test]
async fn administrators_export_the_audit_trail() {
	let app = app().await;
	let cookie = admin_cookie(&app).await;
	let send = |req: Request<Body>| {
		let app = app.clone();
		async move { app.oneshot(req).await.expect("res") }
	};
	let res = send(get_as("/api/audit.csv", Some(&cookie))).await;
	assert_eq!(res.status(), StatusCode::OK);
	assert_eq!(res.headers()[header::CONTENT_TYPE], "text/csv; charset=utf-8");
	assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
	let body = to_bytes(res.into_body(), 1 << 20).await.expect("body");
	assert!(body.starts_with("\u{feff}time,user,action,outcome,details,script\r\n".as_bytes()));
	assert_eq!(
		send(get_as("/api/audit.csv", None)).await.status(),
		StatusCode::UNAUTHORIZED
	);
	// Another site may not fetch it.
	let res = send(
		Request::get("/api/audit.csv")
			.header(header::COOKIE, &cookie)
			.header("sec-fetch-site", "cross-site")
			.header("sec-fetch-mode", "cors")
			.body(Body::empty())
			.expect("req"),
	)
	.await;
	assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn backup_files_go_up_and_down_through_a_share() {
	let app = app().await;
	let cookie = admin_cookie(&app).await;
	let name = format!("e2e-{}.bak", std::process::id());
	let upload = |origin: &str, name: &str, body: Vec<u8>| {
		Request::put(format!(
			"/api/shares/upload?folder=%2Fvar%2Fopt%2Fmssql%2Fbackup&name={name}&size={}",
			body.len()
		))
		.header(header::HOST, "localhost:8080")
		.header(header::ORIGIN, origin)
		.header(header::COOKIE, &cookie)
		.body(Body::from(body))
		.expect("request")
	};
	let send = |req: Request<Body>| {
		let app = app.clone();
		async move { app.oneshot(req).await.expect("res") }
	};

	// The share is listed.
	let res = send(
		Request::get("/api/shares")
			.header(header::COOKIE, &cookie)
			.body(Body::empty())
			.expect("req"),
	)
	.await;
	let folders: Vec<String> = decode(&to_bytes(res.into_body(), 4096).await.expect("body")).expect("decode");
	assert_eq!(folders, vec!["/var/opt/mssql/backup".to_owned()]);

	// Upload, then the same name again (refused), a bad name, too big, cross-origin.
	let res = send(upload("http://localhost:8080", &name, b"backup bytes".to_vec())).await;
	assert_eq!(res.status(), StatusCode::CREATED);
	let path: String = decode(&to_bytes(res.into_body(), 4096).await.expect("body")).expect("decode");
	assert_eq!(path, format!("/var/opt/mssql/backup/{name}"));
	assert_eq!(
		send(upload("http://localhost:8080", &name, b"again".to_vec()))
			.await
			.status(),
		StatusCode::CONFLICT
	);
	assert_eq!(
		send(upload("http://localhost:8080", "..%2Fx.bak", b"x".to_vec()))
			.await
			.status(),
		StatusCode::BAD_REQUEST
	);
	assert_eq!(
		send(upload("http://localhost:8080", "big.bak", vec![0; 2 * 1_048_576]))
			.await
			.status(),
		StatusCode::PAYLOAD_TOO_LARGE
	);
	assert!(
		!support::share_dir().join("big.bak").exists(),
		"a refused upload leaves nothing behind"
	);
	assert_eq!(
		send(upload("https://evil.example", "x.bak", b"x".to_vec()))
			.await
			.status(),
		StatusCode::FORBIDDEN
	);

	// Ask first, then download it back; paths outside the share are refused.
	let check = |name: &str| format!("/api/shares/download?path=%2Fvar%2Fopt%2Fmssql%2Fbackup%2F{name}&check=true");
	let res = send(get_as(&check(&name), Some(&cookie))).await;
	assert_eq!(res.status(), StatusCode::NO_CONTENT);
	let res = send(get_as(&check("missing.bak"), Some(&cookie))).await;
	assert_eq!(res.status(), StatusCode::NOT_FOUND);
	let res = send(get_as(&check(&name), None)).await;
	assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
	let res = send(get_as(
		&format!("/api/shares/download?path=%2Fvar%2Fopt%2Fmssql%2Fbackup%2F{name}"),
		Some(&cookie),
	))
	.await;
	assert_eq!(res.status(), StatusCode::OK);
	assert!(
		res.headers()[header::CONTENT_DISPOSITION]
			.to_str()
			.expect("cd")
			.contains(&name)
	);
	assert_eq!(
		&to_bytes(res.into_body(), 4096).await.expect("body")[..],
		b"backup bytes"
	);
	let res = send(
		Request::get("/api/shares/download?path=%2Fetc%2Fpasswd")
			.header(header::COOKIE, &cookie)
			.body(Body::empty())
			.expect("req"),
	)
	.await;
	assert_eq!(res.status(), StatusCode::BAD_REQUEST);
	let res = send(get_as(
		&format!("/api/shares/download?path=%2Fvar%2Fopt%2Fmssql%2Fbackup%2F{name}"),
		None,
	))
	.await;
	assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
	let _ = std::fs::remove_file(support::share_dir().join(&name));
}

#[tokio::test]
async fn an_upload_goes_on_where_it_stopped() {
	let app = app().await;
	let cookie = admin_cookie(&app).await;
	let name = format!("pieces-{}.bak", std::process::id());
	let request = |method: &str, name: &str, offset: u64, body: &'static [u8]| {
		let req = Request::builder()
			.method(method)
			.uri(format!(
				"/api/shares/upload?folder=%2Fvar%2Fopt%2Fmssql%2Fbackup&name={name}&size=10&stamp=7&offset={offset}"
			))
			.header(header::HOST, "localhost:8080")
			.header(header::ORIGIN, "http://localhost:8080")
			.header(header::COOKIE, &cookie)
			.body(Body::from(body))
			.expect("request");
		let app = app.clone();
		async move {
			let res = app.oneshot(req).await.expect("res");
			(
				res.status(),
				to_bytes(res.into_body(), 4096).await.expect("body").to_vec(),
			)
		}
	};
	let so_far = |(status, body): (StatusCode, Vec<u8>)| {
		assert_eq!(status, StatusCode::ACCEPTED);
		decode::<u64>(&body).expect("bytes")
	};
	let path = support::share_dir().join(&name);

	assert_eq!(so_far(request("POST", &name, 0, b"").await), 0);
	assert_eq!(so_far(request("PUT", &name, 0, b"0123").await), 4);
	assert!(!path.exists(), "not there before it is complete");
	assert_eq!(
		so_far(request("POST", &name, 0, b"").await),
		4,
		"it says where to go on"
	);
	// A piece that doesn't fit what is there, too much, and another file meanwhile.
	assert_eq!(
		request("PUT", &name, 6, b"6789").await.0,
		StatusCode::RANGE_NOT_SATISFIABLE
	);
	assert_eq!(request("PUT", &name, 4, b"456789+").await.0, StatusCode::BAD_REQUEST);
	assert_eq!(request("POST", "other.bak", 0, b"").await.0, StatusCode::CONFLICT);
	let at = so_far(request("POST", &name, 0, b"").await);
	assert_eq!(at, 4, "nothing of the piece that was too long");
	let (status, body) = request("PUT", &name, 4, b"456789").await;
	assert_eq!(status, StatusCode::CREATED);
	assert_eq!(
		decode::<String>(&body).expect("path"),
		format!("/var/opt/mssql/backup/{name}")
	);
	assert_eq!(std::fs::read(&path).expect("file"), b"0123456789");
	assert_eq!(
		request("POST", &name, 0, b"").await.0,
		StatusCode::CREATED,
		"a browser that missed the last answer gets it again"
	);

	// Given up: what arrived is gone, and another file can be sent at once.
	assert_eq!(so_far(request("PUT", "given-up.bak", 0, b"0123").await), 4);
	assert_eq!(
		request("DELETE", "given-up.bak", 0, b"").await.0,
		StatusCode::NO_CONTENT
	);
	assert_eq!(so_far(request("POST", "given-up.bak", 0, b"").await), 0);
	assert_eq!(
		request("DELETE", "given-up.bak", 0, b"").await.0,
		StatusCode::NO_CONTENT
	);
	let _ = std::fs::remove_file(path);
}

#[tokio::test]
async fn without_sign_in_only_local_host_names_are_served() {
	let app = support::app(AuthMode::None, &ASSETS, "").await;
	let req = |host: &str| {
		Request::get("/api/auth/status")
			.header(header::HOST, host)
			.body(Body::empty())
			.expect("req")
	};
	let res = app.clone().oneshot(req("localhost:8080")).await.expect("res");
	assert_eq!(res.status(), StatusCode::OK);
	// DNS rebinding: an attacker's name pointing at 127.0.0.1.
	let res = app.oneshot(req("rebind.evil.test:8080")).await.expect("res");
	assert_eq!(res.status(), StatusCode::MISDIRECTED_REQUEST);
}

#[cfg(unix)]
#[tokio::test]
async fn links_planted_in_a_share_are_not_followed() {
	let app = app().await;
	let cookie = admin_cookie(&app).await;
	let send = |req: Request<Body>| {
		let app = app.clone();
		async move { app.oneshot(req).await.expect("res") }
	};
	// A link planted in the share (by anyone who can write there) is never followed.
	let link = format!("link-{}.bak", std::process::id());
	std::os::unix::fs::symlink("/etc/hostname", support::share_dir().join(&link)).expect("symlink");
	let res = send(get_as(
		&format!("/api/shares/download?path=%2Fvar%2Fopt%2Fmssql%2Fbackup%2F{link}"),
		Some(&cookie),
	))
	.await;
	assert_eq!(res.status(), StatusCode::NOT_FOUND);
	let _ = std::fs::remove_file(support::share_dir().join(&link));
}

fn password_request(cookie: Option<&str>, origin: &str, current: &str, new: &str) -> Request<Body> {
	let body = encode(&ssmw_protocol::http::PasswordChange {
		current: ssmw_domain::Secret(current.into()),
		new: ssmw_domain::Secret(new.into()),
	})
	.expect("encode");
	let mut req = Request::post("/api/auth/password")
		.header(header::HOST, "localhost:8080")
		.header(header::ORIGIN, origin)
		.header(header::CONTENT_TYPE, CONTENT_TYPE);
	if let Some(cookie) = cookie {
		req = req.header(header::COOKIE, cookie);
	}
	req.body(Body::from(body)).expect("request")
}

#[tokio::test]
async fn own_password_change_keeps_this_session_and_ends_the_others() {
	let app = app().await;
	let here = admin_cookie(&app).await;
	let elsewhere = admin_cookie(&app).await;
	let origin = "http://localhost:8080";
	let new = "a different password";
	let call = |req| app.clone().oneshot(req);
	assert_eq!(
		call(password_request(None, origin, support::ADMIN.1, new))
			.await
			.expect("res")
			.status(),
		StatusCode::UNAUTHORIZED
	);
	assert_eq!(
		call(password_request(Some(&here), "http://evil.test", support::ADMIN.1, new))
			.await
			.expect("res")
			.status(),
		StatusCode::FORBIDDEN
	);
	assert_eq!(
		call(password_request(Some(&here), origin, "not the password", new))
			.await
			.expect("res")
			.status(),
		StatusCode::BAD_REQUEST
	);
	assert_eq!(
		call(password_request(Some(&here), origin, support::ADMIN.1, new))
			.await
			.expect("res")
			.status(),
		StatusCode::NO_CONTENT
	);
	assert!(status(&app, Some(&here)).await.user.is_some());
	assert!(status(&app, Some(&elsewhere)).await.user.is_none());
	let res = call(login_request(origin, support::ADMIN.0, new)).await.expect("res");
	assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn monitoring_gets_numbers_with_its_own_token_only() {
	// Without sign-in too, and by whatever name monitoring calls SSMW.
	for mode in [AuthMode::Local, AuthMode::None] {
		let app = support::app(mode, &ASSETS, "").await;
		let ask = |token: Option<&str>| {
			let mut req = Request::get("/metrics").header(header::HOST, "ssmw:8080");
			if let Some(token) = token {
				req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
			}
			app.clone().oneshot(req.body(Body::empty()).expect("req"))
		};
		for wrong in [None, Some("numbers for testz"), Some("")] {
			let res = ask(wrong).await.expect("res");
			assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{wrong:?}");
		}
		let origin = "http://localhost:8080";
		for password in [support::ADMIN.1, "wrong"] {
			let _ = app
				.clone()
				.oneshot(login_request(origin, support::ADMIN.0, password))
				.await;
		}
		let res = ask(Some(support::METRICS_TOKEN)).await.expect("res");
		assert_eq!(res.status(), StatusCode::OK);
		let text = to_bytes(res.into_body(), 65_536).await.expect("body");
		let text = String::from_utf8(text.to_vec()).expect("text");
		for line in [
			"ssmw_info{version=\"9.9.9\",build=\"test\"} 1",
			"ssmw_tabs 0",
			"ssmw_scripts_running 0",
			"ssmw_scripts_total{result=\"completed\"} 0",
			"ssmw_script_seconds_total 0.000",
			"# TYPE ssmw_rows_total counter",
		] {
			assert!(text.lines().any(|l| l == line), "{line} in\n{text}");
		}
		if mode == AuthMode::Local {
			assert!(text.contains("ssmw_sign_ins_total{result=\"ok\"} 1\n"), "{text}");
			assert!(text.contains("ssmw_sign_ins_total{result=\"refused\"} 1\n"), "{text}");
		}
	}
}

/// `GET /api/auth/status` behind the sign-in proxy: from `peer`, naming `users`.
async fn proxy_status(app: &axum::Router, peer: Option<&str>, users: &[&str]) -> AuthStatus {
	let mut req = Request::get("/api/auth/status");
	for user in users {
		req = req.header("Remote-User", *user);
	}
	let mut req = req.body(Body::empty()).expect("req");
	if let Some(peer) = peer {
		let addr: std::net::SocketAddr = peer.parse().expect("addr");
		req.extensions_mut().insert(axum::extract::ConnectInfo(addr));
	}
	let res = app.clone().oneshot(req).await.expect("res");
	decode(&to_bytes(res.into_body(), 4096).await.expect("body")).expect("decode")
}

#[tokio::test]
async fn behind_a_proxy_only_the_proxy_names_the_user() {
	let app = support::app(AuthMode::Proxy, &ASSETS, "").await;
	let from_proxy = proxy_status(&app, Some("10.0.0.1:5000"), &["Admin"]).await;
	assert_eq!(from_proxy.mode, ssmw_protocol::http::AuthMode::Proxy);
	assert!(!from_proxy.setup_required);
	assert_eq!(
		from_proxy.user.map(|u| u.username.as_str().to_owned()).as_deref(),
		Some("admin")
	);
	// The same address seen through an IPv6 socket.
	assert!(
		proxy_status(&app, Some("[::ffff:10.0.0.1]:5000"), &["admin"])
			.await
			.user
			.is_some()
	);
	// Anyone else reaching SSMW directly names nobody, whatever they send.
	assert!(
		proxy_status(&app, Some("10.0.0.2:5000"), &["admin"])
			.await
			.user
			.is_none()
	);
	assert!(proxy_status(&app, None, &["admin"]).await.user.is_none());
	// Two names: nobody.
	assert!(
		proxy_status(&app, Some("10.0.0.1:5000"), &["admin", "admin"])
			.await
			.user
			.is_none()
	);
	assert!(proxy_status(&app, Some("10.0.0.1:5000"), &[]).await.user.is_none());
	// No sign-in page behind a proxy.
	let res = app
		.clone()
		.oneshot(login_request(
			"http://localhost:8080",
			support::ADMIN.0,
			support::ADMIN.1,
		))
		.await
		.expect("res");
	assert_ne!(res.status(), StatusCode::OK);
}

/// `GET` with cookies: the status, where it leads, and the cookies it sets.
async fn follow(app: &axum::Router, path: &str, cookie: Option<&str>) -> (StatusCode, String, Vec<String>) {
	let res = app.clone().oneshot(get_as(path, cookie)).await.expect("res");
	let text = |v: &axum::http::HeaderValue| v.to_str().expect("text").to_owned();
	let to = res.headers().get(header::LOCATION).map(text).unwrap_or_default();
	let cookies = res.headers().get_all(header::SET_COOKIE).iter().map(text).collect();
	(res.status(), to, cookies)
}

fn pair(cookie: &str) -> String {
	cookie.split(';').next().expect("pair").to_owned()
}

#[tokio::test]
async fn somebody_signs_in_with_the_service_and_comes_back() {
	let app = support::app(AuthMode::Service, &ASSETS, "").await;
	let before = status(&app, None).await;
	assert_eq!(before.mode, ssmw_protocol::http::AuthMode::Oidc);
	assert_eq!((before.service.as_deref(), before.user), (Some("Example"), None));

	let (code, to, cookies) = follow(&app, "/api/auth/oidc/start", None).await;
	assert_eq!(code, StatusCode::SEE_OTHER);
	assert!(to.starts_with("https://id.example.com/authorize?"), "{to}");
	let [away] = cookies.as_slice() else {
		panic!("one cookie: {cookies:?}")
	};
	// It has to come along when the service's page sends the browser back.
	assert!(away.contains("HttpOnly") && away.contains("SameSite=Lax") && away.contains("Path=/api/auth/oidc"));
	assert!(!away.contains("ve"), "sealed: {away}");
	let away = pair(away);

	let back = |query: &str| format!("/api/auth/oidc/callback?{query}");
	let (code, to, cookies) = follow(&app, &back("code=ana&state=st"), Some(&away)).await;
	assert_eq!((code, to.as_str()), (StatusCode::SEE_OTHER, "/"));
	let session = cookies
		.iter()
		.find(|c| c.starts_with("ssmw_session="))
		.expect("session");
	assert!(session.contains("HttpOnly") && session.contains("SameSite=Strict"));
	assert!(cookies.iter().any(|c| c.starts_with("ssmw_signin=;")), "used up");
	let me = status(&app, Some(&pair(session))).await;
	assert_eq!(me.user.expect("in").username.as_str(), "ana");
	assert!(!me.has_password);

	for (query, cookie, problem) in [
		("code=ana&state=st", None, "expired"),
		("code=ana&state=other", Some(&away), "expired"),
		("code=ana", Some(&away), "expired"),
		("code=stranger&state=st", Some(&away), "not-allowed"),
		("code=broken&state=st", Some(&away), "failed"),
		("error=access_denied&state=st", Some(&away), "denied"),
		("error=server_error", Some(&away), "failed"),
	] {
		let (code, to, cookies) = follow(&app, &back(query), cookie.map(String::as_str)).await;
		assert_eq!(
			(code, to),
			(StatusCode::SEE_OTHER, format!("/?signin={problem}")),
			"{query}"
		);
		assert!(!cookies.iter().any(|c| c.starts_with("ssmw_session=")), "{query}");
	}
	// The administrator's password still opens the door.
	let root = login_request("http://localhost:8080", support::ADMIN.0, support::ADMIN.1);
	let res = app.clone().oneshot(root).await.expect("res");
	assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn without_a_service_its_pages_are_not_there() {
	let app = app().await;
	for path in ["/api/auth/oidc/start", "/api/auth/oidc/callback?code=ana&state=st"] {
		assert_eq!(follow(&app, path, None).await.0, StatusCode::NOT_FOUND, "{path}");
	}
}

#[tokio::test]
async fn programs_need_a_token_and_no_cookie_will_do() {
	let app = app().await;
	let cookie = admin_cookie(&app).await;
	for req in [
		get_as("/api/v1/servers", None),
		get_as("/api/v1/servers", Some(&cookie)),
		Request::get("/api/v1/servers")
			.header(header::AUTHORIZATION, "Bearer ssmw_0000")
			.body(Body::empty())
			.expect("req"),
		Request::post("/api/v1/servers/00000000000000000000000000000001/query")
			.header(header::COOKIE, &cookie)
			.body(Body::from(r#"{ "sql": "SELECT 1" }"#))
			.expect("req"),
	] {
		let res = app.clone().oneshot(req).await.expect("res");
		assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
		assert_eq!(res.headers()[header::WWW_AUTHENTICATE], "Bearer");
		let body = to_bytes(res.into_body(), 4096).await.expect("body");
		assert!(body.starts_with(b"{\"error\":"), "{body:?}");
	}
	let open = support::app(AuthMode::None, &ASSETS, "").await;
	let req = Request::get("/api/v1/servers").header(header::HOST, "localhost");
	let res = open.oneshot(req.body(Body::empty()).expect("req")).await.expect("res");
	assert_eq!(
		res.status(),
		StatusCode::UNAUTHORIZED,
		"without sign-in there are no tokens"
	);
}
