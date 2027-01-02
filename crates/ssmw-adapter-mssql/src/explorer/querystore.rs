//! Query Store results into domain types.

use ssmw_application::ports::{Rows, Value};
use ssmw_domain::querystore::{QueryStoreState, Regression, StoredPlan, StoredQuery, TopQueries, WaitCategory};

fn text(rows: &Rows, row: &[Value], name: &str) -> String {
	rows
		.column(name)
		.and_then(|i| row[i].as_str())
		.unwrap_or_default()
		.to_owned()
}

fn opt(rows: &Rows, row: &[Value], name: &str) -> Option<String> {
	rows.column(name).and_then(|i| row[i].as_str()).map(str::to_owned)
}

fn int(rows: &Rows, row: &[Value], name: &str) -> Option<i64> {
	rows.column(name).and_then(|i| row[i].as_i64())
}

fn float(rows: &Rows, row: &[Value], name: &str) -> f64 {
	match rows.column(name).map(|i| &row[i]) {
		Some(Value::Float(f)) => *f,
		Some(Value::Decimal(d)) => d.parse().unwrap_or(0.0),
		#[allow(clippy::cast_precision_loss, reason = "statistics")]
		Some(Value::Int(n)) => *n as f64,
		_ => 0.0,
	}
}

pub(super) fn top(sets: &[Rows]) -> TopQueries {
	let state = sets
		.first()
		.and_then(|s| s.rows.first().map(|r| (s, r)))
		.map(|(s, r)| QueryStoreState {
			state: text(s, r, "state"),
			current_storage_mb: int(s, r, "current_storage_mb").unwrap_or(0),
			max_storage_mb: int(s, r, "max_storage_mb").unwrap_or(0),
		})
		.unwrap_or_default();
	// After the state, the sets are told apart by their columns (the wait report has more of them).
	let set = |column: &str| sets.iter().skip(1).find(|s| s.column(column).is_some());
	let queries = set("query_id").map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| StoredQuery {
				query_id: int(rows, r, "query_id").unwrap_or(0),
				object: opt(rows, r, "object_name"),
				text: text(rows, r, "query_text"),
				plans: int(rows, r, "plans").unwrap_or(0),
				executions: int(rows, r, "executions").unwrap_or(0),
				total: float(rows, r, "total"),
				avg_duration_ms: float(rows, r, "avg_duration_ms"),
				avg_cpu_ms: float(rows, r, "avg_cpu_ms"),
				avg_reads: float(rows, r, "avg_reads"),
				last_execution: text(rows, r, "last_execution"),
				forced_plan: int(rows, r, "forced_plan_id"),
				regression: rows.column("recent_avg").map(|_| Regression {
					recent: float(rows, r, "recent_avg"),
					history: float(rows, r, "history_avg"),
					recent_executions: int(rows, r, "recent_executions").unwrap_or(0),
					history_executions: int(rows, r, "history_executions").unwrap_or(0),
				}),
			})
			.collect()
	});
	let flag = |column: &str| {
		set("available")
			.and_then(|s| s.rows.first().map(|r| (s, r)))
			.is_some_and(|(s, r)| s.column(column).is_some_and(|i| r[i].as_bool() == Some(true)))
	};
	let available = flag("available");
	let waits = available.then(|| {
		set("wait_category").map_or_else(Vec::new, |rows| {
			rows
				.rows
				.iter()
				.map(|r| WaitCategory {
					category: int(rows, r, "wait_category")
						.and_then(|c| i16::try_from(c).ok())
						.unwrap_or(-1),
					name: text(rows, r, "wait_category_desc"),
					total_ms: float(rows, r, "total_ms"),
					queries: int(rows, r, "queries").unwrap_or(0),
				})
				.collect()
		})
	});
	TopQueries {
		state,
		queries,
		waits,
		capturing_waits: flag("capturing"),
	}
}

pub(super) fn plans(sets: &[Rows]) -> Vec<StoredPlan> {
	sets.first().map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| StoredPlan {
				plan_id: int(rows, r, "plan_id").unwrap_or(0),
				forced: rows.column("is_forced").and_then(|i| r[i].as_bool()).unwrap_or(false),
				force_failures: int(rows, r, "force_failures").unwrap_or(0),
				last_force_failure: opt(rows, r, "last_force_failure").filter(|f| f != "NONE"),
				executions: int(rows, r, "executions").unwrap_or(0),
				avg_duration_ms: float(rows, r, "avg_duration_ms"),
				avg_cpu_ms: float(rows, r, "avg_cpu_ms"),
				avg_reads: float(rows, r, "avg_reads"),
				last_execution: opt(rows, r, "last_execution"),
				plan: opt(rows, r, "plan_xml").and_then(|xml| ssmw_showplan::parse(&xml).ok()),
			})
			.collect()
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn set(columns: &[&str], rows: Vec<Vec<Value>>) -> Rows {
		Rows {
			columns: columns.iter().map(|c| (*c).to_owned()).collect(),
			rows,
		}
	}

	fn state() -> Rows {
		set(
			&["state", "current_storage_mb", "max_storage_mb"],
			vec![vec![Value::Text("READ_WRITE".into()), Value::Int(1), Value::Int(100)]],
		)
	}

	fn categories() -> Rows {
		set(
			&["wait_category", "wait_category_desc", "total_ms", "queries"],
			vec![vec![
				Value::Int(3),
				Value::Text("Lock".into()),
				Value::Float(12.5),
				Value::Int(2),
			]],
		)
	}

	#[test]
	fn waits_only_where_query_store_keeps_them() {
		// SQL Server 2016: no wait statistics, whatever the (empty) category set says.
		let old = top(&[
			state(),
			set(
				&["available", "capturing"],
				vec![vec![Value::Bool(false), Value::Bool(false)]],
			),
			set(&["wait_category", "wait_category_desc", "total_ms", "queries"], vec![]),
		]);
		assert_eq!(old.waits, None);
		assert!(!old.capturing_waits && old.queries.is_empty());
		let new = top(&[
			state(),
			set(
				&["available", "capturing"],
				vec![vec![Value::Bool(true), Value::Bool(true)]],
			),
			categories(),
		]);
		assert_eq!(
			new.waits,
			Some(vec![WaitCategory {
				category: 3,
				name: "Lock".into(),
				total_ms: 12.5,
				queries: 2,
			}])
		);
		assert!(new.capturing_waits);
		// The other reports have no wait sets.
		assert_eq!(top(&[state()]).waits, None);
	}
}
