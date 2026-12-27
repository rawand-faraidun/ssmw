//! Query-window execution against a real SQL Server (skipped unless `SSMW_TEST_SQL_SERVER` and `MSSQL_SA_PASSWORD`
//! are set): messages and errors in order, row counts, chunked results, canonical value text, cancellation.

mod support;

use std::time::{Duration, Instant};

use async_trait::async_trait;
use ssmw_adapter_mssql::MssqlFactory;
use ssmw_application::Error;
use ssmw_application::ports::{
	ConnectRequest, QuerySink, ServerSession, SqlCredential, SqlSession, SqlSessionFactory, Value,
};
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::ConnectionOptions;
use ssmw_domain::query::QueryEvent;
use tokio_util::sync::CancellationToken;

fn target() -> Option<(String, String)> {
	Some((
		std::env::var("SSMW_TEST_SQL_SERVER").ok()?,
		std::env::var("MSSQL_SA_PASSWORD").ok()?,
	))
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

async fn window(server: &str, password: &str) -> Box<dyn SqlSession> {
	let mut session = MssqlFactory::default()
		.open(ConnectRequest {
			address: ServerAddress::parse(server).expect("address"),
			options: ConnectionOptions {
				trust_server_certificate: true,
				..ConnectionOptions::default()
			},
			credential: SqlCredential::SqlServer {
				user: "sa".into(),
				password: password.into(),
			},
			database: Some("SsmwFixtures".into()),
		})
		.await
		.expect("connect");
	assert!(session.prepare_query_window().await.expect("prepare").spid > 0);
	session
}

#[derive(Default)]
struct VecSink(Vec<QueryEvent>);

#[async_trait]
impl QuerySink for VecSink {
	async fn send(&mut self, event: QueryEvent) -> bool {
		self.0.push(event);
		true
	}
}

/// A compact trace: `M:<number>:<text>` messages, `R:<columns>` result sets, `#<rows>` row counts, `A:<n>` rows
/// affected.
fn trace(events: &[QueryEvent]) -> Vec<String> {
	events
		.iter()
		.filter_map(|e| match e {
			QueryEvent::Message(m) => Some(format!("M:{}:{}", m.number, m.text)),
			QueryEvent::ResultSet { columns } => Some(format!(
				"R:{}",
				columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(",")
			)),
			QueryEvent::ResultEnd { rows, .. } => Some(format!("#{rows}")),
			QueryEvent::RowsAffected(n) => Some(format!("A:{n}")),
			_ => None,
		})
		.collect()
}

fn rows(events: &[QueryEvent]) -> Vec<Vec<Value>> {
	events
		.iter()
		.filter_map(|e| match e {
			QueryEvent::Rows(batch) => Some(
				(0..batch.len())
					.map(|r| (0..batch.columns.len()).map(|c| batch.cell(r, c).to_value()).collect())
					.collect::<Vec<Vec<Value>>>(),
			),
			_ => None,
		})
		.flatten()
		.collect()
}

#[tokio::test]
async fn errors_do_not_stop_the_batch_and_everything_arrives_in_order() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink::default();
	let sql = "PRINT 'start';
		CREATE TABLE #t (a int);
		INSERT #t VALUES (1), (2);
		SELECT a FROM #t ORDER BY a;
		SELECT 1/0 AS boom;
		PRINT 'after';
		RAISERROR('custom failure', 16, 1);
		UPDATE #t SET a = a + 1;
		SELECT 2 AS two;";
	let outcome = s
		.execute(sql, 1000, &CancellationToken::new(), &mut sink)
		.await
		.expect("execute");
	assert_eq!(outcome.errors, 2, "{:?}", sink.0);
	assert_eq!(
		trace(&sink.0),
		vec![
			"M:0:start",
			"A:2",
			"R:a",
			"#2",
			"R:boom",
			"#0",
			"M:8134:Divide by zero error encountered.",
			"M:0:after",
			"M:50000:custom failure",
			"A:2",
			"R:two",
			"#1",
		]
	);
	let error = sink
		.0
		.iter()
		.find_map(|e| match e {
			QueryEvent::Message(m) if m.number == 8134 => Some(m.clone()),
			_ => None,
		})
		.expect("8134");
	assert_eq!((error.class, error.line), (16, Some(5)));
	assert_eq!(
		rows(&sink.0),
		vec![vec![Value::Int(1)], vec![Value::Int(2)], vec![Value::Int(2)]]
	);
	s.close().await;
}

#[tokio::test]
async fn use_changes_the_database_quietly_and_transactions_are_counted() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink::default();
	s.execute("USE master; BEGIN TRAN;", 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("execute");
	assert_eq!(s.database(), "master");
	assert_eq!(
		trace(&sink.0),
		Vec::<String>::new(),
		"context-change messages are hidden"
	);
	assert_eq!(s.open_transactions().await.expect("trancount"), Some(1));
	s.execute("ROLLBACK;", 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("rollback");
	assert_eq!(s.open_transactions().await.expect("trancount"), Some(0));
	s.close().await;
}

#[tokio::test]
async fn values_use_sql_server_canonical_text() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink::default();
	let sql = "SELECT
		CAST('2024-02-29T13:45:30.997' AS datetime),
		CAST('2024-02-29T13:45:00' AS smalldatetime),
		CAST('0001-01-01' AS date),
		CAST('13:45:30.1234567' AS time(7)),
		CAST('13:45:30' AS time(0)),
		CAST('9999-12-31 23:59:59.9999999' AS datetime2),
		CAST('2024-02-29 13:45:30.12 +05:30' AS datetimeoffset(2)),
		CAST('2024-01-01 01:00:00 -08:00' AS datetimeoffset(0)),
		CAST(12.3456 AS money),
		CAST(-1.5 AS smallmoney),
		CAST('6f9619ff-8b86-d011-b42d-00c04fc964ff' AS uniqueidentifier),
		CAST(123.4500 AS decimal(9, 4)),
		CAST(0x0A1B AS varbinary(10)),
		CAST(NULL AS int);";
	s.execute(sql, 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("execute");
	let text = |v: &Value| match v {
		Value::Null => "NULL".to_owned(),
		Value::Binary(b) => format!("{b:02X?}"),
		other => other.as_str().map_or_else(|| format!("{other:?}"), str::to_owned),
	};
	let row: Vec<String> = rows(&sink.0)[0].iter().map(text).collect();
	assert_eq!(
		row,
		vec![
			"2024-02-29 13:45:30.997",
			"2024-02-29 13:45:00",
			"0001-01-01",
			"13:45:30.1234567",
			"13:45:30",
			"9999-12-31 23:59:59.9999999",
			"2024-02-29 13:45:30.12 +05:30",
			"2024-01-01 01:00:00 -08:00",
			"12.3456",
			"-1.5000",
			"6F9619FF-8B86-D011-B42D-00C04FC964FF",
			"123.4500",
			"[0A, 1B]",
			"NULL",
		]
	);
	s.close().await;
}

#[tokio::test]
async fn result_columns_say_their_sql_type() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink(Vec::new());
	let sql = "SELECT CAST(1 AS int) AS a, CAST(1 AS bigint) AS b, CAST(N'x' AS nvarchar(50)) AS c, \
		CAST('x' AS varchar(max)) AS d, CAST(1.5 AS decimal(18,2)) AS e, CAST(1 AS numeric(9,0)) AS f, \
		SYSDATETIME() AS g, CAST(GETDATE() AS datetime) AS h, CAST(GETDATE() AS date) AS i, \
		CAST('00:00' AS time(3)) AS j, NEWID() AS k, CAST(1 AS bit) AS l, CAST(0x01 AS varbinary(8)) AS m, \
		CAST('<a/>' AS xml) AS n, CAST(1 AS money) AS o, CAST(1 AS float) AS p, CAST(1 AS real) AS q, \
		CAST(1 AS tinyint) AS r, CAST('/1/' AS hierarchyid) AS s, CAST(N'x' AS nchar(3)) AS t, \
		CAST(SYSDATETIMEOFFSET() AS datetimeoffset(2)) AS u, CAST(1 AS sql_variant) AS v";
	s.execute(sql, 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("execute");
	let types: Vec<String> = sink
		.0
		.iter()
		.find_map(|e| match e {
			QueryEvent::ResultSet { columns } => Some(columns.iter().map(|c| c.type_name.clone()).collect()),
			_ => None,
		})
		.expect("a result set");
	assert_eq!(
		types,
		[
			"int",
			"bigint",
			"nvarchar(50)",
			"varchar(max)",
			"decimal(18,2)",
			"numeric(9,0)",
			"datetime2(7)",
			"datetime",
			"date",
			"time(3)",
			"uniqueidentifier",
			"bit",
			"varbinary(8)",
			"xml",
			"money",
			"float",
			"real",
			"tinyint",
			"hierarchyid",
			"nchar(3)",
			"datetimeoffset(2)",
			"sql_variant",
		]
	);
	s.close().await;
}

#[tokio::test]
async fn large_results_arrive_in_chunks_and_respect_the_row_limit() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink::default();
	s.execute(
		"SELECT TOP (5000) a.object_id FROM sys.all_objects a CROSS JOIN sys.all_objects b",
		3000,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("execute");
	let chunks = sink.0.iter().filter(|e| matches!(e, QueryEvent::Rows(_))).count();
	assert!(chunks >= 3, "{chunks} chunks");
	assert_eq!(rows(&sink.0).len(), 3000);
	assert!(sink.0.contains(&QueryEvent::ResultEnd {
		rows: 5000,
		truncated: true,
		counted: true,
	}));
	s.close().await;
}

#[tokio::test]
async fn cancelling_stops_a_long_query_and_the_window_stays_usable() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let cancel = CancellationToken::new();
	let trigger = cancel.clone();
	tokio::spawn(async move {
		tokio::time::sleep(Duration::from_millis(300)).await;
		trigger.cancel();
	});
	let started = Instant::now();
	let mut sink = VecSink::default();
	let err = s
		.execute("WAITFOR DELAY '00:00:20'; SELECT 1;", 10, &cancel, &mut sink)
		.await
		.expect_err("cancelled");
	assert!(matches!(err, Error::Cancelled), "{err}");
	assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
	assert!(!s.is_broken());
	let mut sink = VecSink::default();
	s.execute("SELECT 42 AS answer;", 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("usable after cancel");
	assert_eq!(rows(&sink.0), vec![vec![Value::Int(42)]]);
	s.close().await;
}

#[tokio::test]
async fn kill_ends_another_windows_request() {
	let (server, password) = require_server!();
	let mut victim = window(&server, &password).await;
	let target = victim.prepare_query_window().await.expect("session");
	let mut killer = window(&server, &password).await;
	// Same id, different login time: a reused session id is left alone.
	let stranger = ServerSession {
		spid: target.spid,
		login_time: "1900-01-01 00:00:00.000".into(),
	};
	assert!(!killer.kill(&stranger).await.expect("kill stranger"));
	let task = tokio::spawn(async move {
		let mut sink = VecSink::default();
		let result = victim
			.execute("WAITFOR DELAY '00:00:20';", 10, &CancellationToken::new(), &mut sink)
			.await;
		(result.is_err() || victim.is_broken(), sink)
	});
	tokio::time::sleep(Duration::from_millis(500)).await;
	assert!(killer.kill(&target).await.expect("kill"));
	let (ended, _) = tokio::time::timeout(Duration::from_secs(10), task)
		.await
		.expect("ended in time")
		.expect("join");
	assert!(ended);
	killer.close().await;
}

#[tokio::test]
async fn windows_get_the_ssms_set_options() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink::default();
	s.execute(
		"SELECT @@OPTIONS, @@TEXTSIZE, @@LOCK_TIMEOUT, transaction_isolation_level, @@LANGUAGE
		 FROM sys.dm_exec_sessions WHERE session_id = @@SPID;",
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("execute");
	assert_eq!(
		rows(&sink.0)[0],
		vec![
			Value::Int(5496),
			Value::Int(2_097_152),
			Value::Int(-1),
			Value::Int(2),
			Value::Text("us_english".into()),
		]
	);
	assert_eq!(s.open_transactions().await.expect("trancount"), Some(0));
	s.execute("SET NOEXEC ON;", 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("noexec");
	assert_eq!(s.open_transactions().await.expect("trancount"), None);
	s.close().await;
}

#[tokio::test]
async fn huge_cells_are_capped_for_the_grid() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink::default();
	s.execute(
		"SELECT REPLICATE(CONVERT(nvarchar(max), N'x'), 100000) AS big, CONVERT(varbinary(max), REPLICATE(CONVERT(varchar(max), 'y'), 100000)) AS bin;",
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("execute");
	let row = &rows(&sink.0)[0];
	assert!(
		matches!(&row[0], Value::Text(t) if t.chars().count() == 65_535),
		"{:?}",
		row[0].as_str().map(str::len)
	);
	assert!(matches!(&row[1], Value::Binary(b) if b.len() == 65_535));
	s.close().await;
}

#[tokio::test]
async fn generated_set_options_apply_on_the_server() {
	use ssmw_domain::query::{Isolation, QueryOptions};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let apply = |options: QueryOptions| ssmw_scripting::query_options::set_batches(&options);
	let mut sink = VecSink::default();
	for batch in apply(QueryOptions::default()) {
		let outcome = s
			.execute(&batch, 10, &CancellationToken::new(), &mut sink)
			.await
			.expect("defaults");
		assert_eq!(outcome.errors, 0, "{batch}: {:?}", sink.0);
	}
	let options = QueryOptions {
		nocount: true,
		xact_abort: true,
		isolation: Isolation::Serializable,
		lock_timeout_ms: 5000,
		..QueryOptions::default()
	};
	for batch in apply(options) {
		let outcome = s
			.execute(&batch, 10, &CancellationToken::new(), &mut sink)
			.await
			.expect("custom");
		assert_eq!(outcome.errors, 0, "{batch}: {:?}", sink.0);
	}
	let mut sink = VecSink::default();
	s.execute(
		"SELECT @@OPTIONS & 512, @@OPTIONS & 16384, @@LOCK_TIMEOUT, transaction_isolation_level FROM sys.dm_exec_sessions \
		 WHERE session_id = @@SPID;",
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("check");
	assert_eq!(
		rows(&sink.0)[0],
		vec![Value::Int(512), Value::Int(16384), Value::Int(5000), Value::Int(4)]
	);
	// A script that left SHOWPLAN or FMTONLY on doesn't stop the options from applying.
	for leftover in ["SET SHOWPLAN_TEXT ON;", "SET FMTONLY ON;"] {
		s.execute(leftover, 10, &CancellationToken::new(), &mut sink)
			.await
			.expect("leftover");
		let lock = QueryOptions {
			lock_timeout_ms: 4321,
			..QueryOptions::default()
		};
		for batch in apply(lock) {
			s.execute(&batch, 10, &CancellationToken::new(), &mut sink)
				.await
				.expect("apply");
		}
		let mut check = VecSink::default();
		s.execute("SELECT @@LOCK_TIMEOUT;", 10, &CancellationToken::new(), &mut check)
			.await
			.expect("check");
		assert_eq!(rows(&check.0), vec![vec![Value::Int(4321)]], "after {leftover}");
	}
	// PARSEONLY ON in its own batch, then off again, leaves the window usable.
	let parse_only = QueryOptions {
		parseonly: true,
		..QueryOptions::default()
	};
	for batch in apply(parse_only).into_iter().chain(apply(QueryOptions::default())) {
		s.execute(&batch, 10, &CancellationToken::new(), &mut sink)
			.await
			.expect("parseonly");
	}
	let mut sink = VecSink::default();
	s.execute("SELECT 7;", 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("after");
	assert_eq!(rows(&sink.0), vec![vec![Value::Int(7)]]);
	s.close().await;
}

#[tokio::test]
async fn nocount_hides_row_counts_like_ssms() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut sink = VecSink::default();
	s.execute(
		"SELECT 1 AS a; SET NOCOUNT ON; SELECT 2 AS b;",
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("execute");
	let counted: Vec<bool> = sink
		.0
		.iter()
		.filter_map(|e| match e {
			QueryEvent::ResultEnd { counted, .. } => Some(*counted),
			_ => None,
		})
		.collect();
	assert_eq!(counted, vec![true, false]);
	s.close().await;
}

/// Each index, foreign key, check and default of a table on its own: DROP and CREATE runs and leaves the table as it
/// was (keys other tables reference can't be dropped, so not those).
async fn parts_round_trip(s: &mut Box<dyn SqlSession>, reference: &ssmw_domain::objects::ObjectRef) {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::ObjectBrowser;
	let copy = reference.database.clone().unwrap_or_default();
	let def = MssqlBrowser
		.table_definition(&mut **s, reference)
		.await
		.expect("definition")
		.expect("created");
	let before = ssmw_scripting::table::create_table(&def).expect("script");
	let parts = def
		.indexes
		.iter()
		.filter(|i| !i.primary_key && !i.unique_constraint)
		.map(|i| i.name.clone())
		.chain(def.foreign_keys.iter().map(|f| f.name.clone()))
		.chain(def.checks.iter().map(|c| c.name.clone()))
		.chain(
			def
				.columns
				.iter()
				.filter_map(|c| c.default.as_ref().map(|(n, _)| n.clone())),
		);
	for part in parts {
		let script = ssmw_scripting::table::script_part(&def, &part, true, true).expect("part");
		run_script(s, &format!("USE [{copy}];\nGO\n{script}")).await;
	}
	let def = MssqlBrowser
		.table_definition(&mut **s, reference)
		.await
		.expect("definition")
		.expect("still there");
	let after = ssmw_scripting::table::create_table(&def).expect("script");
	assert_eq!(before, after, "{:?}: its parts scripted back the same", reference.name);
}

/// Runs a generated script batch by batch and returns the messages; fails on any error.
async fn run_script(s: &mut Box<dyn SqlSession>, script: &str) -> Vec<String> {
	let batches = ssmw_tsql::split_batches(script, &ssmw_tsql::SplitOptions::default()).expect("split");
	let mut messages = Vec::new();
	for batch in batches {
		let mut sink = VecSink::default();
		let outcome = s
			.execute(&batch.text, 10, &CancellationToken::new(), &mut sink)
			.await
			.expect("execute");
		for e in &sink.0 {
			if let QueryEvent::Message(m) = e {
				messages.push(m.text.clone());
			}
		}
		assert_eq!(outcome.errors, 0, "{}\n{messages:?}", batch.text);
	}
	messages
}

#[tokio::test]
async fn generated_backups_run_and_verify() {
	use ssmw_domain::backup::{BackupPlan, BackupType, Compression, MediaWrite};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let file = format!("/var/opt/mssql/backup/ssmw-test-{stamp}.bak");
	// SsmwFixtures is in FULL recovery after its first full backup only if set; make sure log backups are possible.
	run_script(&mut s, "ALTER DATABASE [SsmwFixtures] SET RECOVERY FULL;").await;
	let full = BackupPlan {
		media: MediaWrite::Overwrite,
		checksum: true,
		verify: true,
		compression: Compression::On,
		..BackupPlan::full("SsmwFixtures", &file)
	};
	let messages = run_script(&mut s, &ssmw_scripting::backup::backup_script(&full).expect("script")).await;
	assert!(messages.iter().any(|m| m.contains("percent processed")), "{messages:?}");
	assert!(
		messages
			.iter()
			.any(|m| m.contains("BACKUP DATABASE successfully processed")),
		"{messages:?}"
	);
	assert!(messages.iter().any(|m| m.contains("is valid")), "verify: {messages:?}");
	for kind in [BackupType::Differential, BackupType::Log] {
		let plan = BackupPlan {
			kind,
			name: format!("{kind:?}"),
			..BackupPlan::full("SsmwFixtures", &file)
		};
		run_script(&mut s, &ssmw_scripting::backup::backup_script(&plan).expect("script")).await;
	}
	let mut sink = VecSink::default();
	s.execute(
		&format!(
			"SELECT s.type FROM msdb.dbo.backupset AS s JOIN msdb.dbo.backupmediafamily AS f ON f.media_set_id = s.media_set_id \
			 WHERE f.physical_device_name = N'{file}' ORDER BY s.backup_set_id;"
		),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("history");
	let kinds: Vec<Value> = rows(&sink.0).into_iter().map(|r| r[0].clone()).collect();
	assert_eq!(
		kinds,
		vec![
			Value::Text("D".into()),
			Value::Text("I".into()),
			Value::Text("L".into())
		]
	);
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn backup_inspect_and_restore_round_trip() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::{BackupCatalog, ServerFiles};
	use ssmw_domain::backup::{BackupPlan, BackupType, FileKind, RestorePlan, RestoreStep, restore_chain};
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let file = format!("/var/opt/mssql/backup/ssmw-rt-{stamp}.bak");
	// Its own source database: other tests back up SsmwFixtures in parallel, which would break this log chain.
	let source = format!("SsmwRtSource{stamp}");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{source}];\nGO\nALTER DATABASE [{source}] SET RECOVERY FULL;\nGO\nUSE [{source}];\nGO\n\
			 CREATE SCHEMA sales;\nGO\nCREATE TABLE sales.Customer (Id int PRIMARY KEY);\n\
			 INSERT sales.Customer VALUES (1), (2), (3);\nGO\nUSE [master];"
		),
	)
	.await;
	for kind in [BackupType::Full, BackupType::Differential, BackupType::Log] {
		if kind == BackupType::Log {
			// A log backup with nothing after the differential would be "too early to apply" (and is skipped).
			run_script(&mut s, &format!("INSERT [{source}].sales.Customer VALUES (4);")).await;
		}
		let plan = BackupPlan {
			kind,
			name: format!("rt {kind:?}"),
			..BackupPlan::full(&source, &file)
		};
		run_script(&mut s, &ssmw_scripting::backup::backup_script(&plan).expect("script")).await;
	}

	// Inspect the media like the Restore dialog does.
	let sets = MssqlBrowser
		.backup_sets(&mut *s, std::slice::from_ref(&file), false)
		.await
		.expect("headeronly");
	let kinds: Vec<BackupType> = sets.iter().map(|x| x.kind).collect();
	assert_eq!(kinds, vec![BackupType::Full, BackupType::Differential, BackupType::Log]);
	assert_eq!(sets.iter().map(|x| x.position).collect::<Vec<_>>(), vec![1, 2, 3]);
	let files = MssqlBrowser
		.backup_files(&mut *s, std::slice::from_ref(&file), false, 1)
		.await
		.expect("filelist");
	assert!(files.iter().any(|f| f.kind == FileKind::Data) && files.iter().any(|f| f.kind == FileKind::Log));

	// The msdb history knows them too, and the chain is full → diff → log.
	let history = MssqlBrowser.backup_history(&mut *s, &source).await.expect("history");
	let ours: Vec<_> = history.into_iter().filter(|h| h.files == vec![file.clone()]).collect();
	let chain = restore_chain(&ours, None);
	assert_eq!(chain.iter().map(|x| x.kind).collect::<Vec<_>>(), kinds);

	// Restore it as a copy with relocated files, then check and drop it.
	let target = format!("SsmwRestore{stamp}");
	let paths = MssqlBrowser.server_paths(&mut *s).await.expect("paths");
	let data = paths.data.clone().unwrap_or_else(|| "/var/opt/mssql/data".into());
	let relocate = files
		.iter()
		.map(|f| {
			let ext = if f.kind == FileKind::Log { "ldf" } else { "mdf" };
			(
				f.logical_name.clone(),
				paths.join(&data, &format!("{target}_{}.{ext}", f.logical_name)),
			)
		})
		.collect();
	let steps = chain.iter().map(RestoreStep::from).collect();
	let plan = RestorePlan {
		relocate,
		..RestorePlan::new(&target, steps)
	};
	let messages = run_script(
		&mut s,
		&ssmw_scripting::restore::restore_script(&plan).expect("restore script"),
	)
	.await;
	assert!(
		messages
			.iter()
			.any(|m| m.contains("RESTORE LOG successfully processed")),
		"{messages:?}"
	);
	let mut sink = VecSink::default();
	s.execute(
		&format!(
			"SELECT COUNT(*) FROM [{target}].sales.Customer; SELECT state_desc FROM sys.databases WHERE name = N'{target}';"
		),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("check");
	let got = rows(&sink.0);
	assert_eq!(
		got[0],
		vec![Value::Int(4)],
		"the row inserted before the log backup is restored too"
	);
	assert_eq!(got[1], vec![Value::Text("ONLINE".into())]);

	// Restore over the source with a tail-log backup: the row written after the last log backup survives, because
	// the tail is restored last.
	run_script(&mut s, &format!("INSERT [{source}].sales.Customer VALUES (5);")).await;
	let in_place = RestorePlan {
		tail_log_backup: Some(format!("/var/opt/mssql/backup/ssmw-rt-{stamp}-tail.trn")),
		..RestorePlan::new(&source, plan.steps.clone())
	};
	run_script(
		&mut s,
		&ssmw_scripting::restore::restore_script(&in_place).expect("restore script"),
	)
	.await;
	let mut sink = VecSink::default();
	s.execute(
		&format!(
			"SELECT COUNT(*) FROM [{source}].sales.Customer; SELECT state_desc, user_access_desc FROM sys.databases WHERE name = N'{source}';"
		),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("check");
	let got = rows(&sink.0);
	assert_eq!(got[0], vec![Value::Int(5)], "the tail of the log is restored");
	assert_eq!(
		got[1],
		vec![Value::Text("ONLINE".into()), Value::Text("MULTI_USER".into())]
	);
	run_script(
		&mut s,
		&format!("DROP DATABASE [{target}];\nGO\nDROP DATABASE [{source}];"),
	)
	.await;
	s.close().await;
}

#[tokio::test]
async fn backup_report_records_and_history_cleanup() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::BackupPlan;
	use ssmw_domain::server::Engine;
	use ssmw_scripting::history::{HistoryCleanup, delete_history_script};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwHistory{stamp}");
	run_script(
		&mut s,
		&format!("CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;"),
	)
	.await;
	// Before any backup: never backed up.
	let report = MssqlBrowser.backup_report(&mut *s).await.expect("report");
	let health = report.iter().find(|h| h.database == db).expect("listed");
	assert_eq!(
		(health.recovery_model.as_str(), health.state.as_str()),
		("FULL", "ONLINE")
	);
	assert!(health.history_readable && health.preferred_backup_replica && !health.log_chain_started);
	assert_eq!(health.warnings(Engine::SqlServer), vec!["Never backed up.".to_owned()]);
	assert!(report.iter().all(|h| h.database != "tempdb"));

	let plan = BackupPlan {
		copy_only: true,
		checksum: true,
		..BackupPlan::full(&db, &format!("/var/opt/mssql/backup/ssmw-history-{stamp}.bak"))
	};
	run_script(&mut s, &ssmw_scripting::backup::backup_script(&plan).expect("script")).await;
	let report = MssqlBrowser.backup_report(&mut *s).await.expect("report");
	let health = report.iter().find(|h| h.database == db).expect("listed");
	assert!(
		health.last_full.is_some() && health.full_age_minutes.is_some_and(|m| (0..=2).contains(&m)),
		"{health:?}"
	);
	let warnings = health.warnings(Engine::SqlServer);
	assert!(warnings.len() == 1 && warnings[0].contains("log"), "{warnings:?}");

	let records = MssqlBrowser
		.backup_records(&mut *s, Some(&db), 1)
		.await
		.expect("records");
	assert_eq!(records.len(), 1);
	let r = &records[0];
	assert_eq!((r.kind.as_str(), r.copy_only, r.has_checksums), ("Full", true, true));
	assert!(r.size > 0 && r.compressed_size > 0 && !r.user.is_empty());
	assert_eq!(r.files, vec![format!("/var/opt/mssql/backup/ssmw-history-{stamp}.bak")]);
	let all = MssqlBrowser.backup_records(&mut *s, None, 1).await.expect("all");
	assert!(all.iter().any(|x| x.database == db));

	run_script(
		&mut s,
		&delete_history_script(&HistoryCleanup::Database(db.clone())).expect("script"),
	)
	.await;
	let left = MssqlBrowser
		.backup_records(&mut *s, Some(&db), 1)
		.await
		.expect("records");
	assert_eq!(left, Vec::new(), "the database's history is deleted");
	run_script(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
}

#[tokio::test]
async fn encrypted_backup_with_a_listed_certificate() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{BackupPlan, Encryption, EncryptionAlgorithm, MediaWrite};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let cert = format!("SsmwTestCert{stamp}");
	let db = format!("SsmwEncrypted{stamp}");
	run_script(
		&mut s,
		&format!(
			"USE [master];\nGO\nIF NOT EXISTS (SELECT 1 FROM sys.symmetric_keys WHERE name = N'##MS_DatabaseMasterKey##')\n\
			 \tCREATE MASTER KEY ENCRYPTION BY PASSWORD = N'Ssmw-Test-Master-Key-1!';\nGO\n\
			 CREATE CERTIFICATE [{cert}] WITH SUBJECT = N'SSMW test', EXPIRY_DATE = '20991231';\nGO\n\
			 CREATE DATABASE [{db}];"
		),
	)
	.await;
	let listed = MssqlBrowser.backup_encryptors(&mut *s).await.expect("encryptors");
	let found = listed.iter().find(|e| e.name == cert).expect("certificate listed");
	assert!(!found.asymmetric_key && found.expires.as_deref().is_some_and(|x| x.starts_with("2099-12-31")));
	assert!(listed.iter().all(|e| !e.name.starts_with("##")));

	let plan = BackupPlan {
		copy_only: true,
		media: MediaWrite::NewMediaSet {
			name: "encrypted".into(),
			description: String::new(),
		},
		encryption: Some(Encryption {
			algorithm: EncryptionAlgorithm::Aes256,
			encryptor: found.encryptor(),
		}),
		verify: true,
		..BackupPlan::full(&db, &format!("/var/opt/mssql/backup/ssmw-encrypted-{stamp}.bak"))
	};
	let messages = run_script(&mut s, &ssmw_scripting::backup::backup_script(&plan).expect("script")).await;
	assert!(messages.iter().any(|m| m.contains("is valid")), "{messages:?}");
	let records = MssqlBrowser
		.backup_records(&mut *s, Some(&db), 1)
		.await
		.expect("records");
	assert!(records.first().is_some_and(|r| r.encrypted), "{records:?}");
	run_script(
		&mut s,
		&format!("DROP DATABASE [{db}];\nGO\nDROP CERTIFICATE [{cert}];"),
	)
	.await;
	s.close().await;
}

/// Starts an Agent job and waits for the outcome of that run (`run_status` of step 0: 1 succeeded, 0 failed).
async fn run_job(s: &mut Box<dyn SqlSession>, job: &str) -> Value {
	let last = |job: &str| {
		format!(
			"SELECT TOP (1) h.instance_id, h.run_status FROM msdb.dbo.sysjobhistory AS h JOIN msdb.dbo.sysjobs AS j ON j.job_id = h.job_id \
			 WHERE j.name = N'{job}' AND h.step_id = 0 ORDER BY h.instance_id DESC;"
		)
	};
	let mut sink = VecSink::default();
	s.execute(&last(job), 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("history");
	let before = rows(&sink.0).first().map(|r| r[0].clone());
	run_script(s, &format!("EXEC msdb.dbo.sp_start_job @job_name = N'{job}';")).await;
	let started = Instant::now();
	loop {
		let mut sink = VecSink::default();
		s.execute(&last(job), 10, &CancellationToken::new(), &mut sink)
			.await
			.expect("history");
		if let Some(row) = rows(&sink.0).first()
			&& Some(&row[0]) != before.as_ref()
		{
			return row[1].clone();
		}
		assert!(started.elapsed() < Duration::from_secs(90), "the job didn't finish");
		tokio::time::sleep(Duration::from_millis(500)).await;
	}
}

#[tokio::test]
async fn scheduled_backup_jobs_run_under_agent() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{BackupPlan, BackupSchedule, Recurrence};
	use ssmw_domain::server::Engine;
	let _agent = support::turn(support::Turn::Agent).await;
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	// Agent must be running (the dev compose file enables it); skip quietly otherwise.
	let mut sink = VecSink::default();
	s.execute(
		"SELECT COUNT(*) FROM sys.dm_server_services WHERE servicename LIKE N'SQL Server Agent%' AND status_desc = N'Running';",
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("agent");
	if rows(&sink.0).first() != Some(&vec![Value::Int(1)]) {
		eprintln!("skipped: SQL Server Agent isn't running");
		return;
	}
	{
		use ssmw_application::ports::AgentJobs;
		assert_eq!(MssqlBrowser.agent_running(&mut *s).await.expect("status"), Some(true));
	}
	let db = format!("SsmwJob{stamp}");
	let (single, several) = (format!("SSMW test job {stamp}"), format!("SSMW test job {stamp} b"));
	run_script(&mut s, &format!("CREATE DATABASE [{db}];")).await;
	let plan = |database: &str| BackupPlan {
		copy_only: true,
		checksum: true,
		verify: true,
		..BackupPlan::full(database, "/var/opt/mssql/backup")
	};
	let schedule = |job: &str| BackupSchedule {
		job_name: job.to_owned(),
		folder: "/var/opt/mssql/backup".into(),
		recurrence: Recurrence::Daily,
		start: (3, 0),
		keep_days: None,
	};
	let create = |plans: Vec<BackupPlan>, job: String| {
		ssmw_scripting::job::backup_job_script(&plans, &schedule(&job), Engine::SqlServer).expect("job script")
	};
	run_script(&mut s, &create(vec![plan(&db)], single.clone())).await;
	// Two databases, one missing: the other is still backed up, and the job reports the failure.
	run_script(
		&mut s,
		&create(vec![plan(&db), plan(&format!("SsmwMissing{stamp}"))], several.clone()),
	)
	.await;
	let ok = run_job(&mut s, &single).await;
	let failed = run_job(&mut s, &several).await;
	let records = MssqlBrowser
		.backup_records(&mut *s, Some(&db), 1)
		.await
		.expect("records");
	// Clean up before asserting, so a failure leaves nothing behind.
	run_script(
		&mut s,
		&format!(
			"EXEC msdb.dbo.sp_delete_job @job_name = N'{single}';\nGO\nEXEC msdb.dbo.sp_delete_job @job_name = N'{several}';\nGO\n\
			 EXEC msdb.dbo.sp_delete_database_backuphistory @database_name = N'{db}';\nGO\nDROP DATABASE [{db}];"
		),
	)
	.await;
	s.close().await;
	assert_eq!(ok, Value::Int(1), "the single-database job succeeded");
	assert_eq!(failed, Value::Int(0), "a failed step fails the job");
	assert_eq!(records.len(), 2, "both jobs backed up the existing database");
	let file = &records[0].files[0];
	assert!(
		file.starts_with(&format!("/var/opt/mssql/backup/{db}_FULL_"))
			&& std::path::Path::new(file).extension().is_some_and(|e| e == "bak"),
		"{file}"
	);
}

#[tokio::test]
async fn a_backup_job_deletes_files_no_restore_needs() {
	use ssmw_domain::backup::{BackupPlan, BackupSchedule, Recurrence};
	use ssmw_domain::server::Engine;
	let _agent = support::turn(support::Turn::Agent).await;
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let query = async |s: &mut Box<dyn SqlSession>, sql: &str| {
		let mut sink = VecSink::default();
		s.execute(sql, 10, &CancellationToken::new(), &mut sink)
			.await
			.expect("query");
		rows(&sink.0)
	};
	if query(
		&mut s,
		"SELECT COUNT(*) FROM sys.dm_exec_sessions WHERE program_name = N'SQLAgent - Generic Refresher';",
	)
	.await
	.first()
		!= Some(&vec![Value::Int(1)])
	{
		eprintln!("skipped: SQL Server Agent isn't running");
		return;
	}
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let (db, job) = (format!("SsmwKeep{stamp}"), format!("SSMW test keep {stamp}"));
	run_script(&mut s, &format!("CREATE DATABASE [{db}];")).await;
	let plan = BackupPlan {
		verify: true,
		..BackupPlan::full(&db, "/var/opt/mssql/backup")
	};
	let schedule = BackupSchedule {
		job_name: job.clone(),
		folder: "/var/opt/mssql/backup".into(),
		recurrence: Recurrence::Daily,
		start: (3, 0),
		keep_days: Some(7),
	};
	let script = ssmw_scripting::job::backup_job_script(&[plan], &schedule, Engine::SqlServer).expect("script");
	run_script(&mut s, &script).await;
	// Four backups, 40, 30, 20 and 10 days old (that one's file deleted by hand), and one of now.
	let mut outcomes = vec![];
	for _ in 0..4 {
		outcomes.push(run_job(&mut s, &job).await);
	}
	run_script(
		&mut s,
		&format!(
			"WITH n AS (SELECT *, ROW_NUMBER() OVER (ORDER BY backup_set_id) AS i FROM msdb.dbo.backupset WHERE database_name = N'{db}')\n\
			 UPDATE n SET backup_start_date = DATEADD(day, i * 10 - 50, backup_start_date), backup_finish_date = DATEADD(day, i * 10 - 50, backup_finish_date);\n\
			 DECLARE @f nvarchar(260) = (SELECT f.physical_device_name FROM msdb.dbo.backupset AS b\n\
			 JOIN msdb.dbo.backupmediafamily AS f ON f.media_set_id = b.media_set_id WHERE b.database_name = N'{db}'\n\
			 ORDER BY b.backup_set_id OFFSET 3 ROWS FETCH NEXT 1 ROW ONLY);\n\
			 EXEC master.dbo.xp_delete_file 0, @f;"
		),
	)
	.await;
	outcomes.push(run_job(&mut s, &job).await);
	let there = query(
		&mut s,
		&format!(
			"SELECT e.file_exists FROM msdb.dbo.backupset AS b JOIN msdb.dbo.backupmediafamily AS f ON f.media_set_id = b.media_set_id\n\
			 CROSS APPLY sys.dm_os_file_exists(f.physical_device_name) AS e WHERE b.database_name = N'{db}' ORDER BY b.backup_set_id;"
		),
	)
	.await;
	run_script(
		&mut s,
		&format!(
			"DECLARE @f nvarchar(260);\nDECLARE c CURSOR LOCAL STATIC FOR SELECT f.physical_device_name FROM msdb.dbo.backupset AS b\n\
			 JOIN msdb.dbo.backupmediafamily AS f ON f.media_set_id = b.media_set_id\n\
			 CROSS APPLY sys.dm_os_file_exists(f.physical_device_name) AS e WHERE b.database_name = N'{db}' AND e.file_exists = 1;\n\
			 OPEN c; FETCH NEXT FROM c INTO @f;\nWHILE @@FETCH_STATUS = 0 BEGIN EXEC master.dbo.xp_delete_file 0, @f; FETCH NEXT FROM c INTO @f; END;\nGO\n\
			 EXEC msdb.dbo.sp_delete_job @job_name = N'{job}';\nGO\n\
			 EXEC msdb.dbo.sp_delete_database_backuphistory @database_name = N'{db}';\nGO\nDROP DATABASE [{db}];"
		),
	)
	.await;
	s.close().await;
	assert_eq!(outcomes, vec![Value::Int(1); 5], "every run succeeded");
	let there: Vec<_> = there.iter().map(|r| format!("{:?}", r[0])).collect();
	// The 10-day-old full backup is gone, so the 20-day-old one is what a restore to 7 days ago needs.
	assert_eq!(there.len(), 5, "{there:?}");
	let (gone, kept) = (&there[0], &there[2]);
	assert_ne!(gone, kept, "{there:?}");
	assert!(
		[&there[0], &there[1], &there[3]].iter().all(|t| *t == gone),
		"the older ones are gone: {there:?}"
	);
	assert_eq!(&there[4], kept, "the new one is kept: {there:?}");
}

#[tokio::test]
async fn backup_credentials_and_certificate_backup() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::{BackupCatalog, ServerFiles};
	use ssmw_domain::Secret;
	use ssmw_domain::credential::{CertificateBackup, CredentialKind, NewCredential};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let name = format!("https://ssmwtest{stamp}.blob.core.windows.net/backups");
	let credential = |secret: &str, replace| NewCredential {
		name: name.clone(),
		kind: CredentialKind::AzureSas,
		secret: Secret(secret.into()),
		replace,
	};
	MssqlBrowser
		.create_credential(&mut *s, &credential("sv=2024-01-01&sig=it's", false))
		.await
		.expect("create");
	let listed = MssqlBrowser.backup_credentials(&mut *s).await.expect("list");
	let found = listed.iter().find(|c| c.name == name).expect("listed");
	assert_eq!(found.identity, "SHARED ACCESS SIGNATURE");
	assert!(
		MssqlBrowser
			.create_credential(&mut *s, &credential("sv=1&sig=x", false))
			.await
			.is_err(),
		"no silent replace"
	);
	MssqlBrowser
		.create_credential(&mut *s, &credential("sv=1&sig=y", true))
		.await
		.expect("replace");

	let cert = format!("SsmwCertBackup{stamp}");
	run_script(
		&mut s,
		&format!(
			"USE [master];\nGO\nIF NOT EXISTS (SELECT 1 FROM sys.symmetric_keys WHERE name = N'##MS_DatabaseMasterKey##')\n\
			 \tCREATE MASTER KEY ENCRYPTION BY PASSWORD = N'Ssmw-Test-Master-Key-1!';\nGO\n\
			 CREATE CERTIFICATE [{cert}] WITH SUBJECT = N'SSMW test';"
		),
	)
	.await;
	let backup = CertificateBackup {
		certificate: cert.clone(),
		file: format!("/var/opt/mssql/backup/{cert}.cer"),
		private_key_file: format!("/var/opt/mssql/backup/{cert}.pvk"),
		password: Secret("Pa'ssword-123".into()),
		private_key: ssmw_domain::credential::PrivateKey::MasterKey,
		current_password: None,
	};
	let result = MssqlBrowser.backup_certificate(&mut *s, &backup).await;
	let folder = MssqlBrowser
		.list_folder(&mut *s, "/var/opt/mssql/backup")
		.await
		.expect("folder");
	run_script(
		&mut s,
		&format!("DROP CERTIFICATE [{cert}];\nGO\nDROP CREDENTIAL [{name}];"),
	)
	.await;
	s.close().await;
	result.expect("certificate backup");
	for ext in ["cer", "pvk"] {
		assert!(
			folder.entries.iter().any(|e| e.name == format!("{cert}.{ext}")),
			"{ext} written"
		);
	}
}

#[tokio::test]
async fn running_backups_are_listed_and_only_running_ones_stopped() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let activity = MssqlBrowser.backup_operations(&mut *s).await.expect("progress");
	assert!(
		activity.can_view_all && activity.can_stop,
		"sa may see and stop everything"
	);
	assert!(
		activity
			.operations
			.iter()
			.all(|o| o.command.starts_with("BACKUP") || o.command.starts_with("RESTORE"))
	);
	// Not a running backup (a system session, a made-up start): nothing is killed.
	let outcome = MssqlBrowser
		.stop_backup_operation(&mut *s, 1, "2000-01-01 00:00:00.000")
		.await
		.expect("stop");
	assert_eq!(outcome, ssmw_domain::backup::StopOutcome::Gone);
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn page_restore_in_place() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{BackupPlan, BackupType, PageId, RestorePlan, RestoreScope, RestoreStep};
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwPages{stamp}");
	let file = format!("/var/opt/mssql/backup/ssmw-pages-{stamp}.bak");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;\nGO\n\
			 CREATE TABLE [{db}].dbo.T (Id int PRIMARY KEY, Filler char(2000) NOT NULL DEFAULT 'x');\n\
			 INSERT [{db}].dbo.T (Id) SELECT TOP (50) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) FROM sys.all_objects;"
		),
	)
	.await;
	// Full, differential and log, with changes in between (a differential once broke page restores: 3195).
	for (kind, row) in [
		(BackupType::Full, 51),
		(BackupType::Differential, 52),
		(BackupType::Log, 53),
	] {
		let plan = BackupPlan {
			kind,
			..BackupPlan::full(&db, &file)
		};
		run_script(&mut s, &ssmw_scripting::backup::backup_script(&plan).expect("backup")).await;
		run_script(&mut s, &format!("INSERT [{db}].dbo.T (Id) VALUES ({row});")).await;
	}
	// A data page of the table (any page can be restored; a damaged one would be in suspect_pages).
	let mut sink = VecSink::default();
	s.execute(
		&format!(
			"SELECT TOP (1) allocated_page_file_id, allocated_page_page_id FROM sys.dm_db_database_page_allocations(DB_ID(N'{db}'), OBJECT_ID(N'[{db}].dbo.T'), NULL, NULL, 'DETAILED') WHERE page_type_desc = N'DATA_PAGE';"
		),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("page");
	let row = rows(&sink.0).remove(0);
	let number = |v: &Value| match v {
		Value::Int(n) => u32::try_from(*n).expect("page number"),
		other => panic!("{other:?}"),
	};
	let page = PageId {
		file: number(&row[0]),
		page: number(&row[1]),
	};
	assert_eq!(
		MssqlBrowser.suspect_pages(&mut *s, &db).await.expect("suspect"),
		Vec::new()
	);
	let step = |kind, position| RestoreStep {
		kind,
		files: vec![file.clone()],
		position,
		url: false,
		last_lsn: String::new(),
	};
	let plan = RestorePlan {
		scope: RestoreScope::Pages(vec![page]),
		tail_log_backup: Some(format!("/var/opt/mssql/backup/ssmw-pages-{stamp}-tail.trn")),
		..RestorePlan::new(
			&db,
			vec![
				step(BackupType::Full, 1),
				step(BackupType::Differential, 2),
				step(BackupType::Log, 3),
			],
		)
	};
	let script = ssmw_scripting::restore::restore_script(&plan).expect("restore script");
	let messages = run_script(&mut s, &script).await;
	let mut sink = VecSink::default();
	s.execute(
		&format!("SELECT COUNT(*) FROM [{db}].dbo.T; SELECT state_desc FROM sys.databases WHERE name = N'{db}';"),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("check");
	let got = rows(&sink.0);
	run_script(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
	assert!(
		messages
			.iter()
			.any(|m| m.contains("RESTORE LOG successfully processed")),
		"{messages:?}"
	);
	assert_eq!(
		got[0],
		vec![Value::Int(53)],
		"the rows written after every backup are kept (tail-log)"
	);
	assert_eq!(got[1], vec![Value::Text("ONLINE".into())]);
}

/// A file restored from a backup of its filegroup, and a page, while the database stays online.
#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn online_file_and_page_restore() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{Coverage, PageId, RestorePlan, RestoreScope, restore_chain, restore_chain_from};
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwOnline{stamp}");
	let file = format!("/var/opt/mssql/backup/ssmw-online-{stamp}.bak");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;\n\
			 ALTER DATABASE [{db}] ADD FILEGROUP Extra;\n\
			 ALTER DATABASE [{db}] ADD FILE (NAME = N'Extra1', FILENAME = N'/var/opt/mssql/data/{db}_x.ndf') TO FILEGROUP Extra;\nGO\n\
			 USE [{db}];\nCREATE TABLE T (Id int);\nCREATE TABLE X (Id int) ON Extra;\nINSERT T VALUES (1);\nINSERT X VALUES (1);\nGO\n\
			 BACKUP DATABASE [{db}] TO DISK = N'{file}' WITH FORMAT;\nINSERT T VALUES (2);\nINSERT X VALUES (2);\nGO\n\
			 BACKUP DATABASE [{db}] FILEGROUP = N'Extra' TO DISK = N'{file}';\nINSERT X VALUES (3);\nGO\n\
			 BACKUP DATABASE [{db}] FILEGROUP = N'Extra' TO DISK = N'{file}' WITH DIFFERENTIAL;\nINSERT X VALUES (4);\nGO\n\
			 BACKUP LOG [{db}] TO DISK = N'{file}';\nINSERT T VALUES (5);\nINSERT X VALUES (5);\nGO\nUSE master;"
		),
	)
	.await;
	let history = MssqlBrowser.backup_history(&mut *s, &db).await.expect("history");
	let media = MssqlBrowser
		.backup_sets(&mut *s, std::slice::from_ref(&file), false)
		.await
		.expect("sets");
	let whole: Vec<u32> = restore_chain(&history, None).iter().map(|b| b.position).collect();
	let base = |sets: &[ssmw_domain::backup::BackupSet]| {
		let full = sets.iter().find(|b| b.position == 2).expect("the file backup").clone();
		let chain = restore_chain_from(sets, &full, None);
		(full.coverage, chain)
	};
	let (coverage, chain) = base(&history);
	let positions: Vec<u32> = chain.iter().map(|b| b.position).collect();
	let from_media: Vec<u32> = base(&media).1.iter().map(|b| b.position).collect();
	let files = MssqlBrowser
		.backup_files(&mut *s, std::slice::from_ref(&file), false, 2)
		.await
		.expect("files");
	let present: Vec<&str> = files
		.iter()
		.filter(|f| f.present && !f.filegroup.is_empty())
		.map(|f| f.logical_name.as_str())
		.collect();
	let tail = |n: u32| Some(format!("/var/opt/mssql/backup/ssmw-online-{stamp}-{n}.trn"));
	let plan = RestorePlan {
		scope: RestoreScope::Files(vec!["Extra1".into()]),
		online: true,
		tail_log_backup: tail(1),
		..RestorePlan::new(&db, steps_of(&chain))
	};
	run_script(
		&mut s,
		&ssmw_scripting::restore::restore_script(&plan).expect("file script"),
	)
	.await;
	let mut sink = VecSink::default();
	s.execute(
		&format!(
			"SELECT COUNT(*) FROM [{db}].dbo.X; SELECT TOP (1) CONVERT(int, allocated_page_file_id), allocated_page_page_id FROM sys.dm_db_database_page_allocations(DB_ID(N'{db}'), OBJECT_ID(N'[{db}].dbo.T'), NULL, NULL, 'DETAILED') WHERE page_type_desc = N'DATA_PAGE';"
		),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("rows");
	let after_file = rows(&sink.0);
	let number = |v: &Value| match v {
		Value::Int(n) => u32::try_from(*n).expect("page number"),
		other => panic!("{other:?}"),
	};
	let page = PageId {
		file: number(&after_file[1][0]),
		page: number(&after_file[1][1]),
	};
	let plan = RestorePlan {
		scope: RestoreScope::Pages(vec![page]),
		online: true,
		tail_log_backup: tail(2),
		..RestorePlan::new(&db, steps_of(&restore_chain(&history, None)))
	};
	run_script(
		&mut s,
		&ssmw_scripting::restore::restore_script(&plan).expect("page script"),
	)
	.await;
	run_script(&mut s, &ssmw_scripting::restore::check_script(&db)).await;
	let mut sink = VecSink::default();
	s.execute(
		&format!("SELECT COUNT(*) FROM [{db}].dbo.T;"),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("rows");
	run_script(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
	assert_eq!(whole, [1, 4], "file backups aren't part of the database's chain");
	assert_eq!((coverage, positions.as_slice()), (Coverage::Files, &[2, 3, 4][..]));
	assert_eq!(from_media, positions, "headers and history agree");
	assert_eq!(present, ["Extra1"]);
	assert_eq!(
		after_file[0],
		vec![Value::Int(5)],
		"what was written after every backup is kept"
	);
	assert_eq!(rows(&sink.0)[0], vec![Value::Int(3)]);
}

/// Backups of some files and filegroups, and a partial backup, from the files the dialog lists.
#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn file_filegroup_and_partial_backups() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{BackupPlan, BackupScope, BackupType, Coverage, FileKind};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwParts{stamp}");
	let file = format!("/var/opt/mssql/backup/ssmw-parts-{stamp}.bak");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;\n\
			 ALTER DATABASE [{db}] ADD FILEGROUP Extra;\nALTER DATABASE [{db}] ADD FILEGROUP Old;\n\
			 ALTER DATABASE [{db}] ADD FILE (NAME = N'Extra1', FILENAME = N'/var/opt/mssql/data/{db}_x.ndf') TO FILEGROUP Extra;\n\
			 ALTER DATABASE [{db}] ADD FILE (NAME = N'Old1', FILENAME = N'/var/opt/mssql/data/{db}_o.ndf') TO FILEGROUP Old;\n\
			 ALTER DATABASE [{db}] MODIFY FILEGROUP Old READ_ONLY;\nGO\n\
			 BACKUP DATABASE [{db}] TO DISK = N'{file}' WITH FORMAT;"
		),
	)
	.await;
	let files = MssqlBrowser.database_files(&mut *s, &db).await.expect("files");
	// Appended to the media: verified through the set's position in msdb.
	let plan = |kind, scope| BackupPlan {
		kind,
		scope,
		name: String::new(),
		verify: true,
		..BackupPlan::full(&db, &file)
	};
	let scopes = [
		(
			BackupType::Full,
			BackupScope::Files {
				files: vec![],
				filegroups: vec!["Extra".into()],
			},
		),
		(
			BackupType::Differential,
			BackupScope::Files {
				files: vec!["Extra1".into()],
				filegroups: vec![],
			},
		),
	];
	for (kind, scope) in scopes {
		let script = ssmw_scripting::backup::backup_script(&plan(kind, scope)).expect("script");
		run_script(&mut s, &script).await;
	}
	// Under the simple recovery model: a partial backup and a partial differential; a read-write filegroup on its
	// own is refused before SQL Server gets to it.
	run_script(&mut s, &format!("ALTER DATABASE [{db}] SET RECOVERY SIMPLE;")).await;
	let simple = MssqlBrowser.database_files(&mut *s, &db).await.expect("files");
	let partial = BackupScope::Partial {
		read_only_filegroups: vec!["Old".into()],
	};
	for kind in [BackupType::Full, BackupType::Differential] {
		let plan = plan(kind, partial.clone());
		assert_eq!(plan.file_problems(&simple), Vec::<String>::new());
		run_script(&mut s, &ssmw_scripting::backup::backup_script(&plan).expect("script")).await;
	}
	let extra = plan(
		BackupType::Full,
		BackupScope::Files {
			files: vec![],
			filegroups: vec!["Extra".into()],
		},
	);
	let history = MssqlBrowser.backup_history(&mut *s, &db).await.expect("history");
	run_script(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
	assert!(!files.simple_recovery && simple.simple_recovery);
	assert_eq!(files.memory_optimized, None);
	assert!(extra.file_problems(&simple).join(" ").contains("simple recovery"));
	assert_eq!(extra.file_problems(&files), Vec::<String>::new());
	let listed: Vec<(&str, FileKind, &str, bool, bool)> = files
		.files
		.iter()
		.map(|f| {
			(
				f.logical_name.as_str(),
				f.kind,
				f.filegroup.as_str(),
				f.read_only,
				f.present,
			)
		})
		.collect();
	assert_eq!(
		listed,
		[
			(db.as_str(), FileKind::Data, "PRIMARY", false, true),
			(format!("{db}_log").as_str(), FileKind::Log, "", false, true),
			("Extra1", FileKind::Data, "Extra", false, true),
			("Old1", FileKind::Data, "Old", true, true),
		]
	);
	// Newest first.
	let taken: Vec<(BackupType, Coverage)> = history.iter().rev().map(|b| (b.kind, b.coverage)).collect();
	assert_eq!(
		taken,
		[
			(BackupType::Full, Coverage::Database),
			(BackupType::Full, Coverage::Files),
			(BackupType::Differential, Coverage::Files),
			(BackupType::Full, Coverage::Partial),
			(BackupType::Differential, Coverage::Partial),
		]
	);
}

/// Stopping at a marked transaction, a step at a time, and what the stripes of a backup say about themselves.
#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn restore_to_a_marked_transaction() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{
		BackupPlan, BackupType, Broker, MarkPlace, MediaProblem, RestorePlan, StopMark, mark_place, media_problem,
		restore_chain_to_mark,
	};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let (db, copy) = (format!("SsmwMarks{stamp}"), format!("SsmwMarksCopy{stamp}"));
	let file = format!("/var/opt/mssql/backup/ssmw-marks-{stamp}.bak");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;\nGO\nCREATE TABLE [{db}].dbo.T (Id int);"
		),
	)
	.await;
	for (kind, row) in [(BackupType::Full, 1), (BackupType::Log, 2), (BackupType::Log, 3)] {
		// The same mark name every time: only AFTER tells them apart.
		run_script(
			&mut s,
			&format!("USE [{db}];\nGO\nBEGIN TRAN load WITH MARK N'load {row}'; INSERT T VALUES ({row}); COMMIT;\nINSERT T VALUES ({row}0);\nGO\nUSE master;"),
		)
		.await;
		let plan = BackupPlan {
			kind,
			..BackupPlan::full(&db, &file)
		};
		run_script(&mut s, &ssmw_scripting::backup::backup_script(&plan).expect("backup")).await;
	}
	// The mark before the first full backup is recorded or not: no log chain yet.
	let mut marks = Vec::new();
	for _ in 0..50 {
		marks = MssqlBrowser.log_marks(&mut *s, &db).await.expect("marks");
		if marks.len() >= 2 {
			break;
		}
		tokio::time::sleep(Duration::from_millis(100)).await;
	}
	let mark = marks
		.iter()
		.find(|m| m.description == "load 2")
		.expect("the mark")
		.clone();
	let history = MssqlBrowser.backup_history(&mut *s, &db).await.expect("history");
	let chain = restore_chain_to_mark(&history, &mark.lsn);
	let files = MssqlBrowser
		.backup_files(&mut *s, std::slice::from_ref(&file), false, 1)
		.await
		.expect("files");
	let mut seen = Vec::new();
	for before in [false, true] {
		let plan = RestorePlan {
			relocate: relocated(&files, &copy),
			replace: true,
			keep_cdc: true,
			broker: Broker::New,
			stop_mark: Some(StopMark {
				mark: mark.name.clone(),
				before,
				after: Some(mark.time.clone()),
			}),
			..RestorePlan::new(&copy, steps_of(&chain))
		};
		for step in ssmw_scripting::restore::restore_steps(&plan).expect("steps") {
			run_script(&mut s, &step.text).await;
		}
		let mut sink = VecSink::default();
		s.execute(
			&format!("SELECT Id FROM [{copy}].dbo.T ORDER BY Id;"),
			10,
			&CancellationToken::new(),
			&mut sink,
		)
		.await
		.expect("rows");
		seen.push(rows(&sink.0));
	}
	let stripes: Vec<String> = (1..=2)
		.map(|n| format!("/var/opt/mssql/backup/ssmw-marks-{stamp}-{n}.bak"))
		.collect();
	run_script(
		&mut s,
		&format!(
			"BACKUP DATABASE [{db}] TO DISK = N'{}', DISK = N'{}' WITH FORMAT, MEDIANAME = N'Two stripes';",
			stripes[0], stripes[1]
		),
	)
	.await;
	let labels = MssqlBrowser
		.media_labels(&mut *s, &stripes, false)
		.await
		.expect("labels");
	run_script(&mut s, &format!("DROP DATABASE [{db}]; DROP DATABASE [{copy}];")).await;
	s.close().await;
	assert_eq!(
		marks.iter().take(2).map(|m| m.description.as_str()).collect::<Vec<_>>(),
		["load 3", "load 2"],
		"newest first: {marks:?}"
	);
	assert_eq!(
		(chain.len(), mark_place(&history, &chain, &mark)),
		(2, MarkPlace::Held),
		"the full backup and the log holding the mark"
	);
	let ids = |list: &[i64]| list.iter().map(|n| vec![Value::Int(*n)]).collect::<Vec<_>>();
	assert_eq!(
		seen[0],
		ids(&[1, 2, 10]),
		"the marked transaction is in, what came after is not"
	);
	assert_eq!(seen[1], ids(&[1, 10]), "stopped just before it");
	assert_eq!(media_problem(&labels), None);
	assert_eq!(labels[1].name, "Two stripes");
	assert_eq!(
		media_problem(&labels[1..]),
		Some(MediaProblem::Missing {
			parts: 2,
			missing: vec![1]
		})
	);
}

/// Restoring over a database to a time or a mark, with a tail-log backup: whichever log holds the point, the database
/// comes back there, and a point nobody finds is told.
#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn stop_points_with_a_tail_log_backup() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{RestorePlan, RestoreScope, StopMark, restore_chain};
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwStops{stamp}");
	let file = format!("/var/opt/mssql/backup/ssmw-stops-{stamp}.bak");
	let mut seen = Vec::new();
	// One database per stop point: each restore changes the log's history.
	let mark = |name: &str| StopMark {
		mark: name.into(),
		..StopMark::default()
	};
	let cases = [
		None,
		Some(mark("first")),
		Some(mark("in the tail")),
		Some(mark("nowhere")),
	];
	for (n, stop) in cases.into_iter().enumerate() {
		run_script(
			&mut s,
			&format!(
				"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;\nGO\nUSE [{db}];\nCREATE TABLE T (Id int);\n\
				 BACKUP DATABASE [{db}] TO DISK = N'{file}' WITH FORMAT;\n\
				 BEGIN TRAN [first] WITH MARK; INSERT T VALUES (1); COMMIT;\nWAITFOR DELAY '00:00:01.5';"
			),
		)
		.await;
		let now = server_now(&mut s).await;
		run_script(
			&mut s,
			&format!(
				"WAITFOR DELAY '00:00:01.5';\nINSERT T VALUES (2);\nBACKUP LOG [{db}] TO DISK = N'{file}';\nINSERT T VALUES (3);\n\
				 BACKUP LOG [{db}] TO DISK = N'{file}';\n\
				 BEGIN TRAN [in the tail] WITH MARK; INSERT T VALUES (4); COMMIT;\nINSERT T VALUES (5);\nGO\nUSE master;"
			),
		)
		.await;
		let history = MssqlBrowser
			.backup_sets(&mut *s, std::slice::from_ref(&file), false)
			.await
			.expect("sets");
		let plan = RestorePlan {
			stop_at: stop.is_none().then_some(now),
			stop_mark: stop,
			tail_log_backup: Some(format!("/var/opt/mssql/backup/ssmw-stops-{stamp}-{n}.trn")),
			..RestorePlan::new(&db, steps_of(&restore_chain(&history, None)))
		};
		let errors = run_script_lenient(&mut s, &ssmw_scripting::restore::restore_script(&plan).expect("script")).await;
		let mut sink = VecSink::default();
		let _ = s
			.execute(
				&format!(
					"SELECT user_access_desc FROM sys.databases WHERE name = N'{db}' AND state = 0; SELECT COUNT(*) FROM [{db}].dbo.T;"
				),
				10,
				&CancellationToken::new(),
				&mut sink,
			)
			.await;
		seen.push((errors, rows(&sink.0)));
		run_script(
			&mut s,
			&format!("IF DATABASEPROPERTYEX(N'{db}', 'Status') = N'RESTORING' RESTORE DATABASE [{db}] WITH RECOVERY;\nGO\nDROP DATABASE [{db}];"),
		)
		.await;
	}
	// A log backup the plan doesn't know of: nothing is touched, whole database or a file.
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;\nGO\n\
			 BACKUP DATABASE [{db}] TO DISK = N'{file}' WITH FORMAT;\nBACKUP LOG [{db}] TO DISK = N'{file}';"
		),
	)
	.await;
	let history = MssqlBrowser.backup_history(&mut *s, &db).await.expect("history");
	run_script(&mut s, &format!("BACKUP LOG [{db}] TO DISK = N'{file}';")).await;
	let whole = RestorePlan {
		tail_log_backup: Some(format!("/var/opt/mssql/backup/ssmw-stops-{stamp}-x.trn")),
		..RestorePlan::new(&db, steps_of(&restore_chain(&history, None)))
	};
	let offline = RestorePlan {
		scope: RestoreScope::Files(vec![db.clone()]),
		..whole.clone()
	};
	let online = RestorePlan {
		online: true,
		..offline.clone()
	};
	let mut refused = Vec::new();
	for plan in [whole, offline, online] {
		let errors = run_script_lenient(&mut s, &ssmw_scripting::restore::restore_script(&plan).expect("script")).await;
		let mut sink = VecSink::default();
		s.execute(
			&format!("SELECT state_desc + N' ' + user_access_desc FROM sys.databases WHERE name = N'{db}';"),
			10,
			&CancellationToken::new(),
			&mut sink,
		)
		.await
		.expect("state");
		refused.push((errors, rows(&sink.0)));
	}
	run_script(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
	let back = |n: i64| vec![vec![Value::Text("MULTI_USER".into())], vec![Value::Int(n)]];
	for (i, rows) in [(0, 1), (1, 1), (2, 4)] {
		assert_eq!(seen[i].0, Vec::<String>::new(), "stop point {i}");
		assert_eq!(seen[i].1, back(rows), "stop point {i}");
	}
	assert!(
		seen[3].0[0].starts_with("No log backup reached the point to stop at"),
		"{:?}",
		seen[3]
	);
	for (errors, state) in &refused {
		assert!(
			errors[0].contains("wer log backup than the chosen ones") || errors[0].contains("PRIMARY"),
			"{errors:?}"
		);
		assert_eq!(
			state,
			&vec![vec![Value::Text("ONLINE MULTI_USER".into())]],
			"{errors:?}"
		);
	}
	assert_eq!(
		refused[2].0.len(),
		1,
		"the online script skips the rest: {:?}",
		refused[2].0
	);
}

/// The server's clock, `yyyy-mm-dd hh:mm:ss`.
async fn server_now(s: &mut Box<dyn SqlSession>) -> String {
	let mut sink = VecSink::default();
	s.execute(
		"SELECT CONVERT(nvarchar(19), GETDATE(), 120);",
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("now");
	match &rows(&sink.0)[0][0] {
		Value::Text(t) => t.clone(),
		other => panic!("{other:?}"),
	}
}

/// New file names for a restore as `copy`.
fn relocated(files: &[ssmw_domain::backup::BackupFile], copy: &str) -> Vec<(String, String)> {
	files
		.iter()
		.map(|f| {
			let ext = if f.kind == ssmw_domain::backup::FileKind::Log {
				"ldf"
			} else {
				"mdf"
			};
			(
				f.logical_name.clone(),
				format!("/var/opt/mssql/data/{copy}_{}.{ext}", f.logical_name),
			)
		})
		.collect()
}

fn steps_of(chain: &[ssmw_domain::backup::BackupSet]) -> Vec<ssmw_domain::backup::RestoreStep> {
	chain.iter().map(ssmw_domain::backup::RestoreStep::from).collect()
}

#[tokio::test]
async fn striped_compressed_backup_restores_to_a_point_in_time() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::BackupCatalog;
	use ssmw_domain::backup::{BackupPlan, BackupType, Compression, Destination, RestorePlan, restore_chain};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let (db, copy) = (format!("SsmwPitr{stamp}"), format!("SsmwPitrCopy{stamp}"));
	let stripes: Vec<String> = (1..=2)
		.map(|n| format!("/var/opt/mssql/backup/ssmw-pitr-{stamp}-{n}.bak"))
		.collect();
	let log = format!("/var/opt/mssql/backup/ssmw-pitr-{stamp}.trn");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY FULL;\nGO\n\
			 CREATE TABLE [{db}].dbo.T (Id int PRIMARY KEY);\nINSERT [{db}].dbo.T VALUES (1);"
		),
	)
	.await;
	let full = BackupPlan {
		compression: Compression::On,
		checksum: true,
		destination: Destination::Disk(stripes.clone()),
		..BackupPlan::full(&db, "")
	};
	run_script(&mut s, &ssmw_scripting::backup::backup_script(&full).expect("full")).await;
	// Row 2, then the point in time (a whole second later), then row 3 after it.
	run_script(
		&mut s,
		&format!("INSERT [{db}].dbo.T VALUES (2);\nWAITFOR DELAY '00:00:01.200';"),
	)
	.await;
	let at = server_now(&mut s).await;
	run_script(
		&mut s,
		&format!("WAITFOR DELAY '00:00:01.200';\nINSERT [{db}].dbo.T VALUES (3);"),
	)
	.await;
	let log_plan = BackupPlan {
		kind: BackupType::Log,
		checksum: true,
		..BackupPlan::full(&db, &log)
	};
	run_script(&mut s, &ssmw_scripting::backup::backup_script(&log_plan).expect("log")).await;

	// The chain from history as of `at`, restored as a copy with relocated files.
	let history = MssqlBrowser.backup_history(&mut *s, &db).await.expect("history");
	let chain = restore_chain(&history, Some(&at));
	assert_eq!(chain.len(), 2, "{chain:?}");
	assert_eq!(chain[0].files, stripes, "both stripes, in order");
	let files = MssqlBrowser
		.backup_files(&mut *s, &stripes, false, 1)
		.await
		.expect("files");
	let (relocate, steps) = (relocated(&files, &copy), steps_of(&chain));
	let plan = RestorePlan {
		relocate,
		stop_at: Some(at.clone()),
		// As the dialog does: only when every set has checksums (RESTORE … CHECKSUM fails otherwise).
		checksum: chain.iter().all(|x| x.has_checksums),
		..RestorePlan::new(&copy, steps)
	};
	run_script(
		&mut s,
		&ssmw_scripting::restore::restore_script(&plan).expect("restore"),
	)
	.await;
	let mut sink = VecSink::default();
	s.execute(
		&format!("SELECT Id FROM [{copy}].dbo.T ORDER BY Id;"),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("rows");
	let got = rows(&sink.0);
	run_script(&mut s, &format!("DROP DATABASE [{copy}];\nGO\nDROP DATABASE [{db}];")).await;
	s.close().await;
	assert_eq!(
		got,
		vec![vec![Value::Int(1)], vec![Value::Int(2)]],
		"stopped at {at}: row 3 came later"
	);
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one table, change after change")]
async fn a_table_becomes_what_was_designed() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::ObjectBrowser;
	use ssmw_domain::design::{TableDesign, TableForm};
	use ssmw_domain::metadata::{CheckConstraint, ForeignKey, IndexKind, Storage, TableColumn, TableIndex};
	use ssmw_scripting::alter::design_script;

	async fn read(s: &mut Box<dyn SqlSession>, db: &str, name: &str) -> TableForm {
		MssqlBrowser
			.table_form(&mut **s, db, "sales", Some(name))
			.await
			.expect("form")
	}
	/// The table as a script, its lines sorted: a computed column that was made again is the last one then.
	fn lines(t: &ssmw_domain::metadata::TableDefinition) -> Vec<String> {
		let script = ssmw_scripting::table::create_table(t).expect("script");
		let mut lines: Vec<String> = script
			.replace(" ON [PRIMARY]", "")
			.replace(" WITH (DATA_COMPRESSION = NONE)", "")
			.lines()
			.map(|l| l.trim().trim_end_matches(',').to_owned())
			.collect();
		lines.sort();
		lines
	}
	async fn apply(s: &mut Box<dyn SqlSession>, db: &str, design: &TableDesign) -> TableForm {
		let design = design.named();
		assert_eq!(design.problems(), Vec::<String>::new());
		let script = design_script(&design).expect("script");
		run_script(s, &script).await;
		let form = read(s, db, &design.now.name).await;
		let is = form
			.table
			.as_ref()
			.unwrap_or_else(|| panic!("no table after\n{script}"));
		assert_eq!(lines(is), lines(&design.now), "{script}");
		form
	}
	fn again(form: TableForm) -> TableDesign {
		TableDesign::of(form.table.expect("table"), form.references)
	}

	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwDesign{stamp}");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nUSE [{db}];\nGO\nCREATE SCHEMA [sales];\nGO\n\
			 CREATE TYPE [dbo].[Email] FROM nvarchar(320) NULL;"
		),
	)
	.await;

	// A new table.
	let empty = MssqlBrowser
		.table_form(&mut *s, &db, "sales", None)
		.await
		.expect("form of a new table");
	assert!(empty.table.is_none() && empty.can_change);
	assert_eq!(empty.schemas, ["dbo", "sales"]);
	let mut d = TableDesign::new_in("sales");
	d.now.name = "Customer".into();
	d.now.description = Some("Who buys, and where they're from".into());
	let mut id = TableColumn::plain("Id", "int");
	id.identity = Some(("1".into(), "1".into()));
	id.nullable = false;
	d.add_column(id);
	d.set_in_key(0, true);
	let mut name = TableColumn::plain("Name", "nvarchar(50)");
	name.default = Some((String::new(), "(N'?')".into()));
	name.description = Some("As on the passport".into());
	d.add_column(name);
	let mut email = TableColumn::plain("Email", "int");
	email.set_type("Email", &empty.types).expect("alias type");
	d.add_column(email);
	let mut short = TableColumn::plain("Short", "int");
	short.computed = Some("(left([Name],(3)))".into());
	d.add_column(short);
	d.add_column(TableColumn::plain("Country", "char(2)"));
	d.set_unique(2, true);
	for key in ["Name", "Short", "Country"] {
		d.now
			.indexes
			.push(TableIndex::new("", IndexKind::Nonclustered, &[key], Storage::default()));
		d.from.indexes.push(None);
	}
	d.now.checks.push(CheckConstraint {
		name: String::new(),
		definition: "(len([Name])>(0))".into(),
		disabled: false,
		not_trusted: false,
		not_for_replication: false,
	});
	d.from.checks.push(None);
	let form = apply(&mut s, &db, &d).await;
	assert_eq!(again(form.clone()).changes(), 0);

	// A table that points at it, a trigger, and rows.
	run_script(
		&mut s,
		"CREATE TABLE [sales].[Order] ([Id] int NOT NULL PRIMARY KEY, [CustomerId] int NOT NULL,\n\
		 CONSTRAINT [FK_Order_Customer] FOREIGN KEY ([CustomerId]) REFERENCES [sales].[Customer] ([Id]) ON DELETE CASCADE);\nGO\n\
		 CREATE TRIGGER [sales].[Watch] ON [sales].[Customer] AFTER INSERT, DELETE AS SET NOCOUNT ON;\nGO\n\
		 INSERT [sales].[Customer] ([Name], [Email], [Country]) VALUES (N'Ana', N'a@x', 'IQ'), (N'Bo', N'b@x', NULL);\n\
		 INSERT [sales].[Order] VALUES (1, 1), (2, 2);",
	)
	.await;
	let form = read(&mut s, &db, "Customer").await;
	assert_eq!(form.references.len(), 1);
	assert_eq!(form.references[0].key.referenced_columns, ["Id"]);
	assert_eq!(
		(form.triggers[0].name.as_str(), form.triggers[0].events.as_str()),
		("Watch", "INSERT, DELETE")
	);

	// The key's type, with the foreign key of the other table. That one's column has to follow, so it is refused as a
	// whole: nothing of it stays.
	let mut d = again(form.clone());
	d.now.columns[0].set_type("bigint", &[]).expect("type");
	d.now.columns[4].set_type("char(3)", &[]).expect("type");
	let errors = run_script_lenient(&mut s, &design_script(&d).expect("script")).await;
	assert_ne!(errors, Vec::<String>::new());
	assert_eq!(read(&mut s, &db, "Customer").await.table, form.table, "{errors:?}");

	// More room, another type, a mask, sparse, a default gone; the index and the computed column come back.
	let mut d = again(form);
	d.now.columns[1].set_type("nvarchar(200)", &[]).expect("type");
	d.now.columns[1].default = None;
	d.now.columns[4].set_type("nvarchar(3)", &[]).expect("type");
	d.now.columns[4].sparse = true;
	d.now.columns[2].mask = Some("email()".into());
	d.now.columns[1].description = None;
	d.now.description = Some("Buyers".into());
	let form = apply(&mut s, &db, &d).await;

	// Names: two columns change places, the table, an index, the key and the check get new ones.
	let mut d = again(form);
	d.now.name = "Client".into();
	d.rename_column(1, "x");
	d.rename_column(3, "Name");
	d.rename_column(1, "Country");
	for i in &mut d.now.indexes {
		i.name.push_str("_new");
	}
	d.now.checks[0].name = "CK_Client".into();
	let form = apply(&mut s, &db, &d).await;
	assert_eq!(form.references[0].key.referenced_table, "Client");

	// What uses a column in an expression follows its new name and type.
	let mut d = again(form);
	d.rename_column(1, "FullName");
	d.now.columns[1].set_type("varchar(80)", &[]).expect("type");
	d.now.indexes[1].filter = Some("([FullName] IS NOT NULL)".into());
	let mut long = TableColumn::plain("Long", "int");
	long.computed = Some("(len([FullName])+len([Added]))".into());
	d.add_column(TableColumn::plain("Added", "nvarchar(10)"));
	d.add_column(long);
	assert!(d.now.checks[0].definition.contains("[FullName]"));
	let form = apply(&mut s, &db, &d).await;
	let mut d = again(form);
	let at = d.now.columns.iter().position(|c| c.name == "Long").expect("column");
	d.remove_column(at);
	let form = apply(&mut s, &db, &d).await;

	// Another key: the foreign key goes and comes back as it was.
	let mut d = again(form);
	let key = d.now.indexes.iter().position(|i| i.primary_key).expect("key");
	d.now.indexes[key].kind = IndexKind::Nonclustered;
	d.now
		.columns
		.iter_mut()
		.filter(|c| c.sparse)
		.for_each(|c| c.sparse = false);
	let at = d
		.now
		.columns
		.iter()
		.position(|c| c.computed.is_some())
		.expect("computed");
	d.remove_column(at);
	let mut parent = TableColumn::plain("Parent", "int");
	parent.sparse = true;
	d.add_column(parent);
	d.now.foreign_keys.push(ForeignKey {
		name: String::new(),
		columns: vec!["Parent".into()],
		referenced_schema: "sales".into(),
		referenced_table: "Client".into(),
		referenced_columns: vec!["Id".into()],
		on_delete: "NO_ACTION".into(),
		on_update: "NO_ACTION".into(),
		disabled: true,
		not_trusted: true,
		not_for_replication: false,
	});
	d.from.foreign_keys.push(None);
	d.now.checks[0].disabled = true;
	d.now.checks[0].not_trusted = true;
	let form = apply(&mut s, &db, &d).await;
	assert_eq!(form.references.len(), 1, "one from the other table, not its own");

	// Everything that was switched off, on again; an index off.
	let mut d = again(form);
	(d.now.checks[0].disabled, d.now.checks[0].not_trusted) = (false, false);
	(d.now.foreign_keys[0].disabled, d.now.foreign_keys[0].not_trusted) = (false, false);
	let last = d.now.indexes.len() - 1;
	d.now.indexes[last].disabled = true;
	d.now.lock_escalation = Some("AUTO".into());
	let form = apply(&mut s, &db, &d).await;
	let mut sink = VecSink::default();
	let count = "SELECT COUNT(*) FROM [sales].[Client] AS c JOIN [sales].[Order] AS o ON o.[CustomerId] = c.[Id]";
	s.execute(count, 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("count");
	let rows = rows(&sink.0);
	run_script(&mut s, &format!("USE [master];\nGO\nDROP DATABASE [{db}];")).await;
	s.close().await;
	assert!(form.table.is_some());
	assert_eq!(rows, vec![vec![Value::Int(2)]], "every row is still there");
}

#[tokio::test]
async fn scripted_tables_round_trip() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::ObjectBrowser;
	use ssmw_domain::objects::{ObjectKind, ObjectRef};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let copy = format!("SsmwScriptRt{stamp}");
	let table = |database: &str, schema: &str, name: &str| ObjectRef {
		kind: ObjectKind::Table,
		database: Some(database.to_owned()),
		schema: Some(schema.to_owned()),
		name: Some(name.to_owned()),
		..ObjectRef::server()
	};
	// What the fixture tables depend on.
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{copy}];\nGO\nUSE [{copy}];\nGO\nCREATE SCHEMA [sales];\nGO\nCREATE SCHEMA [audit];\nGO\n\
			 CREATE SCHEMA [weird ]] name];\nGO\nCREATE TYPE [dbo].[Email] FROM nvarchar(320) NULL;\nGO\n\
			 CREATE SEQUENCE [sales].[InvoiceNumber] AS bigint START WITH 1000;"
		),
	)
	.await;
	let tables = [
		("sales", "Customer"),
		("sales", "Product"),
		("sales", "Order"),
		("sales", "OrderLine"),
		("audit", "OrderChange"),
		("weird ] name", "select"),
	];
	let mut scripts = Vec::new();
	for (schema, name) in tables {
		let def = MssqlBrowser
			.table_definition(&mut *s, &table("SsmwFixtures", schema, name))
			.await
			.expect("definition")
			.unwrap_or_else(|| panic!("{schema}.{name} found"));
		let script = ssmw_scripting::table::create_table(&def).expect("script");
		run_script(&mut s, &script).await;
		scripts.push((schema, name, script));
	}
	let mut rescripted = Vec::new();
	for (schema, name, _) in &scripts {
		let def = MssqlBrowser
			.table_definition(&mut *s, &table(&copy, schema, name))
			.await
			.expect("definition")
			.expect("created");
		rescripted.push(ssmw_scripting::table::create_table(&def).expect("script"));
	}
	for (schema, name, _) in &scripts {
		parts_round_trip(&mut s, &table(&copy, schema, name)).await;
	}
	run_script(&mut s, &format!("USE [master];\nGO\nDROP DATABASE [{copy}];")).await;
	s.close().await;
	for ((schema, name, original), again) in scripts.iter().zip(&rescripted) {
		assert_eq!(original, again, "{schema}.{name} scripts back the same");
	}
	let customer = &scripts[0].2;
	for part in [
		"[CustomerId] int IDENTITY(1, 1) NOT NULL",
		"[Email] [dbo].[Email] NULL",
		"[RowVer] rowversion NOT NULL",
		"CONSTRAINT [PK_Customer] PRIMARY KEY CLUSTERED ([CustomerId] ASC)",
		"CREATE UNIQUE NONCLUSTERED INDEX [UX_Customer_Email] ON [sales].[Customer] ([Email] ASC) WHERE ([Email] IS NOT NULL);",
	] {
		assert!(customer.contains(part), "{part}\n---\n{customer}");
	}
	assert!(scripts[1].2.contains("[NetPrice] AS ("), "{}", scripts[1].2);
	assert!(
		scripts[3]
			.2
			.contains("REFERENCES [sales].[Order] ([OrderId]) ON DELETE CASCADE;"),
		"{}",
		scripts[3].2
	);
}

#[tokio::test]
async fn page_restore_is_refused_in_simple_recovery() {
	use ssmw_domain::backup::{BackupPlan, BackupType, PageId, RestorePlan, RestoreScope, RestoreStep};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwPagesSimple{stamp}");
	let file = format!("/var/opt/mssql/backup/ssmw-pages-simple-{stamp}.bak");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] SET RECOVERY SIMPLE;\nGO\nCREATE TABLE [{db}].dbo.T (Id int);"
		),
	)
	.await;
	run_script(
		&mut s,
		&ssmw_scripting::backup::backup_script(&BackupPlan::full(&db, &file)).expect("backup"),
	)
	.await;
	run_script(&mut s, &format!("INSERT [{db}].dbo.T VALUES (1);")).await;
	let plan = RestorePlan {
		scope: RestoreScope::Pages(vec![PageId { file: 1, page: 300 }]),
		tail_log_backup: Some(format!("/var/opt/mssql/backup/ssmw-pages-simple-{stamp}.trn")),
		..RestorePlan::new(
			&db,
			vec![RestoreStep {
				kind: BackupType::Full,
				files: vec![file.clone()],
				position: 1,
				url: false,
				last_lsn: String::new(),
			}],
		)
	};
	let script = ssmw_scripting::restore::restore_script(&plan).expect("script");
	let mut errors = Vec::new();
	for batch in ssmw_tsql::split_batches(&script, &ssmw_tsql::SplitOptions::default()).expect("split") {
		let mut sink = VecSink::default();
		let _ = s.execute(&batch.text, 10, &CancellationToken::new(), &mut sink).await;
		for e in &sink.0 {
			if let QueryEvent::Message(m) = e
				&& m.class > 10
			{
				errors.push(m.text.clone());
			}
		}
	}
	let mut sink = VecSink::default();
	s.execute(
		&format!("SELECT COUNT(*) FROM [{db}].dbo.T; SELECT state_desc FROM sys.databases WHERE name = N'{db}';"),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("check");
	let got = rows(&sink.0);
	run_script(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
	assert!(
		errors.first().is_some_and(|e| e.contains("FULL or BULK_LOGGED")),
		"{errors:?}"
	);
	assert_eq!(got[0], vec![Value::Int(1)], "nothing was restored");
	assert_eq!(got[1], vec![Value::Text("ONLINE".into())], "still online");
}

#[tokio::test]
async fn scripted_edge_case_tables_round_trip_or_refuse() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::ObjectBrowser;
	use ssmw_domain::objects::{ObjectKind, ObjectRef};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let (src, dst) = (format!("SsmwEdge{stamp}"), format!("SsmwEdgeCopy{stamp}"));
	let table = |database: &str, name: &str| ObjectRef {
		kind: ObjectKind::Table,
		database: Some(database.to_owned()),
		schema: Some("dbo".to_owned()),
		name: Some(name.to_owned()),
		..ObjectRef::server()
	};
	let setup = "CREATE PARTITION FUNCTION PF (int) AS RANGE RIGHT FOR VALUES (10, 20);\nGO\n\
		 CREATE PARTITION SCHEME PS AS PARTITION PF ALL TO ([PRIMARY]);\nGO\n\
		 CREATE XML SCHEMA COLLECTION dbo.Notes AS N'<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\"><xs:element \
		 name=\"n\" type=\"xs:string\"/></xs:schema>';\nGO\n\
		 CREATE COLUMN MASTER KEY CMK WITH (KEY_STORE_PROVIDER_NAME = N'MSSQL_CERTIFICATE_STORE', KEY_PATH = N'x');\nGO\n\
		 CREATE COLUMN ENCRYPTION KEY CEK WITH VALUES (COLUMN_MASTER_KEY = CMK, ALGORITHM = 'RSA_OAEP', ENCRYPTED_VALUE = \
		 0x0102);\nGO\n";
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{src}];\nGO\nCREATE DATABASE [{dst}];\nGO\nUSE [{dst}];\nGO\n{setup}USE [{src}];\nGO\n{setup}\
			 CREATE TABLE dbo.Masked (Id int IDENTITY(-5, -2) NOT FOR REPLICATION NOT NULL PRIMARY KEY,\n\
			 \tCard varchar(20) MASKED WITH (FUNCTION = 'partial(1, \"xx\", 0)') NULL);\nGO\n\
			 CREATE TABLE dbo.Opts (Id int NOT NULL CONSTRAINT PK_Opts PRIMARY KEY, A int NULL);\nGO\n\
			 CREATE INDEX IX_Opts_A ON dbo.Opts (A) WITH (FILLFACTOR = 100, STATISTICS_NORECOMPUTE = ON);\nGO\n\
			 ALTER INDEX IX_Opts_A ON dbo.Opts DISABLE;\nGO\n\
			 ALTER TABLE dbo.Opts SET (LOCK_ESCALATION = AUTO);\nGO\n\
			 CREATE TABLE dbo.Parted (Id int NOT NULL, Notes nvarchar(max) NULL) ON PS (Id);\nGO\n\
			 CREATE TABLE dbo.WasLob (Id int NOT NULL, Gone nvarchar(max) NULL);\nGO\n\
			 ALTER TABLE dbo.WasLob DROP COLUMN Gone;\nGO\n\
			 CREATE TABLE dbo.Price (Id int NOT NULL CONSTRAINT PK_Price PRIMARY KEY, Amount money NULL,\n\
			 \tValidFrom datetime2(3) GENERATED ALWAYS AS ROW START HIDDEN NOT NULL,\n\
			 \tValidTo datetime2(3) GENERATED ALWAYS AS ROW END NOT NULL, PERIOD FOR SYSTEM_TIME (ValidFrom, ValidTo))\n\
			 \tWITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = dbo.PriceBefore, HISTORY_RETENTION_PERIOD = 3 WEEKS));\nGO\n\
			 CREATE TABLE dbo.Special (Id int NOT NULL, Doc xml(DOCUMENT dbo.Notes) NULL, Part xml(dbo.Notes) NULL,\n\
			 \tA int SPARSE NULL, B int SPARSE NULL, Rest xml COLUMN_SET FOR ALL_SPARSE_COLUMNS,\n\
			 \tSsn char(11) COLLATE Latin1_General_BIN2 ENCRYPTED WITH (COLUMN_ENCRYPTION_KEY = CEK, ENCRYPTION_TYPE =\n\
			 \tDETERMINISTIC, ALGORITHM = 'AEAD_AES_256_CBC_HMAC_SHA_256') NULL);\nGO\n\
			 CREATE USER SsmwPeek WITHOUT LOGIN;\nGO\nGRANT SELECT ON dbo.Opts TO SsmwPeek;\nGO\nUSE [master];"
		),
	)
	.await;
	let mut failures = Vec::new();
	for name in ["Masked", "Opts", "Parted", "WasLob", "PriceBefore", "Price", "Special"] {
		let def = MssqlBrowser
			.table_definition(&mut *s, &table(&src, name))
			.await
			.expect("definition")
			.expect("exists");
		let script = ssmw_scripting::table::create_table(&def).expect("script");
		let mut created = run_script_lenient(&mut s, &format!("USE [{dst}];\nGO\n{script}USE [master];")).await;
		if created.is_empty() {
			let again = MssqlBrowser
				.table_definition(&mut *s, &table(&dst, name))
				.await
				.expect("definition")
				.expect("created");
			let again = ssmw_scripting::table::create_table(&again).expect("script");
			if again != script {
				created.push(format!("{name} scripts back differently:\n{script}\n---\n{again}"));
			}
		}
		failures.extend(created.into_iter().map(|e| format!("{name}: {e}")));
	}
	// A login that may only read the table gets a refusal, not a script with holes.
	let mut sink = VecSink::default();
	s.execute(
		&format!("USE [{src}]; EXECUTE AS USER = N'SsmwPeek';"),
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("impersonate");
	let peek = MssqlBrowser.table_definition(&mut *s, &table(&src, "Opts")).await;
	run_script(&mut s, "REVERT;\nGO\nUSE [master];").await;
	run_script(&mut s, &format!("DROP DATABASE [{src}];\nGO\nDROP DATABASE [{dst}];")).await;
	s.close().await;
	assert_eq!(failures, Vec::<String>::new());
	let peek = peek.expect("read").expect("visible with SELECT");
	assert_eq!(peek.unsupported.as_deref(), Some("tables you lack VIEW DEFINITION on"));
}

/// Asked for on its own (`SSMW_TEST_MEMORY_OPTIMIZED=1`): SQL Server compiles these tables to machine code, which now and
/// then stops the whole server where it runs emulated (its container on Apple silicon).
#[tokio::test]
async fn memory_optimized_tables_and_types_round_trip() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::ObjectBrowser;
	use ssmw_domain::metadata::ScriptAction;
	use ssmw_domain::objects::{ObjectKind, ObjectRef};
	if std::env::var_os("SSMW_TEST_MEMORY_OPTIMIZED").is_none() {
		eprintln!("skipped: SSMW_TEST_MEMORY_OPTIMIZED not set");
		return;
	}
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwMemory{stamp}");
	let node = |kind: ObjectKind, name: &str| ObjectRef {
		kind,
		database: Some(db.clone()),
		schema: Some("dbo".to_owned()),
		name: Some(name.to_owned()),
		..ObjectRef::server()
	};
	// Without data: SQL Server's own files for tables that keep it don't work in every container.
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\nALTER DATABASE [{db}] ADD FILEGROUP Mem CONTAINS MEMORY_OPTIMIZED_DATA;\nGO\n\
			 ALTER DATABASE [{db}] ADD FILE (NAME = N'Mem', FILENAME = N'/var/opt/mssql/data/{db}_mem') TO FILEGROUP Mem;\n\
			 GO\nUSE [{db}];\nGO\n\
			 CREATE TABLE dbo.Kind (Id int NOT NULL CONSTRAINT PK_Kind PRIMARY KEY NONCLUSTERED HASH WITH (BUCKET_COUNT = 64))\n\
			 \tWITH (MEMORY_OPTIMIZED = ON, DURABILITY = SCHEMA_ONLY);\nGO\n\
			 CREATE TABLE dbo.Cache (Id int IDENTITY(1, 1) NOT NULL CONSTRAINT PK_Cache PRIMARY KEY NONCLUSTERED, KindId int\n\
			 \tNOT NULL CONSTRAINT FK_Kind REFERENCES dbo.Kind (Id), Name nvarchar(20) NOT NULL CONSTRAINT DF_Name DEFAULT N'x'\n\
			 \tCONSTRAINT CK_Name CHECK (Name <> N''), CONSTRAINT UQ_Name UNIQUE NONCLUSTERED HASH (Name, KindId) WITH\n\
			 \t(BUCKET_COUNT = 128), INDEX IX_Kind NONCLUSTERED (KindId DESC)) WITH (MEMORY_OPTIMIZED = ON, DURABILITY =\n\
			 \tSCHEMA_ONLY);\nGO\n\
			 CREATE TYPE dbo.Ids AS TABLE (Id int NOT NULL, Name nvarchar(20) NULL, PRIMARY KEY NONCLUSTERED HASH (Id) WITH\n\
			 \t(BUCKET_COUNT = 256), INDEX [by name] NONCLUSTERED (Name)) WITH (MEMORY_OPTIMIZED = ON);\nGO\nUSE [master];"
		),
	)
	.await;
	let mut scripts = Vec::new();
	for name in ["Kind", "Cache"] {
		let def = MssqlBrowser
			.table_definition(&mut *s, &node(ObjectKind::Table, name))
			.await
			.expect("definition")
			.expect("exists");
		scripts.push(ssmw_scripting::table::create_table(&def).expect("script"));
	}
	run_script(
		&mut s,
		&format!(
			"USE [{db}];\nGO\nDROP TABLE dbo.Cache;\nDROP TABLE dbo.Kind;\nGO\n{}{}",
			scripts[0], scripts[1]
		),
	)
	.await;
	parts_round_trip(&mut s, &node(ObjectKind::Table, "Cache")).await;
	let def = MssqlBrowser
		.table_definition(&mut *s, &node(ObjectKind::Table, "Cache"))
		.await
		.expect("definition")
		.expect("created");
	let again = ssmw_scripting::table::create_table(&def).expect("script");
	let ids = node(ObjectKind::Type, "Ids");
	let mut types = Vec::new();
	for _ in 0..2 {
		let facts = MssqlBrowser
			.script_facts(&mut *s, &ids)
			.await
			.expect("facts")
			.expect("found");
		let script = ssmw_scripting::object::script_object(&facts, ScriptAction::DropAndCreate, Some(&db)).expect("script");
		run_script(&mut s, &script).await;
		types.push(script);
	}
	run_script(&mut s, &format!("USE [master];\nGO\nDROP DATABASE [{db}];")).await;
	s.close().await;
	assert_eq!(scripts[1], again);
	assert!(
		again.contains("CONSTRAINT [UQ_Name] UNIQUE NONCLUSTERED HASH ([Name], [KindId]) WITH (BUCKET_COUNT = 128)")
			&& again.contains(") WITH (MEMORY_OPTIMIZED = ON, DURABILITY = SCHEMA_ONLY);"),
		"{again}"
	);
	assert_eq!(types[0], types[1]);
	assert!(
		types[0].contains("\tPRIMARY KEY NONCLUSTERED HASH ([Id]) WITH (BUCKET_COUNT = 256),")
			&& types[0].contains("\n) WITH (MEMORY_OPTIMIZED = ON);"),
		"{}",
		types[0]
	);
}

/// Runs a script batch by batch and returns SQL Server's error messages instead of failing.
async fn run_script_lenient(s: &mut Box<dyn SqlSession>, script: &str) -> Vec<String> {
	let mut errors = Vec::new();
	for batch in ssmw_tsql::split_batches(script, &ssmw_tsql::SplitOptions::default()).expect("split") {
		let mut sink = VecSink::default();
		let _ = s.execute(&batch.text, 10, &CancellationToken::new(), &mut sink).await;
		for e in &sink.0 {
			if let QueryEvent::Message(m) = e
				&& m.class > 10
			{
				errors.push(m.text.clone());
			}
		}
	}
	errors
}

#[tokio::test]
async fn execution_plans_arrive_parsed() {
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let mut plans = Vec::new();
	for batch in [
		"SET SHOWPLAN_XML ON;",
		"SELECT o.name, COUNT(*) FROM sys.objects AS o JOIN sys.columns AS c ON c.object_id = o.object_id GROUP BY o.name;",
		"SET SHOWPLAN_XML OFF;",
		"SET STATISTICS XML ON;",
		"SELECT TOP (5) name FROM sys.objects ORDER BY name;",
		"SET STATISTICS XML OFF;",
	] {
		let mut sink = VecSink::default();
		s.execute(batch, 100, &CancellationToken::new(), &mut sink)
			.await
			.expect("execute");
		for e in sink.0 {
			if let QueryEvent::Plan(p) = e {
				plans.push(*p);
			}
		}
	}
	s.close().await;
	assert_eq!(plans.len(), 2, "one estimated, one actual");
	assert!(!plans[0].actual && plans[1].actual);
	let estimated = plans[0]
		.statements
		.iter()
		.find(|st| st.root.is_some())
		.expect("statement with a plan");
	assert!(estimated.text.contains("GROUP BY"));
	let actual = plans[1].statements[0].root.as_ref().expect("root");
	assert!(actual.actual_rows.is_some(), "run-time counters");
}

async fn spid(s: &mut Box<dyn SqlSession>) -> i32 {
	let mut sink = VecSink::default();
	s.execute("SELECT @@SPID;", 10, &CancellationToken::new(), &mut sink)
		.await
		.expect("spid");
	match rows(&sink.0)[0][0] {
		Value::Int(n) => i32::try_from(n).expect("spid"),
		ref other => panic!("{other:?}"),
	}
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one blocking scenario, checked from every side")]
async fn activity_shows_blocking_and_kills_the_head_blocker() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::ServerDiagnostics;
	use ssmw_domain::activity::KillOutcome;
	let _databases = support::turn(support::Turn::ReadsDatabases).await;
	let (server, password) = require_server!();
	let mut monitor = window(&server, &password).await;
	let mut holder = window(&server, &password).await;
	let mut blocked = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let table = format!("##SsmwBlock{stamp}");
	run_script(
		&mut holder,
		&format!("CREATE TABLE {table} (x int); INSERT {table} VALUES (1);"),
	)
	.await;
	let (holder_id, blocked_id) = (spid(&mut holder).await, spid(&mut blocked).await);
	run_script(&mut holder, &format!("BEGIN TRANSACTION; UPDATE {table} SET x = 2;")).await;
	let select = format!("SELECT x FROM {table};");
	let waiter = tokio::spawn(async move {
		let mut sink = VecSink::default();
		let result = blocked.execute(&select, 10, &CancellationToken::new(), &mut sink).await;
		(blocked, result.is_ok(), rows(&sink.0))
	});
	// Wait until the second session shows as blocked by the first.
	let started = Instant::now();
	let processes = loop {
		let now = MssqlBrowser.processes(&mut *monitor).await.expect("processes");
		if now
			.processes
			.iter()
			.any(|p| p.session_id == blocked_id && p.blocked_by == holder_id)
		{
			break now;
		}
		assert!(started.elapsed() < Duration::from_secs(20), "never saw the block");
		tokio::time::sleep(Duration::from_millis(200)).await;
	};
	assert!(processes.can_view_all && processes.can_kill);
	let head = processes
		.processes
		.iter()
		.find(|p| p.session_id == holder_id)
		.expect("holder listed");
	assert!(head.head_blocker && head.open_transactions == 1, "{head:?}");
	// Idle, holding the lock: its last batch says why.
	assert!(
		head.statement_is_last && head.statement.as_deref().is_some_and(|t| t.contains("UPDATE")),
		"{head:?}"
	);
	let waiting = processes
		.processes
		.iter()
		.find(|p| p.session_id == blocked_id)
		.expect("blocked listed");
	assert!(
		waiting.wait_type.as_deref().is_some_and(|w| w.starts_with("LCK_")),
		"{waiting:?}"
	);
	assert!(
		waiting.statement.as_deref().is_some_and(|t| t.contains("SELECT x")),
		"{waiting:?}"
	);
	assert!(waiting.wait_resource.is_some(), "{waiting:?}");
	// What the running request has cost so far; the idle holder runs nothing.
	let cost = waiting.request.as_ref().expect("a running request");
	assert!(!cost.started.is_empty() && cost.elapsed_ms >= 0, "{cost:?}");
	assert!(head.request.is_none(), "{head:?}");
	// The locks: the holder's exclusive row lock on the table, and the reader waiting for it, listed first.
	let locks = MssqlBrowser.locks(&mut *monitor).await.expect("locks");
	assert!(locks.visible && !locks.truncated);
	let table_name = table.trim_start_matches('#');
	let on_table = |l: &&ssmw_domain::activity::Lock| l.object.as_deref().is_some_and(|o| o.ends_with(table_name));
	let first = locks.locks.first().expect("some locks");
	assert!(first.waiting(), "{first:?}");
	assert!(
		locks
			.locks
			.iter()
			.filter(on_table)
			.any(|l| l.session_id == holder_id && l.mode == "X" && !l.waiting() && l.database == "tempdb"),
		"{:?}",
		locks.locks
	);
	assert!(
		locks
			.locks
			.iter()
			.filter(on_table)
			.any(|l| l.session_id == blocked_id && l.waiting() && l.resource.is_some() && l.blocked_by == Some(holder_id)),
		"{:?}",
		locks.locks
	);
	// DDL in an open transaction (Sch-M on the table) doesn't stop the list nor its names; key locks name their
	// index; application locks keep their resources apart.
	let mut ddl = window(&server, &password).await;
	let altered = format!("##SsmwAlter{stamp}");
	run_script(
		&mut ddl,
		&format!(
			"CREATE TABLE {altered} (id int CONSTRAINT PK_SsmwAlter{stamp} PRIMARY KEY);
			BEGIN TRANSACTION;
			INSERT {altered} (id) VALUES (1);
			ALTER TABLE {altered} ADD note int NULL;
			EXEC sp_getapplock N'ssmw_a', N'Exclusive';
			EXEC sp_getapplock N'ssmw_b', N'Exclusive';"
		),
	)
	.await;
	let ddl_id = spid(&mut ddl).await;
	let locks = MssqlBrowser.locks(&mut *monitor).await.expect("locks behind DDL");
	let mine = |l: &&ssmw_domain::activity::Lock| l.session_id == ddl_id;
	let altered_name = altered.trim_start_matches('#');
	assert!(
		locks.locks.iter().filter(mine).any(|l| l.mode == "Sch-M"
			&& l.resource_type == "OBJECT"
			&& l.object.as_deref().is_some_and(|o| o.ends_with(altered_name))),
		"{:?}",
		locks.locks
	);
	assert!(
		locks
			.locks
			.iter()
			.filter(mine)
			.any(|l| l.resource_type == "KEY" && l.index.as_deref() == Some(format!("PK_SsmwAlter{stamp}").as_str())),
		"{:?}",
		locks.locks
	);
	let applocks = locks
		.locks
		.iter()
		.filter(mine)
		.filter(|l| l.resource_type == "APPLICATION")
		.count();
	assert_eq!(applocks, 2, "{:?}", locks.locks);
	ddl.close().await;
	// The blocked query's live plan (lightweight profiling is on by default from 2019).
	let live = MssqlBrowser
		.live_plan(&mut *monitor, blocked_id)
		.await
		.expect("live plan");
	if server_major(&mut monitor).await >= 15 {
		let live = live.expect("a live plan");
		assert!(live.statements.iter().any(|st| st.root.is_some()), "{live:?}");
	}
	// A stale login time never kills; the right one does, and the blocked query goes on.
	assert_eq!(
		MssqlBrowser
			.kill_session(&mut *monitor, holder_id, "2000-01-01 00:00:00.000")
			.await
			.expect("kill"),
		KillOutcome::Gone
	);
	assert_eq!(
		MssqlBrowser
			.kill_session(&mut *monitor, holder_id, &head.login_time)
			.await
			.expect("kill"),
		KillOutcome::Killed
	);
	let (blocked, ok, got) = tokio::time::timeout(Duration::from_secs(20), waiter)
		.await
		.expect("unblocked")
		.expect("task");
	assert!(ok);
	assert_eq!(got, vec![vec![Value::Int(1)]], "the update was rolled back");
	// The ## table went with the killed session that created it.
	blocked.close().await;
	monitor.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn query_store_top_queries_plans_and_forcing() {
	use ssmw_adapter_mssql::MssqlBrowser;
	use ssmw_application::ports::ServerDiagnostics;
	use ssmw_domain::querystore::{Metric, Report, StoredQuery};
	let (server, password) = require_server!();
	let mut s = window(&server, &password).await;
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwQs{stamp}");
	run_script(
		&mut s,
		&format!(
			"CREATE DATABASE [{db}];\nGO\n\
			 ALTER DATABASE [{db}] SET QUERY_STORE = ON (OPERATION_MODE = READ_WRITE, QUERY_CAPTURE_MODE = ALL);\nGO\n\
			 USE [{db}];\nGO\nCREATE TABLE dbo.T (Id int PRIMARY KEY, V int);\n\
			 INSERT dbo.T SELECT TOP (500) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)), 1 FROM sys.all_objects;"
		),
	)
	.await;
	// Query Store starts asynchronously after SET QUERY_STORE = ON: run the marker query until it has been recorded.
	let started = Instant::now();
	let top = loop {
		for _ in 0..5 {
			run_script(
				&mut s,
				&format!("SELECT COUNT(*) AS ssmw_marker FROM [{db}].dbo.T WHERE V = 1;"),
			)
			.await;
		}
		let top = MssqlBrowser
			.top_queries(&mut *s, &db, Report::Top, Metric::Duration, 24)
			.await
			.expect("top");
		let recorded = |q: &StoredQuery| q.text.contains("ssmw_marker") && q.executions >= 5 && q.plans >= 1;
		if top.queries.iter().any(recorded) || started.elapsed() > Duration::from_secs(30) {
			break top;
		}
		tokio::time::sleep(Duration::from_millis(500)).await;
	};
	run_script(&mut s, "USE [master];").await;
	let marker = top.queries.iter().find(|q| q.text.contains("ssmw_marker")).cloned();
	let (mut plans, mut forced) = (Vec::new(), Vec::new());
	let mut forcing = Ok(());
	let (mut with_forced, mut tracked) = (None, None);
	// No history before the window in a new database: nothing regressed, and no error.
	let regressed = MssqlBrowser
		.top_queries(&mut *s, &db, Report::Regressed, Metric::Cpu, 1)
		.await;
	// Wait statistics (2017+): the categories, and the queries of the biggest one.
	let waits = MssqlBrowser
		.top_queries(&mut *s, &db, Report::Waits { category: None }, Metric::Duration, 24)
		.await
		.expect("waits");
	let biggest = waits.waits.as_ref().and_then(|w| w.first()).map(|w| w.category);
	let waiting = match biggest {
		Some(category) => Some(
			MssqlBrowser
				.top_queries(
					&mut *s,
					&db,
					Report::Waits {
						category: Some(category),
					},
					Metric::Duration,
					24,
				)
				.await
				.expect("waiting queries"),
		),
		None => None,
	};
	let major = server_major(&mut s).await;
	if let Some(q) = &marker {
		// Query Store lists a plan a moment before its XML is there, or whole.
		for _ in 0..50 {
			plans = MssqlBrowser
				.query_plans(&mut *s, &db, q.query_id, 24)
				.await
				.expect("plans");
			if plans
				.first()
				.and_then(|p| p.plan.as_ref())
				.is_some_and(|p| !p.statements.is_empty())
			{
				break;
			}
			tokio::time::sleep(Duration::from_millis(200)).await;
		}
		if let Some(first) = plans.first() {
			forcing = MssqlBrowser
				.force_plan(&mut *s, &db, q.query_id, first.plan_id, true)
				.await;
			forced = MssqlBrowser
				.query_plans(&mut *s, &db, q.query_id, 24)
				.await
				.expect("plans");
			// From inside the database (no hop): @query_id arrives as an untyped NULL.
			run_script(&mut s, &format!("USE [{db}];")).await;
			with_forced = Some(
				MssqlBrowser
					.top_queries(&mut *s, &db, Report::Forced, Metric::Duration, 24)
					.await
					.expect("forced"),
			);
			run_script(&mut s, "USE [master];").await;
			tracked = Some(
				MssqlBrowser
					.top_queries(
						&mut *s,
						&db,
						Report::Tracked { query_id: q.query_id },
						Metric::Reads,
						24,
					)
					.await
					.expect("tracked"),
			);
			let _ = MssqlBrowser
				.force_plan(&mut *s, &db, q.query_id, first.plan_id, false)
				.await;
		}
	}
	run_script(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
	assert_eq!(top.state.state, "READ_WRITE");
	let q = marker.unwrap_or_else(|| {
		panic!(
			"marker query in {:?}",
			top.queries.iter().map(|q| &q.text).collect::<Vec<_>>()
		)
	});
	assert!(q.executions >= 5 && q.plans >= 1, "{q:?}");
	let first = plans.first().expect("a plan");
	assert!(
		first.plan.as_ref().is_some_and(|p| !p.statements.is_empty()),
		"plan XML parsed: {first:?}"
	);
	forcing.expect("force");
	assert!(forced.iter().any(|p| p.plan_id == first.plan_id && p.forced));
	let with_forced = with_forced.expect("forced report");
	assert_eq!(
		with_forced
			.queries
			.iter()
			.map(|f| (f.query_id, f.forced_plan))
			.collect::<Vec<_>>(),
		[(q.query_id, Some(first.plan_id))]
	);
	let tracked = tracked.expect("tracked report");
	assert!(
		tracked.queries.len() == 1 && tracked.queries[0].query_id == q.query_id && tracked.queries[0].executions >= 5,
		"{tracked:?}"
	);
	let regressed = regressed.expect("regressed");
	assert!(regressed.queries.is_empty(), "{regressed:?}");
	assert_eq!(waits.waits.is_some(), major >= 14, "{waits:?}");
	assert!(waits.queries.is_empty(), "no category chosen: {waits:?}");
	if let (Some(list), Some(waiting)) = (&waits.waits, &waiting) {
		assert!(
			list
				.iter()
				.all(|w| w.total_ms > 0.0 && w.queries > 0 && !w.name.is_empty()),
			"{list:?}"
		);
		assert!(
			!waiting.queries.is_empty() && waiting.queries.iter().all(|q| q.total > 0.0),
			"{waiting:?}"
		);
		// The report's own statements can add a category between the two reads.
		let again = waiting.waits.as_ref().expect("categories again");
		assert!(
			list.iter().all(|w| again.iter().any(|a| a.category == w.category)),
			"{again:?}"
		);
		assert!(waits.capturing_waits, "Query Store captures waits by default");
	}
}

async fn server_major(s: &mut Box<dyn SqlSession>) -> i64 {
	let mut sink = VecSink::default();
	s.execute(
		"SELECT CAST(SERVERPROPERTY('ProductMajorVersion') AS int);",
		10,
		&CancellationToken::new(),
		&mut sink,
	)
	.await
	.expect("version");
	match rows(&sink.0)[0][0] {
		Value::Int(n) => n,
		ref other => panic!("{other:?}"),
	}
}
