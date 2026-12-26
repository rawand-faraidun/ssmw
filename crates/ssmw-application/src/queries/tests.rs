use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicU32};

use async_trait::async_trait;
use ssmw_domain::connection::ConnectionOptions;
use ssmw_domain::identity::{Role, User, Username};
use ssmw_domain::query::{Column, RowBatch, Value};
use ssmw_domain::server::{Engine, ServerInfo};
use ssmw_domain::{Id, RegistrationId, ServerAddress, UserId};
use tokio::sync::Notify;

use super::*;
use crate::ports::{BatchOutcome, QueryHistory, Rows, ServerSession, SqlCredential, SqlParam, StoredHistory};
use crate::testing::{FakeVault, SeqIds, TestClock};

/// What scripted sessions share with the test.
#[derive(Default)]
struct Script {
	executed: StdMutex<Vec<String>>,
	/// The row limit each batch was run with.
	max_rows: StdMutex<Vec<u64>>,
	opened: StdMutex<Vec<Option<String>>>,
	killed: Notify,
	kills: AtomicU32,
	/// `open_transactions` can't tell (as under `SET NOEXEC ON`).
	transactions_unknown: AtomicBool,
}

/// Behaves according to the batch text: `rows`, `fail`, `wait` (until cancelled), `stuck` (until killed), `break`.
struct ScriptedSession {
	script: Arc<Script>,
	broken: Arc<AtomicBool>,
	database: String,
}

#[async_trait]
impl SqlSession for ScriptedSession {
	async fn query(&mut self, _sql: &str, _params: &[(&str, SqlParam)], _max_rows: usize) -> Result<Vec<Rows>> {
		Ok(Vec::new())
	}

	async fn server_info(&mut self) -> Result<ServerInfo> {
		Ok(info())
	}

	async fn execute(
		&mut self,
		sql: &str,
		max_rows: u64,
		cancel: &CancellationToken,
		sink: &mut dyn QuerySink,
	) -> Result<BatchOutcome> {
		self.script.executed.lock().expect("lock").push(sql.to_owned());
		self.script.max_rows.lock().expect("lock").push(max_rows);
		match sql {
			"rows" => {
				sink
					.send(QueryEvent::ResultSet {
						columns: vec![Column::untyped("a", false)],
					})
					.await;
				let mut batch = RowBatch::new(1);
				batch.push(&[Value::Int(1)]);
				sink.send(QueryEvent::Rows(batch)).await;
				sink
					.send(QueryEvent::ResultEnd {
						rows: 1,
						truncated: false,
						counted: true,
					})
					.await;
				Ok(BatchOutcome::default())
			}
			"fail" => {
				let mut m = ServerMessage::note("Divide by zero error encountered.");
				m.class = 16;
				m.number = 8134;
				sink.send(QueryEvent::Message(m)).await;
				Ok(BatchOutcome { errors: 1 })
			}
			"wait" => {
				cancel.cancelled().await;
				Err(Error::Cancelled)
			}
			"stuck" => {
				self.script.killed.notified().await;
				Err(Error::Cancelled)
			}
			"break" => {
				self.broken.store(true, Ordering::SeqCst);
				Err(Error::Connection("connection reset by peer".into()))
			}
			"use other" | "USE [other];" => {
				self.database = "other".into();
				Ok(BatchOutcome::default())
			}
			"USE [missing];" => {
				let mut m = ServerMessage::note("Database 'missing' does not exist.");
				m.class = 16;
				m.number = 911;
				sink.send(QueryEvent::Message(m)).await;
				Ok(BatchOutcome { errors: 1 })
			}
			_ => Ok(BatchOutcome::default()),
		}
	}

	async fn prepare_query_window(&mut self) -> Result<ServerSession> {
		Ok(ServerSession {
			spid: 57,
			login_time: "2026-11-06 10:00:00.000".into(),
		})
	}

	async fn open_transactions(&mut self) -> Result<Option<u32>> {
		Ok((!self.script.transactions_unknown.load(Ordering::SeqCst)).then_some(0))
	}

	async fn kill(&mut self, target: &ServerSession) -> Result<bool> {
		assert_eq!(target.spid, 57);
		assert_eq!(target.login_time, "2026-11-06 10:00:00.000");
		self.script.kills.fetch_add(1, Ordering::SeqCst);
		self.script.killed.notify_waiters();
		Ok(true)
	}

	fn database(&self) -> String {
		self.database.clone()
	}

	fn is_broken(&self) -> bool {
		self.broken.load(Ordering::SeqCst)
	}

	async fn close(self: Box<Self>) {}
}

#[derive(Default)]
struct MemHistory(StdMutex<Vec<(UserId, StoredHistory)>>);

#[async_trait]
impl QueryHistory for MemHistory {
	async fn record(&self, user: UserId, entry: &StoredHistory) -> Result<()> {
		self.0.lock().expect("lock").push((user, entry.clone()));
		Ok(())
	}

	async fn all(&self, user: UserId) -> Result<Vec<StoredHistory>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.rev()
				.filter(|(u, _)| *u == user)
				.map(|(_, e)| e.clone())
				.collect(),
		)
	}

	async fn get(&self, user: UserId, id: Id) -> Result<Option<StoredHistory>> {
		Ok(
			self
				.0
				.lock()
				.expect("lock")
				.iter()
				.find(|(u, e)| *u == user && e.id == id)
				.map(|(_, e)| e.clone()),
		)
	}

	async fn clear(&self, user: UserId) -> Result<()> {
		self.0.lock().expect("lock").retain(|(u, _)| *u != user);
		Ok(())
	}

	async fn purge(&self) -> Result<()> {
		self.0.lock().expect("lock").clear();
		Ok(())
	}
}

struct ScriptFactory(Arc<Script>);

#[async_trait]
impl SqlSessionFactory for ScriptFactory {
	async fn open(&self, request: ConnectRequest) -> Result<Box<dyn SqlSession>> {
		self.0.opened.lock().expect("lock").push(request.database.clone());
		Ok(Box::new(ScriptedSession {
			script: Arc::clone(&self.0),
			broken: Arc::default(),
			database: request.database.unwrap_or_else(|| "master".into()),
		}))
	}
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

impl VecSink {
	fn messages(&self) -> Vec<&str> {
		self
			.0
			.iter()
			.filter_map(|e| match e {
				QueryEvent::Message(m) => Some(m.text.as_str()),
				_ => None,
			})
			.collect()
	}
}

fn info() -> ServerInfo {
	ServerInfo {
		server_name: "fake".into(),
		product_version: "17.0.1.0".into(),
		major_version: 17,
		edition: "Developer".into(),
		engine: Engine::SqlServer,
		product_level: "RTM".into(),
		host_platform: "Linux".into(),
		login: "sa".into(),
	}
}

fn batch(text: &str) -> ExecBatch {
	ExecBatch {
		text: text.into(),
		start_line: 0,
		repeat: 1,
		stop_on_error: false,
		always: false,
	}
}

struct H {
	script: Arc<Script>,
	history: Arc<MemHistory>,
	service: QueryService,
	workspace: Workspace,
	connection: ConnectionId,
}

async fn harness() -> H {
	harness_as(Role::Operator).await
}

async fn harness_as(role: Role) -> H {
	let script = Arc::new(Script::default());
	let history = Arc::new(MemHistory::default());
	let factory = Arc::new(ScriptFactory(Arc::clone(&script)));
	let workspace = Workspace::new(User {
		id: UserId(Id::from_u128(1)),
		username: Username::new("u1").expect("u"),
		display_name: "U".into(),
		role,
		disabled: false,
	});
	let request = ConnectRequest {
		address: ServerAddress::parse("sql01").expect("address"),
		options: ConnectionOptions::default(),
		credential: SqlCredential::SqlServer {
			user: "sa".into(),
			password: "pw".into(),
		},
		database: Some("SsmwFixtures".into()),
	};
	let explorer = factory.open(request.clone()).await.expect("explorer");
	script.opened.lock().expect("lock").clear();
	let conn = workspace
		.add(
			RegistrationId(Id::from_u128(9)),
			info(),
			explorer,
			request,
			factory.clone(),
		)
		.await
		.expect("add");
	H {
		service: QueryService::new(
			factory,
			QueryDeps {
				history: Arc::clone(&history) as Arc<dyn QueryHistory>,
				vault: Arc::new(FakeVault),
				clock: Arc::new(TestClock(std::sync::atomic::AtomicI64::new(1_000))),
				ids: Arc::new(SeqIds::default()),
			},
		)
		.with_kill_after(Duration::from_millis(20)),
		history,
		script,
		workspace,
		connection: conn.id,
	}
}

impl H {
	async fn open(&self) -> Opened {
		self
			.service
			.open(&self.workspace, self.connection, None)
			.await
			.expect("open")
	}

	async fn run(&self, id: QueryId, batches: &[ExecBatch], cancel: &CancellationToken) -> (ExecSummary, VecSink) {
		let mut sink = VecSink::default();
		let summary = self
			.service
			.execute(&self.workspace, id, batches, 1000, cancel, &mut sink)
			.await
			.expect("execute");
		(summary, sink)
	}

	fn executed(&self) -> Vec<String> {
		self.script.executed.lock().expect("lock").clone()
	}
}

#[tokio::test]
async fn opens_its_own_connection_in_the_chosen_database() {
	let h = harness().await;
	let opened = h.open().await;
	assert_eq!(opened.database, "SsmwFixtures");
	assert_eq!(opened.spid, 57);
	let other = h
		.service
		.open(&h.workspace, h.connection, Some("tempdb".into()))
		.await
		.expect("open");
	assert_eq!(other.database, "tempdb");
	assert_ne!(opened.id, other.id);
	assert_eq!(
		*h.script.opened.lock().expect("lock"),
		vec![Some("SsmwFixtures".to_owned()), Some("tempdb".to_owned())]
	);
	h.service.close(&h.workspace, other.id).await.expect("close");
	assert!(matches!(
		h.service.close(&h.workspace, other.id).await,
		Err(Error::NotFound)
	));
}

#[tokio::test]
async fn runs_batches_in_order_repeating_go_n_and_continuing_after_errors() {
	let h = harness().await;
	let id = h.open().await.id;
	let mut twice = batch("rows");
	twice.repeat = 2;
	let (summary, sink) = h
		.run(
			id,
			&[twice, batch("fail"), batch("use other")],
			&CancellationToken::new(),
		)
		.await;
	assert_eq!(h.executed(), vec!["rows", "rows", "fail", "use other"]);
	assert_eq!(summary.errors, 1);
	assert!(!summary.cancelled);
	assert_eq!(summary.database, "other");
	assert_eq!(summary.open_transactions, Some(0));
	let starts: Vec<_> = sink
		.0
		.iter()
		.filter_map(|e| match e {
			QueryEvent::BatchStarted { batch, iteration } => Some((*batch, *iteration)),
			_ => None,
		})
		.collect();
	assert_eq!(starts, vec![(0, 0), (0, 1), (1, 0), (2, 0)]);
	assert!(matches!(
		sink.0.last(),
		Some(QueryEvent::BatchFinished { batch: 2, .. })
	));
}

#[tokio::test]
async fn on_error_exit_stops_the_script() {
	let h = harness().await;
	let id = h.open().await.id;
	let mut fail = batch("fail");
	fail.stop_on_error = true;
	let (summary, _) = h.run(id, &[fail, batch("rows")], &CancellationToken::new()).await;
	assert_eq!(h.executed(), vec!["fail"]);
	assert_eq!(summary.errors, 1);
}

#[tokio::test]
async fn always_batches_run_however_the_script_ended() {
	let h = harness().await;
	let id = h.open().await.id;
	let mut fail = batch("fail");
	fail.stop_on_error = true;
	let mut reset = batch("rows");
	reset.always = true;
	let (_, sink) = h
		.run(id, &[fail, batch("wait"), reset], &CancellationToken::new())
		.await;
	assert_eq!(h.executed(), vec!["fail", "rows"], "the reset ran after the stop");
	assert!(
		!sink.0.iter().any(|e| matches!(e, QueryEvent::ResultSet { .. })),
		"its results are not shown"
	);
}

#[tokio::test]
async fn cancelling_stops_after_the_running_batch() {
	let h = harness().await;
	let id = h.open().await.id;
	let cancel = CancellationToken::new();
	let trigger = cancel.clone();
	tokio::spawn(async move {
		tokio::time::sleep(Duration::from_millis(5)).await;
		trigger.cancel();
	});
	let (summary, sink) = h.run(id, &[batch("wait"), batch("rows")], &cancel).await;
	assert!(summary.cancelled);
	assert_eq!(h.executed(), vec!["wait"]);
	assert_eq!(sink.messages(), vec!["Query was cancelled by user."]);
	assert_eq!(h.script.kills.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_query_that_ignores_cancel_is_killed_from_the_explorer_connection() {
	let h = harness().await;
	let id = h.open().await.id;
	let cancel = CancellationToken::new();
	cancel.cancel();
	// Already cancelled before the first batch: nothing runs.
	let (summary, _) = h.run(id, &[batch("rows")], &cancel).await;
	assert!(summary.cancelled);
	assert_eq!(h.executed(), Vec::<String>::new());

	let cancel = CancellationToken::new();
	let trigger = cancel.clone();
	tokio::spawn(async move {
		tokio::time::sleep(Duration::from_millis(5)).await;
		trigger.cancel();
	});
	let (summary, _) = h.run(id, &[batch("stuck")], &cancel).await;
	assert!(summary.cancelled);
	assert_eq!(h.script.kills.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_administrators_limits_apply_to_every_window() {
	let mut h = harness().await;
	h.service = h.service.clone().with_limits(QueryLimits {
		max_rows: 500,
		timeout: Some(Duration::from_millis(30)),
	});
	let id = h.open().await.id;
	// The window asks for 1000 rows (see `H::run`): it gets the administrator's 500.
	let (summary, _) = h.run(id, &[batch("rows")], &CancellationToken::new()).await;
	assert!(!summary.cancelled);
	assert_eq!(*h.script.max_rows.lock().expect("lock"), [500]);
	// A script that runs too long is stopped like a cancel, and the window is told why.
	let (summary, sink) = h.run(id, &[batch("wait")], &CancellationToken::new()).await;
	assert!(summary.cancelled);
	let messages = sink.messages();
	assert!(
		messages.iter().any(|m| m.contains("SSMW_QUERY_TIMEOUT")),
		"{messages:?}"
	);
	// A cancel by the user is not reported as the time limit.
	let cancel = CancellationToken::new();
	cancel.cancel();
	let (summary, sink) = h.run(id, &[batch("wait")], &cancel).await;
	assert!(summary.cancelled);
	assert!(!sink.messages().iter().any(|m| m.contains("SSMW_QUERY_TIMEOUT")));
}

#[tokio::test]
async fn a_broken_connection_is_reopened_on_the_next_run() {
	let h = harness().await;
	let id = h.open().await.id;
	let (summary, sink) = h
		.run(id, &[batch("break"), batch("rows")], &CancellationToken::new())
		.await;
	assert_eq!(h.executed(), vec!["break"]);
	assert_eq!(summary.errors, 1);
	assert_eq!(summary.open_transactions, None);
	assert_eq!(sink.messages(), vec!["connection reset by peer"]);

	let (summary, sink) = h.run(id, &[batch("rows")], &CancellationToken::new()).await;
	assert_eq!(summary.errors, 0);
	assert!(sink.messages()[0].starts_with("The connection was lost and has been reopened"));
	assert_eq!(h.script.opened.lock().expect("lock").len(), 2);
}

#[tokio::test]
async fn closing_the_workspace_closes_query_windows() {
	let h = harness().await;
	let id = h.open().await.id;
	h.workspace.close_all().await;
	let mut sink = VecSink::default();
	let err = h
		.service
		.execute(
			&h.workspace,
			id,
			&[batch("rows")],
			10,
			&CancellationToken::new(),
			&mut sink,
		)
		.await
		.expect_err("closed");
	assert!(matches!(err, Error::NotFound));
}

#[tokio::test]
async fn readers_run_only_statements_that_read() {
	let h = harness_as(Role::Reader).await;
	let id = h.open().await.id;
	let (summary, _) = h.run(id, &[batch("SELECT 1")], &CancellationToken::new()).await;
	assert!(!summary.cancelled);
	// Its transaction ends with the script.
	let ends = "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;";
	assert_eq!(h.executed(), vec!["SELECT 1", ends]);
	// One batch that writes: nothing of the script runs, and the message names the line.
	let mut changing = batch("SELECT 1;\nDELETE FROM dbo.t");
	changing.start_line = 9;
	let mut sink = VecSink::default();
	let err = h
		.service
		.execute(
			&h.workspace,
			id,
			&[batch("SELECT 1"), changing],
			10,
			&CancellationToken::new(),
			&mut sink,
		)
		.await
		.expect_err("refused");
	let Error::Invalid(message) = err else {
		panic!("{err:?}")
	};
	assert!(message.starts_with("line 11: `DELETE`"), "{message}");
	assert_eq!(h.executed(), vec!["SELECT 1", ends], "nothing more ran");
}

#[tokio::test]
async fn a_readers_transaction_left_open_closes_the_connection() {
	let h = harness_as(Role::Reader).await;
	let id = h.open().await.id;
	h.script.transactions_unknown.store(true, Ordering::SeqCst);
	let (summary, sink) = h.run(id, &[batch("SELECT 1")], &CancellationToken::new()).await;
	assert_eq!(summary.open_transactions, Some(0));
	assert!(
		sink.messages().iter().any(|m| m.contains("the connection was closed")),
		"{:?}",
		sink.messages()
	);
	// The next run opens a new connection.
	h.script.transactions_unknown.store(false, Ordering::SeqCst);
	let opened = h.script.opened.lock().expect("lock").len();
	h.run(id, &[batch("SELECT 1")], &CancellationToken::new()).await;
	assert_eq!(h.script.opened.lock().expect("lock").len(), opened + 1);
}

#[tokio::test]
async fn with_audit_all_scripts_and_refusals_are_recorded() {
	use crate::audit::{AuditDeps, AuditRecorder};
	use crate::testing::MemTrail;
	use ssmw_domain::audit::AuditLevel;

	let trail = Arc::new(MemTrail::default());
	let recorder = AuditRecorder::start(
		AuditDeps {
			trail: Arc::clone(&trail) as Arc<dyn crate::ports::AuditTrail>,
			vault: Arc::new(FakeVault),
			clock: Arc::new(TestClock::default()),
			ids: Arc::new(SeqIds::default()),
		},
		AuditLevel::All,
		0,
	);
	let mut h = harness_as(Role::Reader).await;
	h.service = h.service.with_audit(recorder.clone());
	let id = h.open().await.id;
	h.run(id, &[batch("SELECT 1")], &CancellationToken::new()).await;
	let mut sink = VecSink::default();
	let refused = h
		.service
		.execute(
			&h.workspace,
			id,
			&[batch("DROP TABLE dbo.t")],
			10,
			&CancellationToken::new(),
			&mut sink,
		)
		.await;
	assert!(refused.is_err());
	recorder.flush().await;
	let entries = trail.0.lock().expect("lock").clone();
	let shown: Vec<(&str, &str, bool)> = entries
		.iter()
		.map(|e| (e.user.as_str(), e.action.as_str(), e.refused))
		.collect();
	assert_eq!(shown, vec![("u1", "script run", false), ("u1", "script refused", true)]);
	assert!(entries[0].details.contains("server="), "{}", entries[0].details);
	assert_eq!(entries[1].details, "server=\"fake\" reason=not_read_only");
	// The text is sealed, never stored as it is.
	let sealed = entries[1].statement.as_ref().expect("text");
	assert!(sealed.0.ends_with(b"DROP TABLE dbo.t"));
	assert!(sealed.0.starts_with(b"audit_statement|"));
}

#[tokio::test]
async fn ids_are_never_reused_across_tabs() {
	let a = harness().await;
	let b = harness().await;
	let first = a.open().await.id;
	let second = b.open().await.id;
	assert_ne!(first, second);
	assert_ne!(a.connection, b.connection);
	// A stale id from another tab finds nothing.
	let mut sink = VecSink::default();
	let err = b
		.service
		.execute(
			&b.workspace,
			first,
			&[batch("rows")],
			10,
			&CancellationToken::new(),
			&mut sink,
		)
		.await
		.expect_err("other tab");
	assert!(matches!(err, Error::NotFound));
}

#[tokio::test]
async fn bad_database_names_are_refused_before_connecting() {
	let h = harness().await;
	for bad in [String::new(), "x".repeat(129), "a\0b".into()] {
		let err = h
			.service
			.open(&h.workspace, h.connection, Some(bad))
			.await
			.expect_err("bad name");
		assert!(matches!(err, Error::Invalid(_)));
	}
}

#[tokio::test]
async fn closing_a_window_stops_its_running_script() {
	let h = Arc::new(harness().await);
	let id = h.open().await.id;
	let runner = Arc::clone(&h);
	let task = tokio::spawn(async move {
		let mut sink = VecSink::default();
		runner
			.service
			.execute(
				&runner.workspace,
				id,
				&[batch("wait"), batch("rows")],
				10,
				&CancellationToken::new(),
				&mut sink,
			)
			.await
			.expect("execute")
	});
	while h.executed().is_empty() {
		tokio::time::sleep(Duration::from_millis(1)).await;
	}
	h.service.close(&h.workspace, id).await.expect("close");
	let summary = tokio::time::timeout(Duration::from_secs(5), task)
		.await
		.expect("stopped")
		.expect("join");
	assert!(summary.cancelled);
	assert_eq!(h.executed(), vec!["wait"]);
}

#[tokio::test]
async fn the_database_dropdown_runs_a_quoted_use() {
	let h = harness().await;
	let id = h.open().await.id;
	assert_eq!(
		h.service.use_database(&h.workspace, id, "other").await.expect("use"),
		"other"
	);
	let err = h
		.service
		.use_database(&h.workspace, id, "missing")
		.await
		.expect_err("missing");
	assert!(matches!(err, Error::Sql { number: 911, .. }), "{err}");
	assert_eq!(h.executed(), vec!["USE [other];", "USE [missing];"]);
}

#[tokio::test]
async fn runs_are_recorded_sealed_and_searchable() {
	let h = harness().await;
	let id = h.open().await.id;
	let mut twice = batch("rows");
	twice.repeat = 2;
	h.run(
		id,
		&[twice, batch("fail"), batch("use other")],
		&CancellationToken::new(),
	)
	.await;
	h.run(id, &[batch(&"x".repeat(3000))], &CancellationToken::new()).await;

	let stored = h.history.0.lock().expect("lock")[0].1.clone();
	assert_ne!(
		stored.sealed_text.0,
		b"rows\nGO 2\nfail\nGO\nuse other".to_vec(),
		"text is sealed"
	);

	let entries = h.service.history(&h.workspace, "", 10).await.expect("history");
	assert_eq!(entries.len(), 2);
	let (long, e) = (&entries[0], &entries[1]);
	assert!(long.truncated && long.text.len() == ssmw_domain::query::HISTORY_PREVIEW);
	assert_eq!(e.text, "rows\nGO 2\nfail\nGO\nuse other");
	assert_eq!((e.errors, e.cancelled, e.database.as_str()), (1, false, "other"));
	assert_eq!(e.server, RegistrationId(Id::from_u128(9)));
	assert_eq!((e.server_name.as_str(), e.started_at.0), ("fake", 1_000));

	assert_eq!(
		h.service
			.history(&h.workspace, "USE OTHER", 10)
			.await
			.expect("search")
			.len(),
		1
	);
	assert_eq!(
		h.service.history(&h.workspace, "nothing", 10).await.expect("search"),
		[]
	);
	let full = h.service.history_entry(&h.workspace, long.id).await.expect("entry");
	assert_eq!((full.text.len(), full.truncated), (3000, false));

	h.service.clear_history(&h.workspace).await.expect("clear");
	assert_eq!(h.service.history(&h.workspace, "", 10).await.expect("history"), []);
}

#[tokio::test]
async fn options_are_applied_and_survive_a_reconnect() {
	let h = harness().await;
	let id = h.open().await.id;
	let options = ssmw_domain::query::QueryOptions {
		nocount: true,
		..ssmw_domain::query::QueryOptions::default()
	};
	h.service
		.set_options(&h.workspace, id, options.clone())
		.await
		.expect("set");
	let sent = h.executed();
	assert_eq!(sent.len(), 5);
	assert!(sent[4].contains("SET NOCOUNT ON;"));
	let bad = ssmw_domain::query::QueryOptions {
		lock_timeout_ms: -2,
		..options
	};
	assert!(matches!(
		h.service.set_options(&h.workspace, id, bad).await,
		Err(Error::Invalid(_))
	));

	// Break the connection; the next run reconnects and sends the options again before the script.
	h.run(id, &[batch("break")], &CancellationToken::new()).await;
	h.run(id, &[batch("rows")], &CancellationToken::new()).await;
	let sent = h.executed();
	let tail: Vec<&str> = sent[sent.len() - 6..].iter().map(String::as_str).collect();
	assert_eq!(tail[0], "SET PARSEONLY OFF;");
	assert!(tail[4].contains("SET NOCOUNT ON;"));
	assert_eq!(tail[5], "rows");
}

#[tokio::test]
async fn a_run_waits_for_short_work_but_not_for_another_run() {
	let h = harness().await;
	let id = h.open().await.id;
	let window = h.workspace.queries.get(id).await.expect("window");

	// The options are being set: the connection is taken, and no script runs.
	let taken = window.live.lock().await;
	let none = CancellationToken::new();
	let script = [batch("rows")];
	let (ran, ()) = tokio::join!(h.run(id, &script, &none), async move {
		tokio::time::sleep(Duration::from_millis(30)).await;
		drop(taken);
	});
	assert_eq!(ran.0.errors, 0);
	assert_eq!(h.executed(), vec!["rows"]);

	// A script runs: the next request is refused at once.
	let cancel = CancellationToken::new();
	let waiting = [batch("wait")];
	let (_, refused) = tokio::join!(h.run(id, &waiting, &cancel), async {
		tokio::time::sleep(Duration::from_millis(30)).await;
		let refused = h.service.use_database(&h.workspace, id, "other").await;
		cancel.cancel();
		refused
	});
	assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
}

#[tokio::test]
async fn disconnecting_a_server_closes_its_windows() {
	let h = harness().await;
	let id = h.open().await.id;
	h.workspace.close(h.connection).await.expect("disconnect");
	assert!(matches!(h.workspace.queries.get(id).await, Err(Error::NotFound)));
	let late = h.service.open(&h.workspace, h.connection, None).await;
	assert!(late.is_err(), "nothing opens on a server that is gone");
}
