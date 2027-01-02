//! Query windows. Like SSMS, each window has its own connection (temp tables, `SET` options and transactions stay
//! with the window), runs a script batch by batch, streams what happens, and can be cancelled.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use ssmw_domain::audit::AuditLevel;
use ssmw_domain::query::{
	ExecBatch, ExecSummary, HISTORY_PREVIEW, HistoryEntry, Isolation, MAX_HISTORY_TEXT, QueryEvent, QueryOptions,
	ServerMessage, clip,
};
use ssmw_domain::server::Engine;
use ssmw_domain::{Id, RegistrationId, Timestamp, UserId};
use tokio::sync::{Mutex, MutexGuard};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::audit::AuditRecorder;
use crate::connections::{ConnectionId, Workspace, next_id};
use crate::ports::{
	Clock, ConnectRequest, IdGenerator, QueryHistory, QuerySink, SecretVault, ServerSession, SqlSession,
	SqlSessionFactory, StoredHistory,
};
use crate::{Error, Result};

/// Identifies a query window. Unique within the process, so a browser that reconnected can't reach a different
/// window by reusing an old number.
pub type QueryId = u32;

/// Maximum open query windows per browser tab.
pub const MAX_QUERY_WINDOWS: usize = 64;

/// How long a killed request may take to end before the window's connection is abandoned.
const AFTER_KILL: Duration = Duration::from_secs(10);

/// What the audit trail keeps of a script that a page wrote.
const MAX_QUIET_TEXT: usize = 2 * 1024;

/// How long a request waits for short work on the same connection (setting the options, `USE`).
const SHORT_WORK: Duration = Duration::from_secs(10);

/// A live connection of a query window.
struct Live {
	session: Box<dyn SqlSession>,
	server: ServerSession,
}

/// One query window's connection.
pub struct QueryWindow {
	pub id: QueryId,
	/// The Object Explorer connection it was opened from (used to stop a query that ignores cancellation).
	pub connection: ConnectionId,
	engine: Engine,
	server: RegistrationId,
	server_name: String,
	request: Arc<ConnectRequest>,
	live: Mutex<Option<Live>>,
	/// Cancels the running script (closing the window stops it).
	running: StdMutex<Option<CancellationToken>>,
	/// `SET` options chosen in the options dialog (re-applied after a reconnect).
	options: StdMutex<QueryOptions>,
	/// A page reads with it: nobody typed its scripts, so the history hasn't them. The audit trail has.
	quiet: AtomicBool,
}

impl QueryWindow {
	fn running(&self) -> std::sync::MutexGuard<'_, Option<CancellationToken>> {
		self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	fn options(&self) -> QueryOptions {
		self
			.options
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.clone()
	}

	/// The window's connection, for one request. A script that runs refuses the next one; short work (the options
	/// being set, a change of the database) is waited for, so that Execute right after it is not refused.
	async fn turn(&self) -> Result<MutexGuard<'_, Option<Live>>> {
		let until = Instant::now() + SHORT_WORK;
		loop {
			if let Ok(live) = self.live.try_lock() {
				return Ok(live);
			}
			if self.running().is_some() || Instant::now() >= until {
				return Err(Error::Conflict("a query is already running in this window".into()));
			}
			tokio::time::sleep(Duration::from_millis(10)).await;
		}
	}

	fn stop(&self) {
		if let Some(token) = self.running().as_ref() {
			token.cancel();
		}
	}
}

impl std::fmt::Debug for QueryWindow {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("QueryWindow")
			.field("id", &self.id)
			.field("connection", &self.connection)
			.finish_non_exhaustive()
	}
}

/// The query windows of one browser tab.
#[derive(Debug, Default)]
pub(crate) struct QueryWindows {
	open: Mutex<HashMap<QueryId, Arc<QueryWindow>>>,
	/// Windows being opened (counted against the limit before their connection exists).
	opening: AtomicUsize,
}

/// Gives back a reserved window slot.
struct Reservation<'a>(&'a AtomicUsize);

impl Drop for Reservation<'_> {
	fn drop(&mut self) {
		self.0.fetch_sub(1, Ordering::SeqCst);
	}
}

impl QueryWindows {
	async fn get(&self, id: QueryId) -> Result<Arc<QueryWindow>> {
		self.open.lock().await.get(&id).cloned().ok_or(Error::NotFound)
	}

	/// Its scripts stay out of the history.
	pub(crate) async fn keep_quiet(&self, id: QueryId) {
		if let Ok(window) = self.get(id).await {
			window.quiet.store(true, Ordering::Relaxed);
		}
	}

	async fn remove(&self, id: QueryId) -> Result<Arc<QueryWindow>> {
		self.open.lock().await.remove(&id).ok_or(Error::NotFound)
	}

	/// Reserves a slot under [`MAX_QUERY_WINDOWS`] (checked together with the open windows, so concurrent opens can't
	/// overshoot).
	async fn reserve(&self) -> Result<Reservation<'_>> {
		let open = self.open.lock().await;
		if open.len() + self.opening.load(Ordering::SeqCst) >= MAX_QUERY_WINDOWS {
			return Err(Error::Invalid(format!(
				"at most {MAX_QUERY_WINDOWS} query windows per tab"
			)));
		}
		self.opening.fetch_add(1, Ordering::SeqCst);
		drop(open);
		Ok(Reservation(&self.opening))
	}

	/// The windows of a server that is being disconnected.
	pub(crate) async fn close_of(&self, connection: ConnectionId) {
		let its: Vec<_> = {
			let mut open = self.open.lock().await;
			open
				.extract_if(|_, w| w.connection == connection)
				.map(|(_, w)| w)
				.collect()
		};
		for window in its {
			close(window).await;
		}
	}

	pub(crate) async fn close_all(&self) {
		let all: Vec<_> = self.open.lock().await.drain().map(|(_, w)| w).collect();
		for window in all {
			close(window).await;
		}
	}
}

async fn close(window: Arc<QueryWindow>) {
	window.stop();
	// A running script holds the window; its connection closes when the last reference goes away.
	if let Some(window) = Arc::into_inner(window)
		&& let Some(live) = window.live.into_inner()
	{
		live.session.close().await;
	}
}

/// A database name as SQL Server accepts it (`sysname`).
pub(crate) fn check_database(name: &str) -> Result<()> {
	let len = name.chars().count();
	if len == 0 || len > 128 || name.contains('\0') {
		return Err(Error::Invalid("not a valid database name".into()));
	}
	Ok(())
}

/// A window just opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
	pub id: QueryId,
	pub database: String,
	/// Server process id (`@@SPID`), shown in the status bar like SSMS.
	pub spid: i32,
}

/// What [`QueryService`] needs besides the connection factory.
#[allow(missing_debug_implementations, reason = "holds trait objects only")]
pub struct QueryDeps {
	pub history: Arc<dyn QueryHistory>,
	/// Seals history text (scripts can contain passwords).
	pub vault: Arc<dyn SecretVault>,
	pub clock: Arc<dyn Clock>,
	pub ids: Arc<dyn IdGenerator>,
}

/// Most history entries one list call returns.
pub const HISTORY_PAGE: u32 = 200;

/// Vault context binding a history text to its owner and entry, so sealed texts can't be swapped between rows.
fn history_context(user: UserId, id: Id) -> Vec<u8> {
	crate::vault_key::context(
		crate::ports::SealedKind::QueryHistory,
		&user.to_string(),
		&id.to_string(),
	)
}

/// Limits an administrator sets for every query window (`SSMW_MAX_ROWS`, `SSMW_QUERY_TIMEOUT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryLimits {
	/// Most rows a result set keeps, whatever a window asks for; the rest are read and dropped (the window says so).
	pub max_rows: u64,
	/// How long a script may run before it is stopped as if cancelled; `None`: as long as it takes.
	pub timeout: Option<Duration>,
}

impl Default for QueryLimits {
	fn default() -> Self {
		Self {
			max_rows: 10_000_000,
			timeout: None,
		}
	}
}

/// Opens query windows and runs scripts in them.
#[derive(Clone)]
pub struct QueryService {
	factory: Arc<dyn SqlSessionFactory>,
	history: Arc<dyn QueryHistory>,
	vault: Arc<dyn SecretVault>,
	clock: Arc<dyn Clock>,
	ids: Arc<dyn IdGenerator>,
	/// How long a cancelled query may keep running before SSMW asks the server to `KILL` it.
	kill_after: Duration,
	limits: QueryLimits,
	audit: Option<AuditRecorder>,
}

impl std::fmt::Debug for QueryService {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("QueryService")
			.field("kill_after", &self.kill_after)
			.finish_non_exhaustive()
	}
}

impl QueryService {
	pub fn new(factory: Arc<dyn SqlSessionFactory>, deps: QueryDeps) -> Self {
		let QueryDeps {
			history,
			vault,
			clock,
			ids,
		} = deps;
		Self {
			factory,
			history,
			vault,
			clock,
			ids,
			kill_after: Duration::from_secs(5),
			limits: QueryLimits::default(),
			audit: None,
		}
	}

	/// Scripts into the audit trail (when it records them).
	#[must_use]
	pub fn with_audit(mut self, audit: AuditRecorder) -> Self {
		self.audit = Some(audit);
		self
	}

	/// The administrator's limits for every window.
	#[must_use]
	pub const fn with_limits(mut self, limits: QueryLimits) -> Self {
		self.limits = limits;
		self
	}

	#[cfg(test)]
	const fn with_kill_after(mut self, after: Duration) -> Self {
		self.kill_after = after;
		self
	}

	async fn start(&self, request: &ConnectRequest) -> Result<Live> {
		let mut session = self.factory.open(request.clone()).await?;
		match session.prepare_query_window().await {
			Ok(server) => Ok(Live { session, server }),
			Err(err) => {
				session.close().await;
				Err(err)
			}
		}
	}

	/// Opens a window on the server behind an Object Explorer connection, in `database` (the login's default when
	/// `None`). Readers' windows run only statements that read (see [`Self::exec`]).
	pub async fn open(
		&self,
		workspace: &Workspace,
		connection: ConnectionId,
		database: Option<String>,
	) -> Result<Opened> {
		if !workspace.user.role.can_open_query_windows() {
			return Err(Error::Forbidden);
		}
		if let Some(db) = &database {
			check_database(db)?;
		}
		let conn = workspace.get(connection).await?;
		if let Engine::Other(edition) = conn.info.engine {
			return Err(Error::Invalid(format!(
				"query windows don't support this engine yet (engine edition {edition})"
			)));
		}
		let reservation = workspace.queries.reserve().await?;
		let mut request = (**conn.sessions.request()).clone();
		if database.is_some() {
			request.database = database;
		}
		let live = self.start(&request).await?;
		let opened = Opened {
			id: next_id(),
			database: live.session.database(),
			spid: live.server.spid,
		};
		let window = Arc::new(QueryWindow {
			id: opened.id,
			connection,
			engine: conn.info.engine,
			server: conn.registration,
			server_name: conn.info.server_name.clone(),
			request: Arc::new(request),
			live: Mutex::new(Some(live)),
			running: StdMutex::new(None),
			options: StdMutex::new(QueryOptions::default()),
			quiet: AtomicBool::new(false),
		});
		workspace.queries.open.lock().await.insert(opened.id, window);
		drop(reservation);
		// The server was disconnected while this window opened: its connection goes too.
		if let Err(gone) = workspace.get(connection).await {
			workspace.queries.close_of(connection).await;
			return Err(gone);
		}
		Ok(opened)
	}

	/// Where a window stands: for a page that reconnected and lost track of what its windows were doing.
	pub async fn state(
		&self,
		workspace: &Workspace,
		id: QueryId,
		cancel: &CancellationToken,
	) -> Result<ssmw_domain::query::WindowState> {
		let window = workspace.queries.get(id).await?;
		// A running script holds the connection; it reports its own transactions when it ends.
		let Ok(mut live) = window.live.try_lock() else {
			return Ok(ssmw_domain::query::WindowState {
				running: true,
				database: String::new(),
				open_transactions: None,
			});
		};
		let Some(Live { session, .. }) = live.as_mut().filter(|l| !l.session.is_broken()) else {
			return Err(Error::Connection(
				"this window's connection to SQL Server was lost".into(),
			));
		};
		let database = session.database();
		// A hung server must not wedge the window: this holds its connection while it waits.
		let open_transactions = crate::scope::CallScope::new(workspace, cancel)
			.run(crate::scope::QUICK, session.open_transactions())
			.await?;
		Ok(ssmw_domain::query::WindowState {
			running: false,
			database,
			open_transactions,
		})
	}

	/// Stops the script running in a window, if any (the same as cancelling its `Execute`).
	pub async fn stop(&self, workspace: &Workspace, id: QueryId) -> Result<()> {
		workspace.queries.get(id).await?.stop();
		Ok(())
	}

	/// Closes a window, stopping its script if one is running.
	pub async fn close(&self, workspace: &Workspace, id: QueryId) -> Result<()> {
		close(workspace.queries.remove(id).await?).await;
		Ok(())
	}

	/// Runs `batches` in order. Statement errors are reported and the script goes on (unless a batch says
	/// `stop_on_error`); cancelling stops after the current statement. If the connection broke earlier it is reopened
	/// first, and the user is told what was lost.
	pub async fn execute(
		&self,
		workspace: &Workspace,
		id: QueryId,
		batches: &[ExecBatch],
		max_rows: u64,
		cancel: &CancellationToken,
		sink: &mut dyn QuerySink,
	) -> Result<ExecSummary> {
		if !workspace.user.role.can_open_query_windows() {
			return Err(Error::Forbidden);
		}
		// A reader's transaction ends with the script: its locks must not keep writers waiting while the window
		// stays open.
		let window = workspace.queries.get(id).await?;
		let ending;
		let run: &[ExecBatch] = if workspace.user.role.can_write() {
			batches
		} else {
			if let Err(err) = reads_only(batches) {
				self.audit_script(workspace, &window, batches, Audited::NotReadOnly);
				return Err(err);
			}
			ending = [batches, std::slice::from_ref(&*READER_ENDS_TRANSACTION)].concat();
			&ending
		};
		let started_at = self.clock.now();
		let max_rows = max_rows.min(self.limits.max_rows);
		// The time limit stops the script the way Cancel does (attention, then KILL), and says why.
		let cancel = cancel.child_token();
		let timer = self.limits.timeout.map(|limit| {
			let cancel = cancel.clone();
			tokio::spawn(async move {
				tokio::time::sleep(limit).await;
				cancel.cancel();
			})
		});
		let summary = self.run_in(workspace, &window, run, max_rows, &cancel, sink).await;
		let timed_out = timer.is_some_and(|t| {
			let fired = t.is_finished();
			t.abort();
			fired
		});
		let summary = match summary {
			Ok(summary) => summary,
			Err(err) => {
				self.audit_script(workspace, &window, batches, Audited::Failed(&err));
				return Err(err);
			}
		};
		if timed_out && summary.cancelled {
			let limit = self.limits.timeout.map_or(0, |t| t.as_secs());
			let note = ServerMessage {
				class: 16,
				..ServerMessage::note(format!(
					"The script was stopped after {limit} s: this SSMW allows scripts to run at most that long \
					 (SSMW_QUERY_TIMEOUT)."
				))
			};
			sink.send(QueryEvent::Message(note)).await;
		}
		self.audit_script(workspace, &window, batches, Audited::Ran(&summary));
		if window.quiet.load(Ordering::Relaxed) {
			return Ok(summary);
		}
		if let Err(err) = self
			.remember(workspace.user.id, &window, batches, &summary, started_at)
			.await
		{
			// History is a convenience: a failure to record it must not fail the run.
			tracing::warn!(%err, "query history not recorded");
		}
		Ok(summary)
	}

	/// The script into the audit trail (`SSMW_AUDIT=all`): text sealed, cut at 64 KiB (then its full size and hash
	/// say what was left out).
	fn audit_script(&self, workspace: &Workspace, window: &QueryWindow, batches: &[ExecBatch], outcome: Audited<'_>) {
		let Some(audit) = self.audit.as_ref().filter(|a| a.level() == AuditLevel::All) else {
			return;
		};
		let server = &window.server_name;
		let (action, refused, mut details) = match outcome {
			Audited::Ran(s) => (
				"script run",
				false,
				format!(
					"server={server:?} database={:?} errors={} cancelled={} elapsed_ms={}",
					s.database, s.errors, s.cancelled, s.elapsed_ms
				),
			),
			// Not the word the check stopped at: that is the script's, and the text is sealed.
			Audited::NotReadOnly => (
				"script refused",
				true,
				format!("server={server:?} reason=not_read_only"),
			),
			Audited::Failed(err) => (
				"script failed",
				true,
				format!("server={server:?} error={:?}", err.to_string()),
			),
		};
		let text = script_text(batches);
		// What a page wrote is rows for the most part: its beginning says which script that was.
		let most = if window.quiet.load(Ordering::Relaxed) {
			MAX_QUIET_TEXT
		} else {
			MAX_HISTORY_TEXT
		};
		let (shown, cut) = clip(&text, most);
		if cut {
			let hash = Sha256::digest(text.as_bytes());
			let _ = write!(details, " cut=true bytes={} sha256=", text.len());
			for b in hash {
				let _ = write!(details, "{b:02x}");
			}
		}
		audit.statement(workspace.user.username.as_str(), action, refused, &details, shown);
	}

	async fn remember(
		&self,
		user: UserId,
		window: &QueryWindow,
		batches: &[ExecBatch],
		summary: &ExecSummary,
		started_at: Timestamp,
	) -> Result<()> {
		let id = self.ids.new_id();
		let text = script_text(batches);
		let (text, _) = clip(&text, MAX_HISTORY_TEXT);
		let entry = StoredHistory {
			id,
			server: window.server,
			server_name: window.server_name.clone(),
			database: summary.database.clone(),
			sealed_text: self.vault.seal(text, &history_context(user, id))?,
			started_at,
			elapsed_ms: summary.elapsed_ms,
			errors: summary.errors,
			cancelled: summary.cancelled,
		};
		self.history.record(user, &entry).await
	}

	fn reveal(&self, user: UserId, stored: StoredHistory, preview: bool) -> Result<HistoryEntry> {
		let text = self
			.vault
			.open(&stored.sealed_text, &history_context(user, stored.id))?;
		let (shown, truncated) = if preview {
			clip(&text, HISTORY_PREVIEW)
		} else {
			(text.as_str(), false)
		};
		Ok(HistoryEntry {
			id: stored.id,
			server: stored.server,
			server_name: stored.server_name,
			database: stored.database,
			text: shown.to_owned(),
			truncated,
			started_at: stored.started_at,
			elapsed_ms: stored.elapsed_ms,
			errors: stored.errors,
			cancelled: stored.cancelled,
		})
	}

	/// The user's query history, newest first, as previews (at most [`HISTORY_PAGE`]); `search` matches the script
	/// text case-insensitively. Texts are sealed, so matching happens here after opening them.
	pub async fn history(&self, workspace: &Workspace, search: &str, limit: u32) -> Result<Vec<HistoryEntry>> {
		let user = workspace.user.id;
		let needle = search.to_lowercase();
		let mut out = Vec::new();
		for stored in self.history.all(user).await? {
			if out.len() >= limit.min(HISTORY_PAGE) as usize {
				break;
			}
			let full = self.reveal(user, stored, false)?;
			if needle.is_empty() || full.text.to_lowercase().contains(&needle) {
				let (preview, truncated) = clip(&full.text, HISTORY_PREVIEW);
				out.push(HistoryEntry {
					text: preview.to_owned(),
					truncated,
					..full
				});
			}
		}
		Ok(out)
	}

	/// One history entry with its whole script.
	pub async fn history_entry(&self, workspace: &Workspace, id: Id) -> Result<HistoryEntry> {
		let user = workspace.user.id;
		let stored = self.history.get(user, id).await?.ok_or(Error::NotFound)?;
		self.reveal(user, stored, false)
	}

	pub async fn clear_history(&self, workspace: &Workspace) -> Result<()> {
		self.history.clear(workspace.user.id).await
	}

	async fn run_in(
		&self,
		workspace: &Workspace,
		window: &QueryWindow,
		batches: &[ExecBatch],
		max_rows: u64,
		cancel: &CancellationToken,
		sink: &mut dyn QuerySink,
	) -> Result<ExecSummary> {
		let mut live = window.turn().await?;
		let cancel = cancel.child_token();
		*window.running() = Some(cancel.clone());
		let started = Instant::now();
		if live.as_ref().is_none_or(|l| l.session.is_broken()) {
			if let Some(old) = live.take() {
				old.session.close().await;
			}
			let fresh = match self.start(&window.request).await {
				Ok(mut fresh) => match apply_options(fresh.session.as_mut(), &window.options()).await {
					Ok(()) => fresh,
					Err(err) => {
						fresh.session.close().await;
						*window.running() = None;
						return Err(err);
					}
				},
				Err(err) => {
					*window.running() = None;
					return Err(err);
				}
			};
			*live = Some(fresh);
			sink
				.send(QueryEvent::Message(ServerMessage::note(
					"The connection was lost and has been reopened. Temporary tables and open transactions of the old \
				 connection are gone; the window's query options were applied again.",
				)))
				.await;
		}
		let Some(Live { session, server }) = live.as_mut() else {
			return Err(Error::Internal("query window without a connection".into()));
		};
		let target = server.clone();

		let mut kill_note = None;
		let mut abandoned = false;
		let outcome = {
			let run = run_script(session.as_mut(), batches, max_rows, &cancel, sink);
			tokio::pin!(run);
			tokio::select! {
				biased;
				outcome = &mut run => outcome,
				() = async {
					cancel.cancelled().await;
					tokio::time::sleep(self.kill_after).await;
				} => {
					// The server didn't acknowledge the cancel in time: end the request from the explorer connection.
					kill_note = Some(self.kill(workspace, window, &target).await);
					if let Ok(outcome) = tokio::time::timeout(AFTER_KILL, &mut run).await {
						outcome
					} else {
						abandoned = true;
						ScriptOutcome { errors: 0, cancelled: true }
					}
				}
			}
		};
		*window.running() = None;
		if let Some(Some(note)) = kill_note {
			sink.send(QueryEvent::Message(ServerMessage::note(note))).await;
		}
		if abandoned {
			// The request is stuck on a dead connection: drop it; the next run opens a new one.
			*live = None;
			return Ok(ExecSummary {
				database: String::new(),
				open_transactions: None,
				elapsed_ms: millis(started.elapsed()),
				errors: outcome.errors,
				cancelled: true,
			});
		}
		let Some(Live { session, .. }) = live.as_mut() else {
			return Err(Error::Internal("query window without a connection".into()));
		};
		let open_transactions = if session.is_broken() {
			None
		} else {
			session.open_transactions().await.ok().flatten()
		};
		let summary = ExecSummary {
			database: session.database(),
			open_transactions,
			elapsed_ms: millis(started.elapsed()),
			errors: outcome.errors,
			cancelled: outcome.cancelled,
		};
		// A reader's script ends with a rollback; if a transaction is still open (or SSMW can't tell: `SET NOEXEC ON`
		// skips the rollback too), the connection goes, and the server rolls back.
		if !workspace.user.role.can_write() && open_transactions != Some(0) {
			close_readers_connection(&mut live, sink).await;
			return Ok(ExecSummary {
				open_transactions: Some(0),
				..summary
			});
		}
		Ok(summary)
	}

	/// Applies the options dialog's `SET` options to the window (and keeps them for reconnects).
	pub async fn set_options(&self, workspace: &Workspace, id: QueryId, options: QueryOptions) -> Result<()> {
		if !workspace.user.role.can_open_query_windows() {
			return Err(Error::Forbidden);
		}
		// A reader's open transaction must not keep writers waiting: no isolation that holds read locks.
		if !workspace.user.role.can_write()
			&& matches!(options.isolation, Isolation::RepeatableRead | Isolation::Serializable)
		{
			return Err(Error::Invalid(
				"readers can't use REPEATABLE READ or SERIALIZABLE: their locks would keep writers waiting".into(),
			));
		}
		let max = i32::MAX.unsigned_abs();
		if options.lock_timeout_ms < -1 || options.textsize == 0 || options.textsize > max || options.rowcount > max {
			return Err(Error::Invalid(
				"lock timeout must be -1 or more, text size 1 to 2147483647 bytes, row count 0 to 2147483647".into(),
			));
		}
		let window = workspace.queries.get(id).await?;
		let mut live = window.turn().await?;
		let Some(Live { session, .. }) = live.as_mut().filter(|l| !l.session.is_broken()) else {
			return Err(Error::Connection(
				"the window's connection was lost; run a query to reconnect".into(),
			));
		};
		// Changing the isolation level inside a transaction breaks it (SNAPSHOT rolls it back on the next statement).
		if options.isolation != window.options().isolation && session.open_transactions().await?.unwrap_or(0) > 0 {
			return Err(Error::Conflict(
				"commit or roll back the open transaction before changing the isolation level".into(),
			));
		}
		apply_options(session.as_mut(), &options).await?;
		*window.options.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = options;
		Ok(())
	}

	/// Switches the window's database (the database dropdown), like `USE [name]`. Returns the new current database.
	pub async fn use_database(&self, workspace: &Workspace, id: QueryId, database: &str) -> Result<String> {
		if !workspace.user.role.can_open_query_windows() {
			return Err(Error::Forbidden);
		}
		check_database(database)?;
		let sql = format!(
			"USE {};",
			ssmw_tsql::quote_ident(database).map_err(|e| Error::Invalid(e.to_string()))?
		);
		let window = workspace.queries.get(id).await?;
		let mut live = window.turn().await?;
		let Some(Live { session, .. }) = live.as_mut().filter(|l| !l.session.is_broken()) else {
			return Err(Error::Connection(
				"the window's connection was lost; run a query to reconnect".into(),
			));
		};
		let mut sink = FirstError(None);
		let outcome = session.execute(&sql, 0, &CancellationToken::new(), &mut sink).await?;
		match sink.0 {
			Some(m) if outcome.errors > 0 => Err(Error::Sql {
				number: m.number,
				class: m.class,
				line: None,
				message: m.text,
			}),
			_ => {
				let now = session.database();
				let opts = window.options();
				if now != database && (opts.noexec || opts.parseonly) {
					return Err(Error::Invalid(
						"the database didn't change: SET NOEXEC or SET PARSEONLY is on in this window's query options".into(),
					));
				}
				Ok(now)
			}
		}
	}

	/// `KILL`s the window's session from its explorer connection. Returns a note for the Messages tab when that
	/// wasn't possible.
	async fn kill(&self, workspace: &Workspace, window: &QueryWindow, target: &ServerSession) -> Option<String> {
		if window.engine == Engine::AzureSqlDatabase {
			// Session ids are per database there; the explorer connection usually can't see the window's session.
			return Some("The query didn't stop after cancelling; it is still running on the server.".into());
		}
		let Ok(conn) = workspace.get(window.connection).await else {
			return Some("The query didn't stop after cancelling, and its server connection is closed.".into());
		};
		// A session of the server's own pool: the window's connection is the one that doesn't answer.
		let result = match conn.sessions.acquire().await {
			Ok(mut session) => session.kill(target).await,
			Err(err) => Err(err),
		};
		match result {
			Ok(true) => None,
			Ok(false) => Some("The query didn't stop after cancelling; its session was not found.".into()),
			Err(err) => Some(format!(
				"The query didn't stop after cancelling and couldn't be ended: {err}"
			)),
		}
	}
}

/// Runs the `SET` batches for `options`; the first server error fails it.
async fn apply_options(session: &mut dyn SqlSession, options: &QueryOptions) -> Result<()> {
	for batch in ssmw_scripting::query_options::set_batches(options) {
		let mut sink = FirstError(None);
		let outcome = session.execute(&batch, 0, &CancellationToken::new(), &mut sink).await?;
		if let Some(m) = sink.0.filter(|_| outcome.errors > 0) {
			return Err(Error::Sql {
				number: m.number,
				class: m.class,
				line: m.line,
				message: m.text,
			});
		}
	}
	Ok(())
}

/// History store used when `SSMW_QUERY_HISTORY=off`: keeps nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct HistoryOff;

#[async_trait::async_trait]
impl QueryHistory for HistoryOff {
	async fn record(&self, _user: UserId, _entry: &StoredHistory) -> Result<()> {
		Ok(())
	}

	async fn all(&self, _user: UserId) -> Result<Vec<StoredHistory>> {
		Err(Error::Invalid(
			"query history is turned off on this server (SSMW_QUERY_HISTORY=off)".into(),
		))
	}

	async fn get(&self, _user: UserId, _id: Id) -> Result<Option<StoredHistory>> {
		Ok(None)
	}

	async fn clear(&self, _user: UserId) -> Result<()> {
		Ok(())
	}

	async fn purge(&self) -> Result<()> {
		Ok(())
	}
}

/// Keeps the first error of a statement SSMW runs on the user's behalf.
struct FirstError(Option<ServerMessage>);

#[async_trait::async_trait]
impl QuerySink for FirstError {
	async fn send(&mut self, event: QueryEvent) -> bool {
		if let QueryEvent::Message(m) = event
			&& m.is_error()
			&& self.0.is_none()
		{
			self.0 = Some(m);
		}
		true
	}
}

/// The script as it ran, batches separated by `GO` (`GO n` for repeats), for the history.
fn script_text(batches: &[ExecBatch]) -> String {
	let mut text = String::new();
	for (i, batch) in batches.iter().enumerate() {
		text.push_str(&batch.text);
		if batch.repeat > 1 {
			let _ = write!(text, "\nGO {}", batch.repeat);
		} else if i + 1 < batches.len() {
			text.push_str("\nGO");
		}
		if i + 1 < batches.len() {
			text.push('\n');
		}
	}
	text
}

fn millis(d: Duration) -> u64 {
	u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

#[derive(Debug, Default)]
struct ScriptOutcome {
	errors: u32,
	cancelled: bool,
}

async fn run_script(
	session: &mut dyn SqlSession,
	batches: &[ExecBatch],
	max_rows: u64,
	cancel: &CancellationToken,
	sink: &mut dyn QuerySink,
) -> ScriptOutcome {
	let mut out = ScriptOutcome::default();
	let numbered = (0_u32..).zip(batches);
	let finally: Vec<&ExecBatch> = batches.iter().filter(|b| b.always).collect();
	'script: for (index, batch) in numbered.filter(|(_, b)| !b.always) {
		for iteration in 0..batch.repeat.max(1) {
			if cancel.is_cancelled()
				|| !sink
					.send(QueryEvent::BatchStarted {
						batch: index,
						iteration,
					})
					.await
			{
				out.cancelled = true;
				break 'script;
			}
			let started = Instant::now();
			let result = session.execute(&batch.text, max_rows, cancel, sink).await;
			let mut stop = match result {
				Ok(o) => {
					out.errors += o.errors;
					o.errors > 0 && batch.stop_on_error
				}
				Err(Error::Cancelled) => {
					out.cancelled = true;
					sink
						.send(QueryEvent::Message(ServerMessage::note("Query was cancelled by user.")))
						.await;
					true
				}
				Err(err) => {
					out.errors += 1;
					let mut message = ServerMessage::note(err.to_string());
					message.class = 20;
					sink.send(QueryEvent::Message(message)).await;
					true
				}
			};
			let finished = QueryEvent::BatchFinished {
				batch: index,
				elapsed_ms: millis(started.elapsed()),
			};
			if !sink.send(finished).await {
				out.cancelled = true;
				stop = true;
			}
			if stop || session.is_broken() {
				break 'script;
			}
		}
	}
	// Resets the script relies on run whatever happened above, with a fresh token (a cancel was acknowledged).
	if !session.is_broken() {
		for batch in finally {
			let _ = session
				.execute(&batch.text, 0, &CancellationToken::new(), &mut Discard)
				.await;
		}
	}
	out
}

/// Swallows the events of the `always` batches.
struct Discard;

#[async_trait::async_trait]
impl QuerySink for Discard {
	async fn send(&mut self, _event: QueryEvent) -> bool {
		true
	}
}

/// How a script ended, for the audit trail.
#[derive(Clone, Copy)]
enum Audited<'a> {
	Ran(&'a ExecSummary),
	NotReadOnly,
	Failed(&'a Error),
}

/// Closes a reader's connection that still has a transaction open.
async fn close_readers_connection(live: &mut Option<Live>, sink: &mut dyn QuerySink) {
	if let Some(old) = live.take() {
		old.session.close().await;
	}
	sink
		.send(QueryEvent::Message(ServerMessage::note(
			"A transaction was still open after the script, so the connection was closed (a reader's transaction \
			 ends with the script). The next run opens a new one.",
		)))
		.await;
}

/// Run after every reader's script, however it ended.
static READER_ENDS_TRANSACTION: std::sync::LazyLock<ExecBatch> = std::sync::LazyLock::new(|| ExecBatch {
	text: "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;".to_owned(),
	start_line: 0,
	repeat: 1,
	stop_on_error: false,
	always: true,
});

/// A reader's script runs only when every batch only reads; nothing runs otherwise.
fn reads_only(batches: &[ExecBatch]) -> Result<()> {
	for batch in batches {
		if let Err(change) = ssmw_tsql::readonly::read_only(&batch.text) {
			let line = u64::from(batch.start_line) + u64::try_from(change.line(&batch.text)).unwrap_or(u64::MAX);
			return Err(Error::Invalid(format!(
				"line {line}: `{}` can change data, and readers run only statements that read (queries, SET, USE, \
				 temporary tables, sp_help…): nothing was run",
				change.word
			)));
		}
	}
	Ok(())
}

#[cfg(test)]
mod tests;
