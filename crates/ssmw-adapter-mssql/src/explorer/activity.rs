//! Activity Monitor server counters into domain types.

use ssmw_application::ports::{Rows, Value};
use ssmw_domain::activity::{ExpensiveQuery, FileIo, Lock, Locks, ServerStats, WaitCategory};

fn text(rows: &Rows, row: &[Value], name: &str) -> String {
	rows
		.column(name)
		.and_then(|i| row[i].as_str())
		.unwrap_or_default()
		.to_owned()
}

fn int(rows: &Rows, row: &[Value], name: &str) -> Option<i64> {
	rows.column(name).and_then(|i| match &row[i] {
		Value::Decimal(d) => d.split('.').next().and_then(|n| n.parse().ok()),
		v => v.as_i64(),
	})
}

fn n(rows: &Rows, row: &[Value], name: &str) -> i64 {
	int(rows, row, name).unwrap_or(0)
}

pub(super) fn server_stats(sets: &[Rows]) -> ServerStats {
	let Some((head, row)) = sets.first().and_then(|r| r.rows.first().map(|row| (r, row))) else {
		return ServerStats::default();
	};
	let mut stats = ServerStats {
		visible: n(head, row, "visible") != 0,
		sampled_ms: n(head, row, "sampled_ms"),
		cpu_ms: int(head, row, "cpu_ms"),
		schedulers: n(head, row, "schedulers"),
		cpu_percent: int(head, row, "cpu_percent").and_then(|c| i32::try_from(c).ok()),
		batch_requests: n(head, row, "batch_requests"),
		compilations: n(head, row, "compilations"),
		waiting_tasks: n(head, row, "waiting_tasks"),
		..ServerStats::default()
	};
	if let Some(rows) = sets.get(1) {
		stats.waits = rows
			.rows
			.iter()
			.map(|r| WaitCategory {
				category: text(rows, r, "category"),
				waiting_tasks: n(rows, r, "waiting_tasks"),
				wait_ms: n(rows, r, "wait_ms"),
			})
			.collect();
	}
	if let Some(rows) = sets.get(2) {
		stats.files = rows
			.rows
			.iter()
			.map(|r| FileIo {
				database_id: n(rows, r, "database_id"),
				file_id: n(rows, r, "file_id"),
				database: text(rows, r, "database_name"),
				file: text(rows, r, "file_name"),
				kind: text(rows, r, "type"),
				reads: n(rows, r, "reads"),
				read_bytes: n(rows, r, "read_bytes"),
				read_stall_ms: n(rows, r, "read_stall_ms"),
				writes: n(rows, r, "writes"),
				write_bytes: n(rows, r, "write_bytes"),
				write_stall_ms: n(rows, r, "write_stall_ms"),
			})
			.collect();
	}
	if let Some(rows) = sets.get(3) {
		stats.expensive = rows
			.rows
			.iter()
			.map(|r| ExpensiveQuery {
				text: text(rows, r, "query_text"),
				database: Some(text(rows, r, "database_name")).filter(|d| !d.is_empty()),
				executions: n(rows, r, "executions"),
				cpu_ms: n(rows, r, "cpu_ms"),
				duration_ms: n(rows, r, "duration_ms"),
				reads: n(rows, r, "reads"),
				writes: n(rows, r, "writes"),
				plans: n(rows, r, "plans"),
				last_execution: text(rows, r, "last_execution"),
			})
			.collect();
	}
	stats
}

/// The locks list: result 1 says whether it could be read, result 2 has at most `cap` + 1 rows.
pub(super) fn locks(sets: &[Rows], cap: usize) -> Locks {
	let visible = sets
		.first()
		.and_then(|r| r.rows.first().map(|row| n(r, row, "visible") != 0))
		.unwrap_or(false);
	let Some(rows) = sets.get(1) else {
		return Locks {
			visible,
			..Locks::default()
		};
	};
	let opt = |row: &[Value], name: &str| Some(text(rows, row, name)).filter(|t| !t.is_empty());
	let mut locks: Vec<Lock> = rows
		.rows
		.iter()
		.map(|r| Lock {
			session_id: i32::try_from(n(rows, r, "session_id")).unwrap_or(0),
			database: text(rows, r, "database_name"),
			resource_type: text(rows, r, "resource_type"),
			object: opt(r, "object_name").map(|name| match opt(r, "schema_name") {
				Some(schema) => format!("{schema}.{name}"),
				None => name,
			}),
			index: opt(r, "index_name"),
			mode: text(rows, r, "mode"),
			status: text(rows, r, "status"),
			count: n(rows, r, "lock_count"),
			resource: opt(r, "resource")
				.map(|t| t.trim().to_owned())
				.filter(|t| !t.is_empty()),
			blocked_by: int(rows, r, "blocked_by")
				.and_then(|b| i32::try_from(b).ok())
				.filter(|&b| b != 0),
		})
		.collect();
	let truncated = locks.len() > cap;
	locks.truncate(cap);
	Locks {
		locks,
		visible,
		truncated,
	}
}
