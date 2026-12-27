//! Conformance tests against a real SQL Server. They skip themselves unless `SSMW_TEST_SQL_SERVER`
//! (e.g. `localhost,1433`) and `MSSQL_SA_PASSWORD` are set, and expect the fixtures from `tests/fixtures/sql`.

use ssmw_adapter_mssql::MssqlFactory;
use ssmw_application::Error;
use ssmw_application::ports::{ConnectRequest, SqlCredential, SqlParam, SqlSession, SqlSessionFactory, Value};
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::{ConnectStage, ConnectionOptions};
use ssmw_domain::server::Engine;

fn target() -> Option<(String, String)> {
	Some((
		std::env::var("SSMW_TEST_SQL_SERVER").ok()?,
		std::env::var("MSSQL_SA_PASSWORD").ok()?,
	))
}

async fn connect(user: &str, password: &str, database: Option<&str>) -> Result<Box<dyn SqlSession>, Error> {
	let (server, _) = target().expect("target");
	let options = ConnectionOptions {
		trust_server_certificate: true,
		..ConnectionOptions::default()
	};
	MssqlFactory::default()
		.open(ConnectRequest {
			address: ServerAddress::parse(&server).expect("address"),
			options,
			credential: SqlCredential::SqlServer {
				user: user.into(),
				password: password.into(),
			},
			database: database.map(str::to_owned),
		})
		.await
}

macro_rules! require_server {
	() => {
		match target() {
			Some(t) => t,
			None => {
				eprintln!("skipped: SSMW_TEST_SQL_SERVER / MSSQL_SA_PASSWORD not set");
				return;
			}
		}
	};
}

#[tokio::test]
async fn connects_and_reads_server_info() {
	let (_, password) = require_server!();
	let mut s = connect("sa", &password, Some("SsmwFixtures")).await.expect("connect");
	let info = s.server_info().await.expect("info");
	assert!(info.major_version >= 13, "{info:?}");
	assert_eq!(info.engine, Engine::SqlServer);
	assert_eq!(info.login, "sa");
	assert!(info.product_name().starts_with("SQL Server 20"));
	assert_eq!(s.database(), "SsmwFixtures");
	s.close().await;
}

#[tokio::test]
async fn a_call_abandoned_half_way_breaks_its_session_and_stops_on_the_server() {
	let (_, password) = require_server!();
	let mut s = connect("sa", &password, Some("SsmwFixtures")).await.expect("connect");
	// A session is its id *and* its login time: ids are reused as soon as a connection closes (other tests connect
	// all the time).
	let me = s
		.query(
			"SELECT session_id, CONVERT(varchar(30), login_time, 126) AS login_time FROM sys.dm_exec_sessions \
			 WHERE session_id = @@SPID",
			&[],
			1,
		)
		.await
		.expect("session");
	let spid = me[0].rows[0][0].as_i64().expect("a number");
	let login_time = me[0].rows[0][1].as_str().expect("a time").to_owned();
	assert!(!s.is_broken());
	// SSMW's deadline for its own calls (or the user's cancel) drops the call while SQL Server still works on it.
	let abandoned = tokio::time::timeout(
		std::time::Duration::from_millis(300),
		s.query("WAITFOR DELAY '00:00:30'; SELECT 1 AS done", &[], 1),
	)
	.await;
	assert!(abandoned.is_err(), "still running");
	// Its reply was never read: the session can't be used again, and the pool closes it instead of reusing it.
	assert!(s.is_broken());
	drop(s);
	// Closing the connection is what stops the work: the session is gone from the server.
	let mut other = connect("sa", &password, None).await.expect("connect");
	let mut gone = false;
	for _ in 0..50 {
		let sets = other
			.query(
				"SELECT COUNT(*) AS n FROM sys.dm_exec_sessions \
				 WHERE session_id = @spid AND login_time = CONVERT(datetime, @login_time, 126)",
				&[
					("spid", SqlParam::Int(spid)),
					("login_time", SqlParam::Text(login_time.clone())),
				],
				1,
			)
			.await
			.expect("sessions");
		if sets[0].rows[0][0].as_i64() == Some(0) {
			gone = true;
			break;
		}
		tokio::time::sleep(std::time::Duration::from_millis(100)).await;
	}
	assert!(gone, "the abandoned request ended within 5 s, not after its 30");
	other.close().await;
}

#[tokio::test]
async fn parameterised_queries_and_multiple_result_sets() {
	let (_, password) = require_server!();
	let mut s = connect("sa", &password, Some("SsmwFixtures")).await.expect("connect");
	let sets = s
		.query(
			"SELECT name FROM sys.tables WHERE schema_id = SCHEMA_ID(@schema) ORDER BY name; SELECT @n + 1 AS next, @t AS t",
			&[
				("schema", SqlParam::Text("sales".into())),
				("n", SqlParam::Int(41)),
				("t", SqlParam::Text("名前 ü".into())),
			],
			100,
		)
		.await
		.expect("query");
	assert_eq!(sets.len(), 2);
	let tables: Vec<_> = sets[0].rows.iter().filter_map(|r| r[0].as_str()).collect();
	assert_eq!(tables, ["Customer", "Order", "OrderLine", "Product"]);
	assert_eq!(sets[1].rows[0], vec![Value::Int(42), Value::Text("名前 ü".into())]);
}

#[tokio::test]
async fn sql_errors_keep_number_and_the_connection_stays_usable() {
	let (_, password) = require_server!();
	let mut s = connect("sa", &password, None).await.expect("connect");
	let err = s.query("SELECT 1/0", &[], 10).await.expect_err("error");
	assert!(
		matches!(
			err,
			Error::Sql {
				number: 8134,
				class: 16,
				..
			}
		),
		"{err}"
	);
	let ok = s.query("SELECT 7 AS seven", &[], 10).await.expect("still usable");
	assert_eq!(ok[0].rows[0][0], Value::Int(7));
}

#[tokio::test]
async fn row_cap_is_applied_per_result_set() {
	let (_, password) = require_server!();
	let mut s = connect("sa", &password, None).await.expect("connect");
	let sets = s
		.query("SELECT TOP (50) object_id FROM sys.all_objects", &[], 10)
		.await
		.expect("query");
	assert_eq!(sets[0].rows.len(), 10);
}

#[tokio::test]
async fn wrong_password_is_a_connection_error() {
	let _ = require_server!();
	let err = connect("sa", "definitely wrong", None).await.err().expect("must fail");
	assert!(
		matches!(&err, Error::Connect { stage: ConnectStage::SignIn, message } if message.contains("18456")),
		"{err}"
	);
}

#[tokio::test]
async fn low_privilege_login_works() {
	let _ = require_server!();
	let mut s = connect("ssmw_reader", "Ssmw-Reader-Passw0rd!", Some("SsmwFixtures"))
		.await
		.expect("connect");
	assert_eq!(s.server_info().await.expect("info").login, "ssmw_reader");
}

#[tokio::test]
async fn reachability_of_a_server_port() {
	let Ok(server) = std::env::var("SSMW_TEST_SQL_SERVER") else {
		eprintln!("skipped: SSMW_TEST_SQL_SERVER not set");
		return;
	};
	let factory = ssmw_adapter_mssql::MssqlFactory::default();
	let up = factory
		.reach(&ssmw_domain::ServerAddress::parse(&server).expect("address"))
		.await
		.expect("reachable");
	assert!(up.is_some_and(|d| d.as_secs() < 3), "{up:?}");
	let host = server.split([',', ':']).next().unwrap_or("localhost");
	let closed = ssmw_domain::ServerAddress::parse(&format!("{host},1")).expect("address");
	assert!(factory.reach(&closed).await.is_err(), "port 1 is closed");
	let instance = ssmw_domain::ServerAddress::parse(&format!("{host}\\SQLEXPRESS")).expect("address");
	assert_eq!(
		factory.reach(&instance).await.expect("instance"),
		None,
		"named instance without a port: unknown"
	);
}

#[tokio::test]
async fn a_recycled_session_remembers_nothing() {
	let (_, password) = require_server!();
	let mut s = connect("sa", &password, Some("SsmwFixtures")).await.expect("connect");
	let changed =
		"SET LOCK_TIMEOUT 1; SET DATEFORMAT dmy; SET CONTEXT_INFO 0x01; USE tempdb; CREATE TABLE #left (id int);";
	s.query(changed, &[], 1).await.expect("change it");
	assert_eq!(s.database(), "tempdb");
	assert!(s.recycle());
	let state = "SELECT DB_NAME(), @@LOCK_TIMEOUT, OBJECT_ID(N'tempdb..#left'), CONTEXT_INFO()";
	let sets = s.query(state, &[], 1).await.expect("state");
	let row = &sets[0].rows[0];
	assert_eq!(row[0].as_str(), Some("SsmwFixtures"));
	assert_eq!(row[1].as_i64(), Some(-1));
	assert!(matches!(row[2], Value::Null), "{row:?}");
	assert!(matches!(row[3], Value::Null), "{row:?}");
	assert_eq!(s.database(), "SsmwFixtures");

	// Its locks would stay until somebody uses it.
	s.query("BEGIN TRANSACTION", &[], 1).await.expect("begin");
	assert!(!s.recycle());
	s.close().await;
}
