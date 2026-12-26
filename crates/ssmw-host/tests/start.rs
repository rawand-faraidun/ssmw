//! Starting and stopping, as both products do it.

use std::net::SocketAddr;
use std::path::PathBuf;

use ssmw_host::{HostConfig, KEY_FILE, Running, SignIn, VaultKey, start};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

/// An empty folder for one test.
fn folder(name: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("ssmw-host-{name}-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	dir
}

async fn begin(config: HostConfig) -> Result<Running, String> {
	let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
	start(listener, config).await
}

async fn get(addr: SocketAddr, path: &str) -> String {
	let mut stream = TcpStream::connect(addr).await.expect("connect");
	let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
	stream.write_all(request.as_bytes()).await.expect("send");
	let mut answer = Vec::new();
	stream.read_to_end(&mut answer).await.expect("read");
	String::from_utf8_lossy(&answer).into_owned()
}

async fn end(running: Running) {
	running.stop_handle().stop();
	running.wait().await.expect("stops cleanly");
}

#[tokio::test]
async fn serves_until_stopped_and_starts_again_on_the_same_folder() {
	let dir = folder("again");
	let first = begin(HostConfig::new(dir.clone())).await.expect("start");
	let addr = first.addr();
	assert!(get(addr, "/readyz").await.starts_with("HTTP/1.1 200"));
	// Nobody said they take compressed files: the page comes as it is.
	let page = get(addr, "/").await;
	assert!(page.contains("<title>SSMW</title>"), "{page}");

	let second = begin(HostConfig::new(dir.clone())).await.expect_err("one at a time");
	assert!(second.contains("another SSMW is running"), "{second}");

	end(first).await;
	assert!(TcpStream::connect(addr).await.is_err());
	end(
		begin(HostConfig::new(dir.clone()))
			.await
			.expect("the folder is free again"),
	)
	.await;
	let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_key_kept_elsewhere_leaves_no_key_file_and_must_stay_the_same() {
	let dir = folder("key");
	let with = |key: &str| HostConfig {
		vault_key: VaultKey::Given {
			text: key.to_owned().into(),
			place: "the test",
		},
		..HostConfig::new(dir.clone())
	};
	let (one, other) = (format!("{}=", "A".repeat(43)), format!("{}=", "E".repeat(43)));
	end(begin(with(&one)).await.expect("start")).await;
	assert!(!dir.join(KEY_FILE).exists());
	let refused = begin(with(&other)).await.expect_err("another key");
	assert!(refused.contains("the key from the test"), "{refused}");
	assert!(!refused.contains(&other), "the key itself is never shown");
	end(begin(with(&one)).await.expect("the right key again")).await;
	let _ = std::fs::remove_dir_all(&dir);
}

/// One request, with these header lines instead of the usual `Host`.
async fn ask(addr: SocketAddr, method: &str, path: &str, headers: &[&str]) -> String {
	let mut stream = TcpStream::connect(addr).await.expect("connect");
	let headers = headers.join("\r\n");
	let request = format!("{method} {path} HTTP/1.1\r\n{headers}\r\nConnection: close\r\n\r\n");
	stream.write_all(request.as_bytes()).await.expect("send");
	let mut answer = Vec::new();
	stream.read_to_end(&mut answer).await.expect("read");
	String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test]
async fn only_the_apps_own_windows_get_in() {
	let dir = folder("windows");
	let running = begin(HostConfig {
		sign_in: SignIn::OwnWindows,
		..HostConfig::new(dir.clone())
	})
	.await
	.expect("start");
	let addr = running.addr();
	let host = format!("Host: {addr}");
	let status = |answer: &str| answer.split(' ').nth(1).unwrap_or_default().to_owned();

	// Nothing answers without the cookie, not even whether SSMW is there.
	for path in [
		"/",
		"/healthz",
		"/readyz",
		"/api/auth/status",
		"/ws",
		"/enter",
		"/enter?ticket=",
	] {
		assert_eq!(status(&ask(addr, "GET", path, &[&host]).await), "403", "{path}");
	}

	let address = running.window_address().expect("an address for the window");
	let enter = address
		.strip_prefix(&format!("http://{addr}"))
		.expect("on this address");
	// Asked for as something else, the ticket isn't used up.
	assert_eq!(status(&ask(addr, "POST", enter, &[&host]).await), "403");
	assert_eq!(status(&ask(addr, "GET", enter, &["Host: evil.test"]).await), "421");
	let answer = ask(addr, "GET", enter, &[&host]).await;
	assert_eq!(status(&answer), "303", "{answer}");
	assert!(answer.contains("location: /\r\n"), "{answer}");
	let cookie = answer
		.lines()
		.find_map(|l| l.strip_prefix("set-cookie: "))
		.expect("a cookie");
	assert!(cookie.ends_with("; Path=/; HttpOnly; SameSite=Strict"), "{cookie}");
	let cookie = format!("Cookie: {}", cookie.split(';').next().expect("pair"));
	assert_eq!(
		status(&ask(addr, "GET", enter, &[&host]).await),
		"403",
		"the ticket works once"
	);

	let page = ask(addr, "GET", "/", &[&host, &cookie]).await;
	assert_eq!(status(&page), "200");
	assert!(page.contains("connect-src 'self' ipc: http://ipc.localhost;"), "{page}");

	// The right cookie from the wrong place.
	let port = addr.port();
	for (headers, why) in [
		(vec![format!("Host: localhost:{port}")], "another name"),
		(
			vec![format!("Host: evil.test:{port}")],
			"another name for the same address",
		),
		(
			vec![host.clone(), format!("Origin: http://127.0.0.1:{}", port ^ 1)],
			"a page of another port",
		),
		(vec![host.clone(), "Origin: null".into()], "a page without an origin"),
		(
			vec![
				host.clone(),
				format!("Origin: http://{addr}"),
				"Origin: http://evil.test".into(),
			],
			"two origins",
		),
	] {
		let mut headers: Vec<&str> = headers.iter().map(String::as_str).collect();
		headers.push(&cookie);
		assert_eq!(
			status(&ask(addr, "GET", "/api/auth/status", &headers).await),
			"421",
			"{why}"
		);
	}
	let own = format!("Origin: http://{addr}");
	assert_eq!(
		status(&ask(addr, "GET", "/api/auth/status", &[&host, &own, &cookie]).await),
		"200"
	);
	let wrong = "Cookie: ssmw_window=0000000000000000000000000000000000000000000000000000000000000000";
	assert_eq!(status(&ask(addr, "GET", "/", &[&host, wrong]).await), "403");

	end(running).await;
	let _ = std::fs::remove_dir_all(&dir);
}
