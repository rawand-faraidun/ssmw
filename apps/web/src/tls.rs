//! HTTPS without a proxy in front: `SSMW_TLS_CERT` and `SSMW_TLS_KEY`. The files are read again while SSMW runs, so a
//! renewed certificate needs no restart.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use native_tls::{Identity, Protocol};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio_native_tls::{TlsAcceptor, TlsStream};
use zeroize::Zeroizing;

/// How often the files are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// A browser that connects and says nothing (or not TLS) is let go after this long.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);
/// Handshakes at the same time; more wait in the system's queue.
const MOST_HANDSHAKES: usize = 128;

/// A certificate (with those between it and the root) and its key, both PEM.
#[derive(Debug, Clone)]
pub(crate) struct Files {
	pub(crate) cert: PathBuf,
	pub(crate) key: PathBuf,
}

type Read = (Vec<u8>, Zeroizing<Vec<u8>>);

impl Files {
	fn read(&self) -> Result<Read, String> {
		let read =
			|path: &Path, what: &str| std::fs::read(path).map_err(|e| format!("{what}: cannot read {}: {e}", path.display()));
		Ok((
			read(&self.cert, "SSMW_TLS_CERT")?,
			Zeroizing::new(read(&self.key, "SSMW_TLS_KEY")?),
		))
	}
}

fn acceptor((cert, key): &Read) -> Result<TlsAcceptor, String> {
	if !key.windows(27).any(|w| w == b"-----BEGIN PRIVATE KEY-----") {
		return Err(
			"SSMW_TLS_KEY: the key must be PEM in PKCS#8 form, without a passphrase (BEGIN PRIVATE KEY). To convert one: \
			 openssl pkcs8 -topk8 -nocrypt -in key.pem -out key8.pem"
				.to_owned(),
		);
	}
	let wrong = |e: native_tls::Error| format!("SSMW_TLS_CERT and SSMW_TLS_KEY don't make a certificate: {e}");
	let identity = Identity::from_pkcs8(cert, key).map_err(wrong)?;
	native_tls::TlsAcceptor::builder(identity)
		.min_protocol_version(Some(Protocol::Tlsv12))
		.build()
		.map(TlsAcceptor::from)
		.map_err(wrong)
}

/// Listens for HTTPS.
pub(crate) struct TlsListener {
	addr: SocketAddr,
	ready: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
}

impl TlsListener {
	/// Fails when the files don't fit; later changes that don't are logged, and the old certificate stays.
	pub(crate) fn new(listener: TcpListener, files: Files) -> Result<Self, String> {
		Self::looking(listener, files, LOOK_EVERY)
	}

	fn looking(listener: TcpListener, files: Files, every: Duration) -> Result<Self, String> {
		let addr = listener.local_addr().map_err(|e| e.to_string())?;
		let read = files.read()?;
		let current = Arc::new(RwLock::new(acceptor(&read)?));
		let (send, ready) = mpsc::channel(MOST_HANDSHAKES);
		tokio::spawn(renew(files, read, Arc::clone(&current), every));
		tokio::spawn(accept(listener, current, send));
		Ok(Self { addr, ready })
	}
}

impl axum::serve::Listener for TlsListener {
	type Io = TlsStream<TcpStream>;
	type Addr = SocketAddr;

	async fn accept(&mut self) -> (Self::Io, Self::Addr) {
		match self.ready.recv().await {
			Some(connection) => connection,
			// The task below ends with this listener only.
			None => std::future::pending().await,
		}
	}

	fn local_addr(&self) -> io::Result<Self::Addr> {
		Ok(self.addr)
	}
}

/// Takes connections, each with a handshake of its own, so a slow one holds up nobody else.
async fn accept(
	listener: TcpListener,
	current: Arc<RwLock<TlsAcceptor>>,
	ready: mpsc::Sender<(TlsStream<TcpStream>, SocketAddr)>,
) {
	let turns = Arc::new(Semaphore::new(MOST_HANDSHAKES));
	loop {
		let Ok(turn) = Arc::clone(&turns).acquire_owned().await else {
			return;
		};
		let accepted = tokio::select! {
			accepted = listener.accept() => accepted,
			() = ready.closed() => return,
		};
		let (stream, from) = match accepted {
			Ok(accepted) => accepted,
			Err(err) => {
				// Too many open files, or the browser is gone already. Neither gets better by asking at once.
				tracing::debug!(%err, "a connection was not taken");
				tokio::time::sleep(Duration::from_millis(100)).await;
				continue;
			}
		};
		let acceptor = current.read().unwrap_or_else(PoisonError::into_inner).clone();
		let ready = ready.clone();
		tokio::spawn(async move {
			match tokio::time::timeout(HANDSHAKE_LIMIT, acceptor.accept(stream)).await {
				Ok(Ok(stream)) => {
					let _ = ready.send((stream, from)).await;
				}
				Ok(Err(err)) => tracing::debug!(%err, %from, "no TLS handshake"),
				Err(_) => tracing::debug!(%from, "no TLS handshake in time"),
			}
			drop(turn);
		});
	}
}

/// HTTPS for the health check. It asks this computer's own SSMW, whose certificate names the address that people open
/// and may be one that signed itself: no certificate is asked for there. A server anywhere else needs a valid one.
pub(crate) fn to_server(host: &str, stream: std::net::TcpStream) -> io::Result<Box<dyn crate::ReadWrite>> {
	let here = stays_here(stream.local_addr()?.ip(), stream.peer_addr()?.ip());
	connect(host, stream, here)
}

/// Whether a connection between these two never leaves this computer.
fn stays_here(from: IpAddr, to: IpAddr) -> bool {
	to.to_canonical().is_loopback() || from == to
}

fn connect(host: &str, stream: std::net::TcpStream, here: bool) -> io::Result<Box<dyn crate::ReadWrite>> {
	let connector = native_tls::TlsConnector::builder()
		.danger_accept_invalid_certs(here)
		.danger_accept_invalid_hostnames(here)
		.build()
		.map_err(io::Error::other)?;
	let stream = connector.connect(host, stream).map_err(io::Error::other)?;
	Ok(Box::new(stream))
}

/// Takes a renewed certificate over.
async fn renew(files: Files, mut known: Read, current: Arc<RwLock<TlsAcceptor>>, every: Duration) {
	let current = Arc::downgrade(&current);
	loop {
		tokio::time::sleep(every).await;
		let Some(current) = current.upgrade() else { return };
		// Written one after the other: until both fit, the old pair stays.
		let read = match files.read() {
			Ok(read) if read == known => continue,
			Ok(read) => read,
			Err(err) => {
				tracing::warn!("{err}; the certificate in use stays");
				continue;
			}
		};
		match acceptor(&read) {
			Ok(new) => {
				*current.write().unwrap_or_else(PoisonError::into_inner) = new;
				known = read;
				tracing::info!("the certificate was renewed");
			}
			Err(err) => tracing::warn!("{err}; the certificate in use stays"),
		}
	}
}

#[cfg(test)]
mod tests {
	use axum::serve::Listener as _;
	use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

	use super::*;

	/// A new certificate that signs itself, made by the `openssl` command; `false` where there is none.
	fn make(files: &Files, kind: &[&str]) -> bool {
		let made = std::process::Command::new("openssl")
			.args(["req", "-x509", "-nodes", "-days", "2", "-subj", "/CN=localhost"])
			.args(kind)
			.arg("-keyout")
			.arg(&files.key)
			.arg("-out")
			.arg(&files.cert)
			.output();
		made.is_ok_and(|made| made.status.success())
	}

	fn files(name: &str) -> Files {
		let dir = std::env::temp_dir().join(format!("ssmw-tls-{name}-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("a folder");
		Files {
			cert: dir.join("cert.pem"),
			key: dir.join("key.pem"),
		}
	}

	/// Connects, and says which certificate it was shown.
	async fn shown(addr: SocketAddr) -> Vec<u8> {
		let connector = native_tls::TlsConnector::builder()
			.danger_accept_invalid_certs(true)
			.build()
			.expect("connector");
		let stream = TcpStream::connect(addr).await.expect("connect");
		let mut stream = tokio_native_tls::TlsConnector::from(connector)
			.connect("localhost", stream)
			.await
			.expect("handshake");
		stream.write_all(b"ping").await.expect("write");
		let mut back = [0; 4];
		stream.read_exact(&mut back).await.expect("read");
		assert_eq!(&back, b"ping");
		let certificate = stream.get_ref().peer_certificate().expect("certificate");
		certificate.expect("one").to_der().expect("der")
	}

	#[tokio::test]
	async fn answers_with_tls_and_takes_a_renewed_certificate_over() {
		let files = files("renew");
		if !make(&files, &["-newkey", "rsa:2048"]) {
			return;
		}
		let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
		let addr = listener.local_addr().expect("address");
		let mut tls = TlsListener::looking(listener, files.clone(), Duration::from_millis(20)).expect("fits");
		tokio::spawn(async move {
			loop {
				let (mut stream, _) = tls.accept().await;
				let mut word = [0; 4];
				if stream.read_exact(&mut word).await.is_ok() {
					let _ = stream.write_all(&word).await;
				}
			}
		});
		// One that says nothing, and one that doesn't speak TLS, hold up nobody.
		let _silent = TcpStream::connect(addr).await.expect("connect");
		let mut plain = TcpStream::connect(addr).await.expect("connect");
		plain.write_all(b"GET / HTTP/1.1\r\n\r\n").await.expect("write");
		let first = shown(addr).await;

		// Half of a new pair changes nothing.
		std::fs::write(&files.cert, "not yet").expect("write");
		tokio::time::sleep(Duration::from_millis(100)).await;
		assert_eq!(shown(addr).await, first);
		let elliptic = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1"];
		assert!(make(&files, &elliptic), "a second certificate");
		let mut now = first.clone();
		for _ in 0..100 {
			now = shown(addr).await;
			if now != first {
				break;
			}
			tokio::time::sleep(Duration::from_millis(20)).await;
		}
		assert_ne!(now, first, "the renewed one is shown");
		let _ = std::fs::remove_dir_all(files.key.parent().expect("folder"));
	}

	#[tokio::test]
	async fn the_health_check_takes_any_certificate_on_this_computer_only() {
		let files = files("health");
		if !make(&files, &["-newkey", "rsa:2048"]) {
			return;
		}
		let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
		let addr = listener.local_addr().expect("address");
		let mut tls = TlsListener::new(listener, files.clone()).expect("fits");
		tokio::spawn(async move {
			loop {
				tls.accept().await;
			}
		});
		let plain = move || std::net::TcpStream::connect(addr).expect("connect");
		let (own, elsewhere) = tokio::task::spawn_blocking(move || {
			(
				to_server("127.0.0.1", plain()).map(drop),
				connect("localhost", plain(), false).map(drop),
			)
		})
		.await
		.expect("asked");
		assert!(own.is_ok(), "{own:?}");
		assert!(elsewhere.is_err(), "a certificate that signed itself is refused");
		let _ = std::fs::remove_dir_all(files.key.parent().expect("folder"));

		let ip = |text: &str| text.parse::<IpAddr>().expect("address");
		assert!(stays_here(ip("127.0.0.1"), ip("127.0.0.2")));
		assert!(stays_here(ip("::1"), ip("::1")));
		assert!(stays_here(ip("::ffff:127.0.0.1"), ip("::ffff:127.0.0.1")));
		assert!(stays_here(ip("192.168.1.5"), ip("192.168.1.5")));
		assert!(!stays_here(ip("192.168.1.5"), ip("192.168.1.6")));
	}

	#[tokio::test]
	async fn files_that_do_not_fit_say_so() {
		let files = files("wrong");
		let start = async || {
			let listener = TcpListener::bind("127.0.0.1:0").await.expect("listen");
			TlsListener::new(listener, files.clone()).err().unwrap_or_default()
		};
		assert!(start().await.contains("SSMW_TLS_CERT: cannot read"));
		std::fs::write(&files.cert, "no certificate").expect("write");
		std::fs::write(&files.key, "-----BEGIN EC PRIVATE KEY-----").expect("write");
		assert!(start().await.contains("PKCS#8"));
		std::fs::write(
			&files.key,
			"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
		)
		.expect("write");
		assert!(start().await.contains("don't make a certificate"));
		let _ = std::fs::remove_dir_all(files.key.parent().expect("folder"));
	}
}
