//! The server under load: many people at once, and one very large result. It starts the real program, and only on
//! request, because the numbers mean something in a release build alone:
//!
//! ```text
//! cargo test --release -p ssmw --test load -- --ignored --nocapture
//! ```
//!
//! Needs `SSMW_TEST_SQL_SERVER` and `MSSQL_SA_PASSWORD`, and Linux to say how much memory the server takes.

#![allow(clippy::print_stdout, clippy::print_stderr, reason = "its numbers are the point")]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures_util::{SinkExt as _, StreamExt as _};
use ssmw_domain::connection::{AuthMethod, ConnectionOptions, EnvironmentTag, LoginProfile, ServerRegistration};
use ssmw_domain::objects::ObjectRef;
use ssmw_domain::query::{ExecBatch, QueryEvent};
use ssmw_domain::{Id, LoginProfileId, Name, RegistrationId, Secret, ServerAddress};
use ssmw_protocol::{Call, CatalogCall, ClientFrame, ExplorerCall, PROTOCOL_VERSION, QueryCall, Reply, ServerFrame};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// People at once, each with a server open and a query window that streams.
const PEOPLE: usize = 50;
/// What each of them reads.
const ROWS_EACH: u64 = 20_000;
/// What one person reads alone.
const ROWS_ALONE: u64 = 1_000_000;

/// The program, stopped when the test ends however it ends.
struct Server {
	child: Child,
	addr: SocketAddr,
	dir: PathBuf,
}

impl Drop for Server {
	fn drop(&mut self) {
		let _ = self.child.kill();
		let _ = self.child.wait();
		let _ = std::fs::remove_dir_all(&self.dir);
	}
}

impl Server {
	async fn start() -> Self {
		let free = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
		let addr = free.local_addr().expect("address");
		drop(free);
		let dir = std::env::temp_dir().join(format!("ssmw-load-{}", std::process::id()));
		let child = Command::new(env!("CARGO_BIN_EXE_ssmw"))
			.env("SSMW_BIND", addr.to_string())
			.env("SSMW_DATA_DIR", &dir)
			.env_remove("MSSQL_SA_PASSWORD")
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.spawn()
			.expect("the server starts");
		let server = Self { child, addr, dir };
		for _ in 0..200 {
			if TcpStream::connect(addr).await.is_ok() {
				return server;
			}
			tokio::time::sleep(Duration::from_millis(50)).await;
		}
		panic!("the server doesn't listen");
	}

	/// Memory in MiB: now, and at most so far.
	fn memory(&self) -> (u64, u64) {
		let status = std::fs::read_to_string(format!("/proc/{}/status", self.child.id())).unwrap_or_default();
		let of = |name: &str| {
			status
				.lines()
				.find_map(|line| line.strip_prefix(name))
				.and_then(|rest| rest.trim().trim_end_matches(" kB").parse::<u64>().ok())
				.map_or(0, |kib| kib / 1024)
		};
		(of("VmRSS:"), of("VmHWM:"))
	}
}

/// One browser tab.
struct Tab {
	socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
	next: u32,
}

/// What came back from a script.
#[derive(Default)]
struct Streamed {
	rows: u64,
	/// How long another call on the same socket took meanwhile.
	pings: Vec<Duration>,
	took: Duration,
}

impl Tab {
	async fn open(addr: SocketAddr) -> Self {
		let mut request = format!("ws://{addr}/ws").into_client_request().expect("request");
		let origin = format!("http://{addr}").parse().expect("origin");
		request.headers_mut().insert("origin", origin);
		let (socket, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
		let mut tab = Self { socket, next: 0 };
		tab
			.send(&ClientFrame::Hello {
				protocol: PROTOCOL_VERSION,
				build: option_env!("SSMW_BUILD").unwrap_or("dev").to_owned(),
				resume: None,
			})
			.await;
		assert!(matches!(tab.frame().await, ServerFrame::Welcome { .. }));
		tab
	}

	async fn send(&mut self, frame: &ClientFrame) {
		let bytes = ssmw_protocol::encode(frame).expect("encode");
		self.socket.send(Message::Binary(bytes.into())).await.expect("send");
	}

	async fn frame(&mut self) -> ServerFrame {
		loop {
			match self.socket.next().await {
				Some(Ok(Message::Binary(bytes))) => return ssmw_protocol::decode(&bytes).expect("decode"),
				Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
				other => panic!("the socket ended: {other:?}"),
			}
		}
	}

	async fn start(&mut self, call: impl Into<Call>) -> u32 {
		self.next += 1;
		let (id, call) = (self.next, call.into());
		self.send(&ClientFrame::Call { id, call }).await;
		id
	}

	async fn call(&mut self, call: impl Into<Call>) -> Reply {
		let asked = self.start(call).await;
		match self.frame().await {
			ServerFrame::Reply { id, result } if id == asked => result.expect("an answer"),
			other => panic!("not the answer: {other:?}"),
		}
	}

	/// Opens the server and a query window.
	async fn connect(&mut self, server: RegistrationId) -> (u32, u32) {
		let call = CatalogCall::Connect {
			server,
			login: None,
			secret: None,
		};
		let Reply::Connected { connection, .. } = self.call(call).await else {
			panic!("not connected")
		};
		let call = QueryCall::Open {
			connection,
			database: None,
			quiet: false,
		};
		let Reply::QueryOpened { query, .. } = self.call(call).await else {
			panic!("no query window")
		};
		(connection, query)
	}

	/// Runs a script that returns `rows` rows, asking for something small all the while. `wait`: before anything of it
	/// is read, as in a browser that is busy.
	async fn stream(&mut self, query: u32, rows: u64, wait: Duration) -> Streamed {
		let text = format!(
			"SELECT TOP ({rows}) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS id, a.name, CAST(a.object_id AS bigint) * 7 \
			 AS number, SYSDATETIME() AS at, NEWID() AS guid, CAST(b.column_id * 1.25 AS decimal(18, 4)) AS price FROM \
			 sys.all_objects AS a CROSS JOIN sys.all_columns AS b;"
		);
		let begun = Instant::now();
		let script = self
			.start(QueryCall::Execute {
				query,
				batches: vec![ExecBatch {
					text,
					start_line: 0,
					repeat: 1,
					stop_on_error: false,
					always: false,
				}],
				max_rows: rows,
			})
			.await;
		tokio::time::sleep(wait).await;
		let mut got = Streamed::default();
		let mut ping = (self.start(Call::Ping { nonce: 1 }).await, Instant::now());
		loop {
			match self.frame().await {
				ServerFrame::Event {
					event: QueryEvent::Rows(batch),
					..
				} => got.rows += u64::from(batch.rows),
				ServerFrame::Event {
					event: QueryEvent::Message(message),
					..
				} => assert!(message.class <= 10, "{message:?}"),
				ServerFrame::Reply { id, result } if id == script => {
					result.expect("the script runs");
					break;
				}
				ServerFrame::Reply { id, .. } if id == ping.0 => {
					got.pings.push(ping.1.elapsed());
					ping = (self.start(Call::Ping { nonce: 1 }).await, Instant::now());
				}
				_ => {}
			}
		}
		got.took = begun.elapsed();
		// The last one is still on its way.
		while !matches!(self.frame().await, ServerFrame::Reply { id, .. } if id == ping.0) {}
		got
	}
}

/// The middle, 95 of 100, and the slowest, in milliseconds.
fn spread(mut times: Vec<Duration>) -> (u128, u128, u128) {
	times.sort_unstable();
	let at = |percent: usize| times[(times.len() - 1) * percent / 100].as_millis();
	(at(50), at(95), at(100))
}

#[allow(clippy::cast_precision_loss, reason = "a rate to read")]
fn per_second(rows: u64, took: Duration) -> f64 {
	rows as f64 / took.as_secs_f64()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes a SQL Server to itself for a minute; the numbers are for release builds"]
async fn many_people_and_a_large_result() {
	let (Ok(address), Ok(password)) = (
		std::env::var("SSMW_TEST_SQL_SERVER"),
		std::env::var("MSSQL_SA_PASSWORD"),
	) else {
		eprintln!("no SQL Server");
		return;
	};
	let server = Server::start().await;
	let id = save_server(server.addr, &address, password).await;
	println!("idle: {} MiB", server.memory().0);

	let mut tabs = everybody(&server, id).await;
	let (_, first) = server.memory();
	// Again, after they all left: what the first ones took is used again.
	for tab in &mut tabs {
		tab.send(&ClientFrame::Bye).await;
	}
	drop(tabs);
	let mut tabs = everybody(&server, id).await;
	let (_, second) = server.memory();
	assert!(
		second < first + first / 3,
		"memory grows with each round: {first}, then {second} MiB"
	);

	// One of them reads a million rows, and another one asks for as many and then doesn't take them.
	let mut one = tabs.pop().expect("a tab");
	let (_, query) = one.connect(id).await;
	let got = one.stream(query, ROWS_ALONE, Duration::ZERO).await;
	assert_eq!(got.rows, ROWS_ALONE, "every row arrives");
	let rate = per_second(got.rows, got.took);
	println!(
		"{ROWS_ALONE} rows: {:.1?}, {rate:.0} a second, small calls {:?}",
		got.took,
		spread(got.pings)
	);
	println!("memory: {:?} MiB (now, at most)", server.memory());
	let before = server.memory().0;
	let got = one.stream(query, ROWS_ALONE, Duration::from_secs(5)).await;
	assert_eq!(got.rows, ROWS_ALONE, "nothing is lost while the browser is busy");
	let (_, most) = server.memory();
	println!("a browser that takes nothing for 5 s: at most {most} MiB, {before} before");
	assert!(most < 512, "rows nobody takes pile up: {most} MiB");
	for tab in &mut tabs {
		tab.send(&ClientFrame::Bye).await;
	}
	drop(tabs);
	tokio::time::sleep(Duration::from_secs(3)).await;
	println!("afterwards: {} MiB", server.memory().0);
}

/// Everybody opens the server, looks at it, and runs something, at the same time.
async fn everybody(server: &Server, id: RegistrationId) -> Vec<Tab> {
	let begun = Instant::now();
	let people: Vec<_> = (0..PEOPLE)
		.map(|_| {
			let addr = server.addr;
			tokio::spawn(async move {
				let mut tab = Tab::open(addr).await;
				let at = Instant::now();
				let (connection, query) = tab.connect(id).await;
				let opened = at.elapsed();
				let at = Instant::now();
				tab
					.call(ExplorerCall::Children {
						connection,
						node: ObjectRef::server(),
					})
					.await;
				let looked = at.elapsed();
				let got = tab.stream(query, ROWS_EACH, Duration::ZERO).await;
				(tab, opened, looked, got)
			})
		})
		.collect();
	let (mut tabs, mut opened, mut looked, mut pings, mut rows) = (vec![], vec![], vec![], vec![], 0);
	for person in people {
		let (tab, open, look, got) = person.await.expect("everybody gets there");
		assert_eq!(got.rows, ROWS_EACH, "every row arrives");
		rows += got.rows;
		tabs.push(tab);
		opened.push(open);
		looked.push(look);
		pings.extend(got.pings);
	}
	let took = begun.elapsed();
	let slowest_answer = spread(pings.clone()).1;
	println!(
		"{PEOPLE} people: {rows} rows in {took:.1?}, {:.0} a second",
		per_second(rows, took)
	);
	println!("open a server, ms (middle, 95%, slowest): {:?}", spread(opened));
	println!("read the tree: {:?}", spread(looked));
	println!(
		"a small call while rows stream: {:?} of {}",
		spread(pings.clone()),
		pings.len()
	);
	let (now, most) = server.memory();
	println!("memory: {now} MiB, at most {most}");
	assert!(
		slowest_answer < 1_000,
		"small calls wait behind rows: {slowest_answer} ms"
	);
	assert!(most < 512, "{most} MiB for {PEOPLE} people");
	tabs
}

/// Saves the SQL Server, with its password, for everybody who comes.
async fn save_server(addr: SocketAddr, address: &str, password: String) -> RegistrationId {
	let login = LoginProfile {
		id: LoginProfileId(Id::from_u128(1)),
		label: Name::new("sa").expect("name"),
		auth: AuthMethod::SqlServer { user: "sa".into() },
		remember_secret: true,
		has_secret: false,
		default_database: None,
	};
	let call = CatalogCall::SaveServer {
		server: ServerRegistration {
			id: RegistrationId(Id::from_u128(0)),
			name: Name::new("Load").expect("name"),
			address: ServerAddress::parse(address).expect("address"),
			group: None,
			environment: EnvironmentTag::default(),
			favorite: false,
			options: ConnectionOptions {
				trust_server_certificate: true,
				..ConnectionOptions::default()
			},
			logins: vec![login],
			default_login: None,
			notes: String::new(),
		},
		secrets: vec![(0, Secret(password))],
	};
	match Tab::open(addr).await.call(call).await {
		Reply::ServerSaved(saved) => saved.id,
		other => panic!("not saved: {other:?}"),
	}
}
