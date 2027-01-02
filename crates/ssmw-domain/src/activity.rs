//! Activity Monitor: the server's user sessions, what they run and wait on, who blocks whom and the locks they hold.

use serde::{Deserialize, Serialize};

/// One user session (`sys.dm_exec_sessions` + its current request).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "session flags")]
pub struct Process {
	pub session_id: i32,
	pub login: String,
	pub host: String,
	pub program: String,
	pub database: String,
	/// `running`, `suspended`, `sleeping`, …
	pub status: String,
	pub command: Option<String>,
	pub wait_type: Option<String>,
	pub wait_ms: i64,
	/// What it waits on (`KEY: 5:72057594043236352 (…)`, `PAGE: …`).
	pub wait_resource: Option<String>,
	/// The session blocking this one (0 when none).
	pub blocked_by: i32,
	/// Blocked by something other than a session: `orphaned_dtc`, `deferred_recovery`, `latch`.
	pub blocker_kind: Option<String>,
	/// Blocks others without being blocked: where a blocking chain starts.
	pub head_blocker: bool,
	pub cpu_ms: i64,
	pub reads: i64,
	pub writes: i64,
	pub open_transactions: i32,
	/// For BACKUP, RESTORE, DBCC and rollbacks.
	pub percent_complete: Option<f64>,
	/// More than 1: several requests at once (MARS).
	pub requests: i32,
	/// With the session id, identifies the session to kill (ids are reused).
	pub login_time: String,
	pub last_batch: String,
	/// The statement it is running, or — for an idle session holding a transaction — its last batch.
	pub statement: Option<String>,
	/// `statement` is the last batch of an idle session, not a running one.
	pub statement_is_last: bool,
	/// What its running request has cost so far (`None` when idle).
	pub request: Option<RequestCost>,
}

/// A running request's counters so far (Active Expensive Queries).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestCost {
	/// When it started: with the session id it tells one request from the next.
	pub started: String,
	pub elapsed_ms: i64,
	pub cpu_ms: i64,
	pub logical_reads: i64,
	pub writes: i64,
	pub rows: i64,
	/// Memory granted to it.
	pub memory_kb: i64,
}

impl RequestCost {
	/// CPU ms per second between two readings of the same request (`None` for another request, no time passed, or a
	/// counter that went back: it wrapped, so the rate is unknown).
	#[allow(clippy::cast_precision_loss, reason = "rates of counters")]
	pub fn cpu_per_second(&self, before: &Self) -> Option<f64> {
		let seconds = (self.elapsed_ms - before.elapsed_ms) as f64 / 1000.0;
		(self.started == before.started && seconds > 0.0 && self.cpu_ms >= before.cpu_ms)
			.then(|| (self.cpu_ms - before.cpu_ms) as f64 / seconds)
	}
}

/// The sessions, and what this login may see and do.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Processes {
	pub processes: Vec<Process>,
	/// Without VIEW SERVER STATE only this login's own sessions are visible.
	pub can_view_all: bool,
	pub can_kill: bool,
}

/// How a kill went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KillOutcome {
	Killed,
	/// It had been killed already and is still rolling back.
	RollingBack,
	/// The session had ended (or its id belongs to someone else now).
	Gone,
	NoPermission,
}

/// Server-wide counters for Activity Monitor's Overview, Resource Waits, Data File I/O and Recent Expensive Queries.
/// Counters are cumulative: two snapshots give per-second rates ([`ServerStats::rates_since`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerStats {
	/// Without VIEW SERVER STATE nothing else is filled in.
	pub visible: bool,
	/// When the snapshot was taken (UTC milliseconds since 1970).
	pub sampled_ms: i64,
	/// All resource pools' CPU time since start (ms); with `schedulers`, two snapshots give CPU %. `None` on Azure SQL
	/// Database.
	pub cpu_ms: Option<i64>,
	/// Schedulers (CPUs) SQL Server uses.
	pub schedulers: i64,
	/// Azure SQL Database only: its latest resource-stats CPU percent.
	pub cpu_percent: Option<i32>,
	pub batch_requests: i64,
	pub compilations: i64,
	/// User tasks waiting now.
	pub waiting_tasks: i64,
	pub waits: Vec<WaitCategory>,
	pub files: Vec<FileIo>,
	pub expensive: Vec<ExpensiveQuery>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitCategory {
	/// `Lock`, `Buffer I/O`, `CPU`, `Logging`, `Network I/O`, …
	pub category: String,
	pub waiting_tasks: i64,
	pub wait_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIo {
	pub database_id: i64,
	pub file_id: i64,
	pub database: String,
	pub file: String,
	/// `ROWS` or `LOG`.
	pub kind: String,
	pub reads: i64,
	pub read_bytes: i64,
	pub read_stall_ms: i64,
	pub writes: i64,
	pub write_bytes: i64,
	pub write_stall_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpensiveQuery {
	pub text: String,
	pub database: Option<String>,
	pub executions: i64,
	pub cpu_ms: i64,
	pub duration_ms: i64,
	pub reads: i64,
	pub writes: i64,
	pub plans: i64,
	pub last_execution: String,
}

/// Locks a session holds or waits for on one resource (`sys.dm_tran_locks`), counted together: same database,
/// resource type, object or index, mode and status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lock {
	pub session_id: i32,
	pub database: String,
	/// `OBJECT`, `KEY`, `PAGE`, `RID`, `HOBT`, `ALLOCATION_UNIT`, `METADATA`, `DATABASE`, `FILE`, `EXTENT`,
	/// `APPLICATION`, …, with its subtype when it has one (`METADATA.STATS`).
	pub resource_type: String,
	/// `schema.name` of the table or other object it is on, when that can be told.
	pub object: Option<String>,
	/// The index for key, page and row locks (`None` for a heap).
	pub index: Option<String>,
	/// `S`, `U`, `X`, `IS`, `IU`, `IX`, `SIX`, `Sch-S`, `Sch-M`, `RangeS-S`, …
	pub mode: String,
	/// `GRANT`, `WAIT`, `CONVERT`, or with `WAIT_AT_LOW_PRIORITY` `LOW_PRIORITY_WAIT`, `LOW_PRIORITY_CONVERT`,
	/// `ABORT_BLOCKERS`.
	pub status: String,
	pub count: i64,
	/// What exactly is locked (`(8194443284a0)`, `1:264`), when it is a single lock; an application or metadata
	/// lock's resource always.
	pub resource: Option<String>,
	/// For a lock waited for: the session holding it up (`None` when granted or unknown).
	pub blocked_by: Option<i32>,
}

/// The Locks list holds at most this many rows.
pub const LOCKS_LISTED: usize = 2000;

impl Lock {
	/// Not granted yet: the session waits for it.
	pub fn waiting(&self) -> bool {
		self.status != "GRANT"
	}
}

/// The server's locks, waiting first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locks {
	pub locks: Vec<Lock>,
	/// Without VIEW SERVER STATE nothing is listed.
	pub visible: bool,
	/// There were more than the list holds.
	pub truncated: bool,
}

/// What changed per second between two snapshots.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rates {
	/// SQL Server's CPU use over the interval (percent of all its schedulers).
	pub cpu_percent: Option<f64>,
	pub batch_requests: f64,
	pub compilations: f64,
	/// Wait time per category, in ms per second.
	pub waits: Vec<(String, f64)>,
	/// Per file: MB read and written per second, and the average latency (ms) of the reads and writes in between.
	pub files: Vec<FileRate>,
	/// All databases' I/O in MB per second.
	pub database_io_mb: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileRate {
	pub database: String,
	pub file: String,
	pub kind: String,
	pub read_mb: f64,
	pub write_mb: f64,
	pub read_latency_ms: Option<f64>,
	pub write_latency_ms: Option<f64>,
}

impl ServerStats {
	/// Per-second rates from `before` to `self`; `None` when they are not comparable (no time passed, or the counters
	/// were reset by a restart).
	#[allow(clippy::cast_precision_loss, reason = "rates of counters")]
	pub fn rates_since(&self, before: &Self) -> Option<Rates> {
		let seconds = (self.sampled_ms - before.sampled_ms) as f64 / 1000.0;
		if seconds <= 0.0 || !self.visible || !before.visible || self.batch_requests < before.batch_requests {
			return None;
		}
		let cpu_percent = match (self.cpu_ms, before.cpu_ms) {
			(Some(now), Some(then)) if now >= then && self.schedulers > 0 => {
				Some(((now - then) as f64 / (seconds * 1000.0 * self.schedulers as f64) * 100.0).min(100.0))
			}
			_ => self.cpu_percent.map(f64::from),
		};
		let per_second = |now: i64, then: i64| (now - then).max(0) as f64 / seconds;
		let waits = self
			.waits
			.iter()
			.map(|w| {
				let then = before
					.waits
					.iter()
					.find(|b| b.category == w.category)
					.map_or(0, |b| b.wait_ms);
				(w.category.clone(), per_second(w.wait_ms, then))
			})
			.collect();
		let mb = |bytes: f64| bytes / 1_048_576.0;
		let earlier: std::collections::HashMap<(i64, i64), &FileIo> =
			before.files.iter().map(|b| ((b.database_id, b.file_id), b)).collect();
		let files: Vec<FileRate> = self
			.files
			.iter()
			.filter_map(|f| {
				let b = earlier.get(&(f.database_id, f.file_id))?;
				let latency = |stall: i64, then_stall: i64, ops: i64, then_ops: i64| {
					let n = ops - then_ops;
					(n > 0).then(|| (stall - then_stall).max(0) as f64 / n as f64)
				};
				Some(FileRate {
					database: f.database.clone(),
					file: f.file.clone(),
					kind: f.kind.clone(),
					read_mb: mb(per_second(f.read_bytes, b.read_bytes)),
					write_mb: mb(per_second(f.write_bytes, b.write_bytes)),
					read_latency_ms: latency(f.read_stall_ms, b.read_stall_ms, f.reads, b.reads),
					write_latency_ms: latency(f.write_stall_ms, b.write_stall_ms, f.writes, b.writes),
				})
			})
			.collect();
		Some(Rates {
			cpu_percent,
			batch_requests: per_second(self.batch_requests, before.batch_requests),
			compilations: per_second(self.compilations, before.compilations),
			waits,
			database_io_mb: files.iter().map(|f| f.read_mb + f.write_mb).sum(),
			files,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn snapshot(ms: i64, batches: i64, lock_ms: i64, read_bytes: i64, reads: i64, stall: i64) -> ServerStats {
		ServerStats {
			visible: true,
			sampled_ms: ms,
			batch_requests: batches,
			waits: vec![WaitCategory {
				category: "Lock".into(),
				waiting_tasks: 1,
				wait_ms: lock_ms,
			}],
			cpu_ms: Some(ms / 2),
			schedulers: 2,
			files: vec![FileIo {
				database_id: 5,
				file_id: 1,
				database: "Shop".into(),
				file: "Shop".into(),
				kind: "ROWS".into(),
				reads,
				read_bytes,
				read_stall_ms: stall,
				writes: 0,
				write_bytes: 0,
				write_stall_ms: 0,
			}],
			..ServerStats::default()
		}
	}

	#[test]
	fn rates_between_snapshots() {
		let before = snapshot(1_000, 100, 500, 0, 10, 20);
		let after = snapshot(3_000, 300, 1_500, 4 * 1_048_576, 30, 60);
		let r = after.rates_since(&before).expect("rates");
		assert!((r.batch_requests - 100.0).abs() < f64::EPSILON);
		// 1000 ms of CPU over 2 s on 2 schedulers.
		assert_eq!(r.cpu_percent, Some(25.0));
		assert_eq!(r.waits, [("Lock".to_owned(), 500.0)]);
		assert!((r.files[0].read_mb - 2.0).abs() < f64::EPSILON);
		assert_eq!(r.files[0].read_latency_ms, Some(2.0));
		assert_eq!(r.files[0].write_latency_ms, None);
		assert!(before.rates_since(&after).is_none(), "time went backwards");
		let restarted = snapshot(5_000, 10, 0, 0, 0, 0);
		assert!(restarted.rates_since(&after).is_none(), "counters reset");
	}
}
