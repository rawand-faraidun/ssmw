//! End-to-end WebSocket tests against a real listening server.

mod support;

use axum::body::Body;
use axum::http::{Request, header};
use futures_util::{SinkExt, StreamExt};
use ssmw_application::auth::AuthMode;
use ssmw_protocol::http::{CONTENT_TYPE, LoginRequest};
use ssmw_protocol::{
	Call, CatalogCall, ClientFrame, ExplorerCall, PROTOCOL_VERSION, QueryCall, Reply, ServerFrame, decode, encode,
};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request as WsRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tower::ServiceExt;

/// Starts a server and returns its address plus a valid session cookie.
async fn spawn_server() -> (std::net::SocketAddr, String) {
	spawn(support::app(AuthMode::Local, &[], "").await).await
}

async fn spawn(app: axum::Router) -> (std::net::SocketAddr, String) {
	let login = LoginRequest {
		username: support::ADMIN.0.into(),
		password: support::ADMIN.1.into(),
	};
	let req = Request::post("/api/auth/login")
		.header(header::HOST, "x")
		.header(header::ORIGIN, "http://x")
		.header(header::CONTENT_TYPE, CONTENT_TYPE)
		.body(Body::from(encode(&login).expect("encode")))
		.expect("req");
	let res = app.clone().oneshot(req).await.expect("login");
	let cookie = res.headers()[header::SET_COOKIE].to_str().expect("cookie");
	let cookie = cookie.split(';').next().expect("pair").to_owned();
	let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
	let addr = listener.local_addr().expect("addr");
	tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
	(addr, cookie)
}

fn request(addr: std::net::SocketAddr, origin: &str, cookie: Option<&str>) -> WsRequest {
	let mut req = format!("ws://{addr}/ws").into_client_request().expect("request");
	req
		.headers_mut()
		.insert("origin", HeaderValue::from_str(origin).expect("origin"));
	if let Some(cookie) = cookie {
		req
			.headers_mut()
			.insert("cookie", HeaderValue::from_str(cookie).expect("cookie"));
	}
	req
}

async fn send(ws: &mut (impl SinkExt<Message> + Unpin), frame: &ClientFrame) {
	let bytes = encode(frame).expect("encode");
	assert!(ws.send(Message::Binary(bytes.into())).await.is_ok(), "send");
}

#[tokio::test]
async fn handshake_and_ping() {
	let (addr, cookie) = spawn_server().await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");

	send(
		&mut ws,
		&ClientFrame::Hello {
			protocol: PROTOCOL_VERSION,
			build: "test".into(),
			resume: None,
		},
	)
	.await;
	let Some(Ok(Message::Binary(bytes))) = ws.next().await else {
		panic!("no welcome")
	};
	let ServerFrame::Welcome { protocol, server, .. } = decode(&bytes).expect("decode") else {
		panic!("not welcome")
	};
	assert_eq!(protocol, PROTOCOL_VERSION);
	assert_eq!(server.version, "9.9.9");

	send(
		&mut ws,
		&ClientFrame::Call {
			id: 42,
			call: Call::Ping { nonce: 7 },
		},
	)
	.await;
	let Some(Ok(Message::Binary(bytes))) = ws.next().await else {
		panic!("no reply")
	};
	let expected = ServerFrame::Reply {
		id: 42,
		result: Ok(Reply::Pong { nonce: 7 }),
	};
	assert_eq!(decode::<ServerFrame>(&bytes).expect("decode"), expected);
}

#[tokio::test]
async fn foreign_origin_is_refused() {
	let (addr, cookie) = spawn_server().await;
	let err = tokio_tungstenite::connect_async(request(addr, "http://evil.example", Some(&cookie))).await;
	let err = err.expect_err("must fail");
	assert!(err.to_string().contains("403"), "{err}");
}

#[tokio::test]
async fn unauthenticated_upgrade_is_refused() {
	let (addr, _) = spawn_server().await;
	let origin = format!("http://{addr}");
	let err = tokio_tungstenite::connect_async(request(addr, &origin, None))
		.await
		.expect_err("must fail");
	assert!(err.to_string().contains("401"), "{err}");
	let forged = Some("ssmw_session=forged");
	let err = tokio_tungstenite::connect_async(request(addr, &origin, forged))
		.await
		.expect_err("must fail");
	assert!(err.to_string().contains("401"), "{err}");
}

#[tokio::test]
async fn calls_before_hello_close_the_socket() {
	let (addr, cookie) = spawn_server().await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	send(
		&mut ws,
		&ClientFrame::Call {
			id: 1,
			call: Call::Ping { nonce: 1 },
		},
	)
	.await;
	let Some(Ok(Message::Binary(bytes))) = ws.next().await else {
		panic!("no frame")
	};
	assert!(matches!(
		decode::<ServerFrame>(&bytes).expect("decode"),
		ServerFrame::Rejected { .. }
	));
	assert!(matches!(ws.next().await, None | Some(Ok(Message::Close(_)) | Err(_))));
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The next protocol frame; keepalive pings in between are skipped (the client answers them itself).
async fn next_frame(ws: &mut Socket) -> Option<ServerFrame> {
	loop {
		match ws.next().await? {
			Ok(Message::Binary(bytes)) => return Some(decode(&bytes).expect("decode")),
			Ok(Message::Ping(_) | Message::Pong(_)) => {}
			_ => return None,
		}
	}
}

async fn call(ws: &mut Socket, id: u32, call: impl Into<Call>) -> ServerFrame {
	let call = call.into();
	send(ws, &ClientFrame::Call { id, call }).await;
	next_frame(ws).await.expect("no reply")
}

async fn hello(ws: &mut Socket, build: &str) -> ServerFrame {
	let hello = ClientFrame::Hello {
		protocol: PROTOCOL_VERSION,
		build: build.into(),
		resume: None,
	};
	send(ws, &hello).await;
	next_frame(ws).await.expect("no answer to hello")
}

#[tokio::test]
async fn a_page_from_another_build_is_told_to_reload() {
	let (addr, cookie) = spawn_server().await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	// Same protocol version, other build: its calls could mean something else to this server.
	let ServerFrame::Rejected { reload, reason } = hello(&mut ws, "an-older-build").await else {
		panic!("a stale page was let in")
	};
	assert!(reload, "{reason}");
	assert!(next_frame(&mut ws).await.is_none(), "the socket closes");
}

fn fast_keepalive() -> ssmw_adapter_http::Keepalive {
	ssmw_adapter_http::Keepalive {
		ping_every: std::time::Duration::from_millis(50),
		silence_limit: std::time::Duration::from_millis(1000),
		recheck_every: std::time::Duration::from_millis(100),
	}
}

#[tokio::test]
async fn an_idle_socket_is_pinged_and_stays_open() {
	let (addr, cookie) = spawn(support::app_with_keepalive(fast_keepalive()).await).await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	assert!(matches!(hello(&mut ws, "test").await, ServerFrame::Welcome { .. }));
	// Idle for three silence limits: reading answers the pings, which is all the server needs to hear.
	let mut pings = 0;
	let idle = tokio::time::sleep(std::time::Duration::from_millis(3000));
	tokio::pin!(idle);
	loop {
		tokio::select! {
			() = &mut idle => break,
			message = ws.next() => match message {
				Some(Ok(Message::Ping(_))) => pings += 1,
				other => panic!("unexpected while idle: {other:?}"),
			},
		}
	}
	assert!(pings >= 5, "{pings} pings in 3 s");
	let reply = call(&mut ws, 1, Call::Ping { nonce: 3 }).await;
	assert_eq!(
		reply,
		ServerFrame::Reply {
			id: 1,
			result: Ok(Reply::Pong { nonce: 3 })
		}
	);
}

#[tokio::test]
async fn a_silent_socket_is_closed() {
	let (addr, cookie) = spawn(support::app_with_keepalive(fast_keepalive()).await).await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	assert!(matches!(hello(&mut ws, "test").await, ServerFrame::Welcome { .. }));
	// Not reading means not answering pings: to the server this browser is gone.
	tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
	assert!(next_frame(&mut ws).await.is_none(), "the server hung up");
}

#[tokio::test]
async fn signing_out_ends_the_open_socket() {
	let app = support::app_with_keepalive(fast_keepalive()).await;
	let (addr, cookie) = spawn(app.clone()).await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	assert!(matches!(hello(&mut ws, "test").await, ServerFrame::Welcome { .. }));

	let logout = Request::post("/api/auth/logout")
		.header(header::HOST, "x")
		.header(header::ORIGIN, "http://x")
		.header(header::COOKIE, &cookie)
		.body(Body::empty())
		.expect("req");
	assert!(app.oneshot(logout).await.expect("logout").status().is_success());

	// The socket notices at its next session check and sends the page back to the sign-in gate.
	let ServerFrame::Rejected { reload, .. } = next_frame(&mut ws).await.expect("a goodbye frame") else {
		panic!("expected the session-ended frame")
	};
	assert!(reload);
	assert!(next_frame(&mut ws).await.is_none(), "the socket closes");
}

#[tokio::test]
async fn connections_home_round_trip_over_the_socket() {
	use ssmw_domain::connection::{AuthMethod, ConnectionOptions, EnvironmentTag, LoginProfile, ServerRegistration};
	use ssmw_domain::{Id, LoginProfileId, Name, RegistrationId, Secret, ServerAddress};

	let (addr, cookie) = spawn_server().await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	send(
		&mut ws,
		&ClientFrame::Hello {
			protocol: PROTOCOL_VERSION,
			build: "test".into(),
			resume: None,
		},
	)
	.await;
	let _welcome = ws.next().await;

	let server = ServerRegistration {
		id: RegistrationId(Id::from_u128(0)),
		name: Name::new("Prod").expect("name"),
		address: ServerAddress::parse("sql01,1433").expect("addr"),
		group: None,
		environment: EnvironmentTag::default(),
		favorite: true,
		options: ConnectionOptions::default(),
		logins: vec![LoginProfile {
			id: LoginProfileId(Id::from_u128(0)),
			label: Name::new("sa").expect("name"),
			auth: AuthMethod::SqlServer { user: "sa".into() },
			remember_secret: true,
			has_secret: false,
			default_database: None,
		}],
		default_login: None,
		notes: String::new(),
	};
	let ServerFrame::Reply {
		id: 1,
		result: Ok(Reply::ServerSaved(saved)),
	} = call(
		&mut ws,
		1,
		CatalogCall::SaveServer {
			server,
			secrets: vec![(0, Secret("pw".into()))],
		},
	)
	.await
	else {
		panic!("save failed")
	};
	assert!(saved.logins[0].has_secret, "secret stored (encrypted)");

	let ServerFrame::Reply {
		result: Ok(Reply::Home { servers, .. }),
		..
	} = call(&mut ws, 2, CatalogCall::Home).await
	else {
		panic!("home failed")
	};
	assert_eq!(servers.len(), 1);

	// Connecting fails cleanly (no SQL Server here) with a database error, not a dropped socket.
	let reply = call(
		&mut ws,
		3,
		CatalogCall::Connect {
			server: saved.id,
			login: None,
			secret: None,
		},
	)
	.await;
	assert!(
		matches!(reply, ServerFrame::Reply { id: 3, result: Err(ref e) } if e.kind == ssmw_protocol::ErrorKind::Database),
		"{reply:?}"
	);

	let reply = call(&mut ws, 4, CatalogCall::DeleteServer { id: saved.id }).await;
	assert_eq!(
		reply,
		ServerFrame::Reply {
			id: 4,
			result: Ok(Reply::Done)
		}
	);
}

/// Full stack against the dev SQL Server: save a server with a remembered password, then connect with one click.
/// Skips unless `SSMW_TEST_SQL_SERVER` and `MSSQL_SA_PASSWORD` are set.
#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn saved_server_one_click_connect_against_sql_server() {
	use ssmw_domain::connection::{AuthMethod, ConnectionOptions, EnvironmentTag, LoginProfile, ServerRegistration};
	use ssmw_domain::{Id, LoginProfileId, Name, RegistrationId, Secret, ServerAddress};

	let (Ok(target), Ok(password)) = (
		std::env::var("SSMW_TEST_SQL_SERVER"),
		std::env::var("MSSQL_SA_PASSWORD"),
	) else {
		eprintln!("skipped: SSMW_TEST_SQL_SERVER / MSSQL_SA_PASSWORD not set");
		return;
	};
	let (addr, cookie) = spawn(support::app_with_sql_server().await).await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	send(
		&mut ws,
		&ClientFrame::Hello {
			protocol: PROTOCOL_VERSION,
			build: "test".into(),
			resume: None,
		},
	)
	.await;
	let _welcome = ws.next().await;

	let login = |n: &str, user: &str| LoginProfile {
		id: LoginProfileId(Id::from_u128(0)),
		label: Name::new(n).expect("name"),
		auth: AuthMethod::SqlServer { user: user.into() },
		remember_secret: true,
		has_secret: false,
		default_database: Some("SsmwFixtures".into()),
	};
	let server = ServerRegistration {
		id: RegistrationId(Id::from_u128(0)),
		name: Name::new("Dev 2025").expect("name"),
		address: ServerAddress::parse(&target).expect("addr"),
		group: None,
		environment: EnvironmentTag::default(),
		favorite: false,
		options: ConnectionOptions {
			trust_server_certificate: true,
			..ConnectionOptions::default()
		},
		logins: vec![login("sa", "sa"), login("reader", "ssmw_reader")],
		default_login: None,
		notes: String::new(),
	};
	let secrets = vec![(0, Secret(password)), (1, Secret("Ssmw-Reader-Passw0rd!".into()))];
	let ServerFrame::Reply {
		result: Ok(Reply::ServerSaved(saved)),
		..
	} = call(&mut ws, 1, CatalogCall::SaveServer { server, secrets }).await
	else {
		panic!("save failed")
	};

	let reply = call(
		&mut ws,
		2,
		CatalogCall::Connect {
			server: saved.id,
			login: None,
			secret: None,
		},
	)
	.await;
	let ServerFrame::Reply {
		result: Ok(Reply::Connected {
			connection,
			info,
			database,
			..
		}),
		..
	} = reply
	else {
		panic!("connect failed: {reply:?}")
	};
	assert_eq!(info.login, "sa");
	assert_eq!(database, "SsmwFixtures");

	// Connect as the second saved login, at the same time.
	let reader = CatalogCall::Connect {
		server: saved.id,
		login: Some(saved.logins[1].id),
		secret: None,
	};
	let ServerFrame::Reply {
		result: Ok(Reply::Connected {
			connection: second,
			info,
			..
		}),
		..
	} = call(&mut ws, 3, reader).await
	else {
		panic!("second connect failed")
	};
	assert_eq!(info.login, "ssmw_reader");
	assert_ne!(connection, second);

	assert_eq!(
		call(&mut ws, 4, CatalogCall::Disconnect { connection }).await,
		ServerFrame::Reply {
			id: 4,
			result: Ok(Reply::Done)
		}
	);
	let again = call(&mut ws, 5, CatalogCall::Disconnect { connection }).await;
	assert!(
		matches!(again, ServerFrame::Reply { result: Err(_), .. }),
		"already closed"
	);
}

/// A signed-in socket with one Object Explorer connection to the test server (as `sa`), or `None` without one.
/// A browser tab with one server connected, and what it takes to reconnect it on a new socket.
struct Tab {
	app: axum::Router,
	server: ssmw_domain::RegistrationId,
	ws: Socket,
	connection: u32,
	addr: std::net::SocketAddr,
	cookie: String,
	/// The token of its handshake.
	resume: String,
}

async fn connected_socket() -> Option<(Socket, u32)> {
	connected_tab().await.map(|tab| (tab.ws, tab.connection))
}

/// A new socket of the same signed-in user presenting `resume`: the welcome's (new token, resumed).
async fn reconnect(tab: &Tab, resume: Option<String>) -> (Socket, String, bool) {
	let origin = format!("http://{}", tab.addr);
	let (mut ws, _) = tokio_tungstenite::connect_async(request(tab.addr, &origin, Some(&tab.cookie)))
		.await
		.expect("connect");
	let hello = ClientFrame::Hello {
		protocol: PROTOCOL_VERSION,
		build: "test".into(),
		resume,
	};
	send(&mut ws, &hello).await;
	let Some(ServerFrame::Welcome { resume, resumed, .. }) = next_frame(&mut ws).await else {
		panic!("no welcome")
	};
	(ws, resume, resumed)
}

fn own_name() -> String {
	format!("SSMW test {}", std::process::id())
}

async fn connected_tab() -> Option<Tab> {
	use ssmw_domain::connection::{AuthMethod, ConnectionOptions, EnvironmentTag, LoginProfile, ServerRegistration};
	use ssmw_domain::{Id, LoginProfileId, Name, RegistrationId, Secret, ServerAddress};

	let (Ok(target), Ok(password)) = (
		std::env::var("SSMW_TEST_SQL_SERVER"),
		std::env::var("MSSQL_SA_PASSWORD"),
	) else {
		eprintln!("skipped: SSMW_TEST_SQL_SERVER / MSSQL_SA_PASSWORD not set");
		return None;
	};
	let app = support::app_with_sql_server().await;
	let (addr, cookie) = spawn(app.clone()).await;
	let origin = format!("http://{addr}");
	let (mut ws, _) = tokio_tungstenite::connect_async(request(addr, &origin, Some(&cookie)))
		.await
		.expect("connect");
	send(
		&mut ws,
		&ClientFrame::Hello {
			protocol: PROTOCOL_VERSION,
			build: "test".into(),
			resume: None,
		},
	)
	.await;
	let Some(ServerFrame::Welcome { resume, .. }) = next_frame(&mut ws).await else {
		panic!("no welcome")
	};
	let server = ServerRegistration {
		id: RegistrationId(Id::from_u128(0)),
		name: Name::new("Dev").expect("name"),
		address: ServerAddress::parse(&target).expect("addr"),
		group: None,
		environment: EnvironmentTag::default(),
		favorite: false,
		options: ConnectionOptions {
			trust_server_certificate: true,
			// Tells its sessions from those of the tests that run meanwhile.
			application_name: own_name(),
			..ConnectionOptions::default()
		},
		logins: vec![LoginProfile {
			id: LoginProfileId(Id::from_u128(0)),
			label: Name::new("sa").expect("name"),
			auth: AuthMethod::SqlServer { user: "sa".into() },
			remember_secret: true,
			has_secret: false,
			default_database: Some("SsmwFixtures".into()),
		}],
		default_login: None,
		notes: String::new(),
	};
	let ServerFrame::Reply {
		result: Ok(Reply::ServerSaved(saved)),
		..
	} = call(
		&mut ws,
		1,
		CatalogCall::SaveServer {
			server,
			secrets: vec![(0, Secret(password))],
		},
	)
	.await
	else {
		panic!("save failed")
	};
	let ServerFrame::Reply {
		result: Ok(Reply::Connected { connection, .. }),
		..
	} = call(
		&mut ws,
		2,
		CatalogCall::Connect {
			server: saved.id,
			login: None,
			secret: None,
		},
	)
	.await
	else {
		panic!("connect failed")
	};
	Some(Tab {
		app,
		server: saved.id,
		ws,
		connection,
		addr,
		cookie,
		resume,
	})
}

/// `SELECT @@TRANCOUNT` and friends: the first cell of a one-row result as text, plus the summary.
async fn scalar(ws: &mut Socket, id: u32, query: u32, sql: &str) -> (String, ssmw_domain::query::ExecSummary) {
	use ssmw_domain::query::{Cell, QueryEvent};
	let execute = QueryCall::Execute {
		query,
		batches: vec![batch(sql)],
		max_rows: 10,
	};
	send(
		ws,
		&ClientFrame::Call {
			id,
			call: execute.into(),
		},
	)
	.await;
	let mut value = String::new();
	loop {
		match next_frame(ws).await.expect("socket closed") {
			ServerFrame::Event {
				event: QueryEvent::Rows(rows),
				..
			} => {
				value = match rows.cell(0, 0) {
					Cell::Int(n) => n.to_string(),
					Cell::Text(_, t) => t.to_owned(),
					other => format!("{other:?}"),
				};
			}
			ServerFrame::Event { .. } => {}
			ServerFrame::Reply {
				result: Ok(Reply::Executed(summary)),
				..
			} => return (value, summary),
			other => panic!("unexpected {other:?}"),
		}
	}
}

#[tokio::test]
async fn a_script_answers_after_its_last_event_while_other_calls_answer_meanwhile() {
	use ssmw_domain::query::QueryEvent;
	let Some(mut tab) = connected_tab().await else { return };
	let query = open_query(&mut tab.ws, tab.connection).await;
	// Far more rows than the outbox holds: while the browser doesn't read, 64 row batches queue up.
	let execute = QueryCall::Execute {
		query,
		batches: vec![batch(
			"SELECT TOP (2000000) a.object_id, a.name, b.name AS other FROM sys.all_columns AS a CROSS JOIN sys.all_columns AS b",
		)],
		max_rows: 10_000_000,
	};
	send(
		&mut tab.ws,
		&ClientFrame::Call {
			id: 20,
			call: execute.into(),
		},
	)
	.await;
	assert!(matches!(next_frame(&mut tab.ws).await, Some(ServerFrame::Event { .. })));
	// Another call while the result streams gets its answer; how soon depends on what the operating system has
	// buffered already (the writer's own ordering is a unit test).
	send(
		&mut tab.ws,
		&ClientFrame::Call {
			id: 21,
			call: Call::Ping { nonce: 5 },
		},
	)
	.await;
	loop {
		match next_frame(&mut tab.ws).await.expect("socket open") {
			ServerFrame::Reply { id: 21, .. } => break,
			ServerFrame::Event { .. } => {}
			other => panic!("unexpected {other:?}"),
		}
	}

	// The script's own reply still comes after all of its events.
	send(&mut tab.ws, &ClientFrame::Cancel { id: 20 }).await;
	let mut ended = false;
	while let Some(frame) = next_frame(&mut tab.ws).await {
		match frame {
			ServerFrame::Event {
				id: 20,
				event:
					QueryEvent::Rows(_) | QueryEvent::ResultEnd { .. } | QueryEvent::Message(_) | QueryEvent::BatchFinished { .. },
			} => assert!(!ended, "an event after the reply"),
			ServerFrame::Reply { id: 20, .. } => {
				ended = true;
				break;
			}
			other => panic!("unexpected {other:?}"),
		}
	}
	assert!(ended);
}

#[tokio::test]
async fn a_lost_socket_keeps_its_connections_and_open_transaction_for_the_reconnect() {
	let Some(mut tab) = connected_tab().await else { return };
	let query = open_query(&mut tab.ws, tab.connection).await;
	let (_, summary) = scalar(
		&mut tab.ws,
		10,
		query,
		"CREATE TABLE #kept (n int); BEGIN TRANSACTION; INSERT #kept VALUES (42);",
	)
	.await;
	assert_eq!(summary.open_transactions, Some(1));

	// The network drops: no goodbye, the socket is just gone.
	drop(tab.ws.close(None).await);
	let (mut ws, token, resumed) = reconnect(&tab, Some(tab.resume.clone())).await;
	assert!(resumed, "the page gets its connections back");
	assert_ne!(token, tab.resume, "with a new token for the next time");

	// Same window id, same connection: the temp table and the open transaction are still there.
	let ServerFrame::Reply {
		result: Ok(Reply::QueryState(state)),
		..
	} = call(&mut ws, 11, QueryCall::State { query }).await
	else {
		panic!("no state")
	};
	assert!(!state.running);
	assert_eq!(state.open_transactions, Some(1));
	let (value, summary) = scalar(&mut ws, 12, query, "SELECT n FROM #kept; ROLLBACK;").await;
	assert_eq!(value, "42");
	assert_eq!(summary.open_transactions, Some(0));
	// Object Explorer's connection id works too.
	let children = call(
		&mut ws,
		13,
		ExplorerCall::Children {
			connection: tab.connection,
			node: ssmw_domain::objects::ObjectRef::server(),
		},
	)
	.await;
	assert!(matches!(
		children,
		ServerFrame::Reply {
			result: Ok(Reply::Children(_)),
			..
		}
	));

	// A token works once: the old one is spent, and a page without one starts fresh.
	let (_other, _, resumed) = reconnect(&tab, Some(tab.resume.clone())).await;
	assert!(!resumed);
}

#[tokio::test]
async fn a_page_that_says_goodbye_leaves_nothing_behind() {
	let Some(mut tab) = connected_tab().await else { return };
	let query = open_query(&mut tab.ws, tab.connection).await;
	send(&mut tab.ws, &ClientFrame::Bye).await;
	assert!(next_frame(&mut tab.ws).await.is_none(), "the server hangs up");

	let (mut ws, _, resumed) = reconnect(&tab, Some(tab.resume.clone())).await;
	assert!(!resumed, "closed or reloaded on purpose: nothing was kept");
	let state = call(&mut ws, 1, QueryCall::State { query }).await;
	assert!(
		matches!(state, ServerFrame::Reply { result: Err(_), .. }),
		"the old window is gone: {state:?}"
	);
}

#[tokio::test]
async fn a_reconnect_takes_over_from_a_socket_the_server_still_believes_in() {
	let Some(mut tab) = connected_tab().await else { return };
	let query = open_query(&mut tab.ws, tab.connection).await;
	let (_, summary) = scalar(&mut tab.ws, 10, query, "BEGIN TRANSACTION;").await;
	assert_eq!(summary.open_transactions, Some(1));

	// The browser gave up on its socket (a dead Wi-Fi) and reconnects, while to the server the old socket still
	// looks alive: it is told to let go.
	let (mut ws, _, resumed) = reconnect(&tab, Some(tab.resume.clone())).await;
	assert!(resumed);
	let (value, _) = scalar(&mut ws, 11, query, "SELECT @@TRANCOUNT; ROLLBACK;").await;
	assert_eq!(value, "1");
	// The old socket was closed by the server.
	assert!(next_frame(&mut tab.ws).await.is_none());
}

#[tokio::test]
async fn a_script_goes_on_while_its_page_is_away_and_can_be_stopped_afterwards() {
	let Some(mut tab) = connected_tab().await else { return };
	let query = open_query(&mut tab.ws, tab.connection).await;
	let execute = QueryCall::Execute {
		query,
		batches: vec![batch("WAITFOR DELAY '00:00:30'; SELECT 1 AS done;")],
		max_rows: 10,
	};
	send(
		&mut tab.ws,
		&ClientFrame::Call {
			id: 10,
			call: execute.into(),
		},
	)
	.await;
	tokio::time::sleep(std::time::Duration::from_millis(300)).await;
	drop(tab.ws.close(None).await);

	let (mut ws, _, resumed) = reconnect(&tab, Some(tab.resume.clone())).await;
	assert!(resumed);
	let state_of = |reply: ServerFrame| match reply {
		ServerFrame::Reply {
			result: Ok(Reply::QueryState(state)),
			..
		} => state,
		other => panic!("no state: {other:?}"),
	};
	let state = state_of(call(&mut ws, 11, QueryCall::State { query }).await);
	assert!(state.running, "nobody listened, it ran on");

	// The page has no call id for it any more: it stops the window's script instead.
	let stopped = call(&mut ws, 12, QueryCall::Stop { query }).await;
	assert!(matches!(
		stopped,
		ServerFrame::Reply {
			result: Ok(Reply::Done),
			..
		}
	));
	let mut running = true;
	for _ in 0..50 {
		tokio::time::sleep(std::time::Duration::from_millis(100)).await;
		running = state_of(call(&mut ws, 13, QueryCall::State { query }).await).running;
		if !running {
			break;
		}
	}
	assert!(!running, "stopped within 5 s, not after its 30");
	let (value, _) = scalar(&mut ws, 14, query, "SELECT 7;").await;
	assert_eq!(value, "7", "and the window works");
}

async fn open_query(ws: &mut Socket, connection: u32) -> u32 {
	let ServerFrame::Reply {
		result: Ok(Reply::QueryOpened { query, .. }),
		..
	} = call(
		ws,
		3,
		QueryCall::Open {
			connection,
			database: None,
			quiet: false,
		},
	)
	.await
	else {
		panic!("open query failed")
	};
	query
}

fn batch(text: &str) -> ssmw_domain::query::ExecBatch {
	ssmw_domain::query::ExecBatch {
		text: text.into(),
		start_line: 0,
		repeat: 1,
		stop_on_error: false,
		always: false,
	}
}

/// Runs a script over the socket; returns the rows received and the summary.
async fn run_over_socket(
	ws: &mut Socket,
	id: u32,
	query: u32,
	sql: &str,
	max_rows: u64,
	cancel_after: Option<u64>,
) -> (u64, ssmw_domain::query::ExecSummary) {
	use ssmw_domain::query::QueryEvent;
	send(
		ws,
		&ClientFrame::Call {
			id,
			call: QueryCall::Execute {
				query,
				batches: vec![batch(sql)],
				max_rows,
			}
			.into(),
		},
	)
	.await;
	let mut rows = 0_u64;
	let mut cancelled = false;
	loop {
		match next_frame(ws).await.expect("socket closed") {
			ServerFrame::Event {
				event: QueryEvent::Rows(batch),
				..
			} => {
				rows += batch.len() as u64;
				if !cancelled && cancel_after.is_some_and(|n| rows >= n) {
					cancelled = true;
					send(ws, &ClientFrame::Cancel { id }).await;
				}
			}
			ServerFrame::Event { .. } => {}
			ServerFrame::Reply {
				result: Ok(Reply::Executed(summary)),
				..
			} => return (rows, summary),
			other => panic!("unexpected {other:?}"),
		}
	}
}

const MANY_ROWS: &str = "SELECT TOP (@n) a.object_id, a.name, b.column_id, b.name AS col, SYSDATETIMEOFFSET() AS ts \
	FROM sys.all_objects a CROSS JOIN sys.all_columns b";

#[tokio::test]
async fn query_window_streams_and_cancels_over_the_socket() {
	let Some((mut ws, connection)) = connected_socket().await else {
		return;
	};
	let query = open_query(&mut ws, connection).await;
	let sql = MANY_ROWS.replace("@n", "200000");
	let (rows, summary) = run_over_socket(&mut ws, 10, query, &sql, 1_000_000, None).await;
	assert_eq!(rows, 200_000);
	assert!(!summary.cancelled && summary.errors == 0, "{summary:?}");

	// Cancel from the browser side partway through a big result; the window keeps working.
	let sql = MANY_ROWS.replace("@n", "5000000");
	let (rows, summary) = run_over_socket(&mut ws, 11, query, &sql, 10_000_000, Some(20_000)).await;
	assert!(summary.cancelled, "{summary:?}");
	assert!(rows < 5_000_000, "{rows}");
	let (rows, summary) = run_over_socket(&mut ws, 12, query, "SELECT 1;", 10, None).await;
	assert_eq!((rows, summary.cancelled), (1, false));
}

/// `cargo test -p ssmw-adapter-http --test ws -- --ignored --nocapture` with a test server: 1 M rows end to end.
#[tokio::test]
#[ignore = "benchmark"]
async fn one_million_rows_through_the_socket() {
	let Some((mut ws, connection)) = connected_socket().await else {
		return;
	};
	let query = open_query(&mut ws, connection).await;
	let started = std::time::Instant::now();
	let (rows, summary) = run_over_socket(&mut ws, 10, query, &MANY_ROWS.replace("@n", "1000000"), 1_000_000, None).await;
	let elapsed = started.elapsed();
	assert_eq!(rows, 1_000_000);
	#[allow(clippy::cast_precision_loss, reason = "report only")]
	let per_second = rows as f64 / elapsed.as_secs_f64();
	eprintln!(
		"1M rows × 5 columns over the socket: {elapsed:?} ({per_second:.0} rows/s; server says {} ms)",
		summary.elapsed_ms
	);
}

/// A token of the tab's user.
async fn api_token(tab: &mut Tab, reads_only: bool) -> String {
	let make = ssmw_protocol::AccountCall::CreateToken {
		name: "nightly".into(),
		days: 1,
		reads_only,
	};
	match call(&mut tab.ws, 90, make).await {
		ServerFrame::Reply {
			result: Ok(Reply::TokenMade { text, .. }),
			..
		} => text.expose().to_owned(),
		other => panic!("no token: {other:?}"),
	}
}

/// What a program gets for a script: the status, and the text (`None`: the transfer broke off).
async fn program(tab: &Tab, token: &str, accept: &str, body: &str) -> (u16, Option<String>) {
	let req = Request::post(format!("/api/v1/servers/{}/query", tab.server))
		.header(header::AUTHORIZATION, format!("Bearer {token}"))
		.header(header::ACCEPT, accept)
		.body(Body::from(body.to_owned()))
		.expect("req");
	let res = tab.app.clone().oneshot(req).await.expect("res");
	let status = res.status().as_u16();
	let body = axum::body::to_bytes(res.into_body(), usize::MAX).await.ok();
	(status, body.map(|b| String::from_utf8(b.to_vec()).expect("text")))
}

#[tokio::test]
async fn programs_run_scripts_with_a_token() {
	let Some(mut tab) = connected_tab().await else { return };
	let token = api_token(&mut tab, false).await;
	let req = Request::get("/api/v1/servers").header(header::AUTHORIZATION, format!("bearer {token}"));
	let res = tab
		.app
		.clone()
		.oneshot(req.body(Body::empty()).expect("req"))
		.await
		.expect("res");
	let list = axum::body::to_bytes(res.into_body(), 65_536).await.expect("body");
	let list = String::from_utf8(list.to_vec()).expect("text");
	assert!(
		list.contains(&tab.server.to_string()) && list.contains("\"ready\":true"),
		"{list}"
	);

	let csv = async |sql: &str| program(&tab, &token, "text/csv", &format!(r#"{{ "sql": "{sql}" }}"#)).await;
	let sessions = format!(
		"SELECT count(*) AS n FROM sys.dm_exec_sessions WHERE program_name = '{}' AND session_id <> @@SPID;",
		own_name()
	);
	let at_first = csv(&sessions).await;
	assert_eq!(at_first.0, 200);

	let script = r#"{ "sql": "SELECT 1 AS a, CAST(2.50 AS decimal(5,2)) AS b, N'x\"y' AS c;\nGO\nPRINT 'hi';\nSELECT 1/0;", "database": "master" }"#;
	let (status, text) = program(&tab, &token, "*/*", script).await;
	let text = text.expect("whole");
	assert_eq!(status, 200, "{text}");
	let lines: Vec<&str> = text.lines().collect();
	assert!(
		lines[0].starts_with(r#"{"columns":[{"name":"a","type":"int"}"#),
		"{text}"
	);
	assert_eq!(lines[1], r#"{"row":[1,"2.50","x\"y"]}"#);
	assert_eq!(lines[2], r#"{"rows":1,"truncated":false}"#);
	assert!(text.contains(r#""text":"hi""#), "{text}");
	// The line in the script, not in its batch.
	assert!(text.contains(r#""line":4,"number":8134"#), "{text}");
	let end = lines.last().expect("end");
	assert!(
		end.contains(r#""errors":1"#) && end.contains(r#""database":"master""#),
		"{end}"
	);

	// As CSV: the first result, or a failure that nobody takes for a file.
	assert_eq!(
		csv("SELECT 1 AS a, N'x,y' AS b UNION ALL SELECT 2, NULL; SELECT 9 AS z;").await,
		(200, Some("a,b\r\n1,\"x,y\"\r\n2,\r\n".to_owned()))
	);
	assert_eq!(csv("DECLARE @a int = 1;").await, (204, Some(String::new())));
	let (status, text) = csv("SELECT * FROM dbo.not_there;").await;
	assert!(status == 400 && text.expect("whole").contains("not_there"));
	assert_eq!(csv("SELECT 1 AS a; SELECT 1/0;").await, (200, None), "broken off");
	let (status, text) = csv("SELECT 1/0 AS a;").await;
	assert!(
		status == 400 && text.expect("whole").contains("Msg 8134"),
		"columns, but no row"
	);
	let nobody = "SELECT 1 AS a, 2 AS b WHERE 1 = 0;";
	assert_eq!(csv(nobody).await, (200, Some("a,b\r\n".into())), "no rows, no error");
	let limited = r#"{ "sql": "SELECT TOP (10) 1 AS value FROM sys.all_objects;", "max_rows": 2 }"#;
	let (_, text) = program(&tab, &token, "text/csv", limited).await;
	assert_eq!(text.as_deref(), Some("value\r\n1\r\n1\r\n"));

	for (body, status) in [
		(r#"{ "sql": "SELECT 1", "login": "nobody" }"#, 404),
		(r#"{ "sql": "SELECT 1", "login": "SA" }"#, 200),
		(r#"{ "sql": "SELECT 1", "database": "not_there" }"#, 502),
		(r#"{ "sql": "" }"#, 400),
		("SELECT 1", 400),
	] {
		assert_eq!(program(&tab, &token, "*/*", body).await.0, status, "{body}");
	}
	// Nothing is left open: as many sessions as when only the script that counts them ran.
	for _ in 0..40 {
		if csv(&sessions).await == at_first {
			return;
		}
		tokio::time::sleep(std::time::Duration::from_millis(250)).await;
	}
	panic!("a connection stays open");
}

#[tokio::test]
async fn a_token_that_only_reads_changes_nothing() {
	let Some(mut tab) = connected_tab().await else { return };
	let token = api_token(&mut tab, true).await;
	let (status, text) = program(&tab, &token, "*/*", r#"{ "sql": "SELECT 1 AS a" }"#).await;
	assert_eq!(status, 200, "{text:?}");
	let (status, text) = program(&tab, &token, "*/*", r#"{ "sql": "CREATE TABLE dbo.no_way (a int);" }"#).await;
	assert_eq!(status, 400, "{text:?}");
}

#[tokio::test]
async fn a_script_stops_when_its_token_is_deleted() {
	let Some(mut tab) = connected_tab().await else { return };
	let token = api_token(&mut tab, false).await;
	let req = Request::post(format!("/api/v1/servers/{}/query", tab.server))
		.header(header::AUTHORIZATION, format!("Bearer {token}"))
		.body(Body::from(r#"{ "sql": "WAITFOR DELAY '00:01:00';" }"#))
		.expect("req");
	let app = tab.app.clone();
	let slow = tokio::spawn(async move {
		let res = app.oneshot(req).await.expect("res");
		axum::body::to_bytes(res.into_body(), 65_536).await.expect("body")
	});
	tokio::time::sleep(std::time::Duration::from_secs(1)).await;
	assert!(!slow.is_finished(), "it takes a minute");
	let id = match call(&mut tab.ws, 91, ssmw_protocol::AccountCall::Tokens).await {
		ServerFrame::Reply {
			result: Ok(Reply::ApiTokens(list)),
			..
		} => list[0].id,
		other => panic!("no list: {other:?}"),
	};
	call(&mut tab.ws, 92, ssmw_protocol::AccountCall::DeleteToken { id }).await;
	let text = tokio::time::timeout(std::time::Duration::from_secs(20), slow)
		.await
		.expect("stopped")
		.expect("joined");
	let text = String::from_utf8(text.to_vec()).expect("text");
	assert!(
		text.contains(r#""cancelled":true"#) || text.contains(r#""error":"#),
		"{text}"
	);
}

#[tokio::test]
async fn a_script_stops_when_its_program_goes_away() {
	let Some(mut tab) = connected_tab().await else { return };
	let token = api_token(&mut tab, false).await;
	let mark = format!("gone_{}", std::process::id());
	let slow = format!(r#"{{ "sql": "/* {mark} */ WAITFOR DELAY '00:01:00';" }}"#);
	let asked = tokio::time::timeout(
		std::time::Duration::from_secs(2),
		program(&tab, &token, "text/csv", &slow),
	)
	.await;
	assert!(asked.is_err(), "it takes a minute");
	let running = format!(
		r#"{{ "sql": "SELECT count(*) AS n FROM sys.dm_exec_requests r CROSS APPLY sys.dm_exec_sql_text(r.sql_handle) t WHERE t.text LIKE '%{mark}%WAITFOR%' AND r.session_id <> @@SPID;" }}"#
	);
	for _ in 0..40 {
		let (_, text) = program(&tab, &token, "text/csv", &running).await;
		if text.as_deref() == Some("n\r\n0\r\n") {
			return;
		}
		tokio::time::sleep(std::time::Duration::from_millis(250)).await;
	}
	panic!("the script still runs");
}
