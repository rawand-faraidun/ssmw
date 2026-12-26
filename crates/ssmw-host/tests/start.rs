//! Starting and stopping, as both products do it.

use std::net::SocketAddr;
use std::path::PathBuf;

use ssmw_host::{HostConfig, KEY_FILE, Running, VaultKey, start};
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
