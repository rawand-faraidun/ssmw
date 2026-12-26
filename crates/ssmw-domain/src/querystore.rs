//! Query Store: a database's most expensive queries, the ones that got slower, their plans, and forcing one.

use serde::{Deserialize, Serialize};

use crate::plan::Plan;

/// What Top Resource Consuming Queries ranks by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Metric {
	#[default]
	Duration,
	Cpu,
	/// Logical reads (pages).
	Reads,
}

impl Metric {
	pub const fn code(self) -> &'static str {
		match self {
			Self::Duration => "duration",
			Self::Cpu => "cpu",
			Self::Reads => "reads",
		}
	}
}

/// Which queries a Query Store report lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Report {
	/// The highest totals of the metric in the window (Top Resource Consuming Queries).
	#[default]
	Top,
	/// Those whose average got worse in the window than in the history before it (Regressed Queries).
	Regressed,
	/// Those with a forced plan, whether they ran in the window or not (Queries With Forced Plans).
	Forced,
	/// One query by its id (Tracked Queries).
	Tracked { query_id: i64 },
	/// What queries waited on, by wait category (Query Wait Statistics), and with a category the queries that waited
	/// on it most. SQL Server 2017 and later.
	Waits { category: Option<i16> },
}

impl Report {
	/// The history a regression is measured against, ending where the window starts: a week, or four windows when
	/// that is longer.
	pub const fn history_hours(window_hours: u32) -> u32 {
		let four = window_hours.saturating_mul(4);
		if four > 168 { four } else { 168 }
	}
}

/// How a regressed query's average moved, in the metric's unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Regression {
	/// Average in the window.
	pub recent: f64,
	/// Average in the history before it.
	pub history: f64,
	pub recent_executions: i64,
	pub history_executions: i64,
}

impl Regression {
	/// How many times worse (`None` when the history average is 0).
	pub fn ratio(&self) -> Option<f64> {
		(self.history > 0.0).then(|| self.recent / self.history)
	}

	/// The work the regression added in the window: the growth of the average times the recent executions — what the
	/// Regressed report ranks by, so a one-off slow run doesn't outrank a small regression that runs all day.
	pub fn extra(&self) -> f64 {
		#[allow(clippy::cast_precision_loss, reason = "an execution count")]
		let n = self.recent_executions as f64;
		(self.recent - self.history) * n
	}
}

/// Query Store's state in the database.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QueryStoreState {
	/// `OFF`, `READ_ONLY`, `READ_WRITE`, `ERROR`.
	pub state: String,
	pub current_storage_mb: i64,
	pub max_storage_mb: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredQuery {
	pub query_id: i64,
	/// `schema.module` for statements in procedures, functions and triggers.
	pub object: Option<String>,
	pub text: String,
	pub plans: i64,
	pub executions: i64,
	/// In the metric's unit (ms, or pages).
	pub total: f64,
	pub avg_duration_ms: f64,
	pub avg_cpu_ms: f64,
	pub avg_reads: f64,
	/// UTC.
	pub last_execution: String,
	pub forced_plan: Option<i64>,
	/// For [`Report::Regressed`].
	pub regression: Option<Regression>,
}

/// One of Query Store's wait categories (`sys.query_store_wait_stats.wait_category`) over the window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaitCategory {
	pub category: i16,
	/// `wait_category_desc`, in English.
	pub name: String,
	pub total_ms: f64,
	/// Queries that waited on it.
	pub queries: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TopQueries {
	pub state: QueryStoreState,
	/// For [`Report::Waits`], the queries that waited most on its category: `total` is their wait in it (ms).
	pub queries: Vec<StoredQuery>,
	/// For [`Report::Waits`]: every category that was waited on, most first. `None` where Query Store keeps no wait
	/// statistics (before SQL Server 2017).
	pub waits: Option<Vec<WaitCategory>>,
	/// For [`Report::Waits`]: whether Query Store is capturing wait statistics now (`WAIT_STATS_CAPTURE_MODE = ON`);
	/// when it isn't, the list holds only what it captured before.
	pub capturing_waits: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredPlan {
	pub plan_id: i64,
	pub forced: bool,
	pub force_failures: i64,
	pub last_force_failure: Option<String>,
	pub executions: i64,
	pub avg_duration_ms: f64,
	pub avg_cpu_ms: f64,
	pub avg_reads: f64,
	pub last_execution: Option<String>,
	/// The plan, when its XML could be read.
	pub plan: Option<Plan>,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn history_and_ratio() {
		assert_eq!(Report::history_hours(1), 168);
		assert_eq!(Report::history_hours(168), 672);
		let r = Regression {
			recent: 30.0,
			history: 10.0,
			recent_executions: 5,
			history_executions: 50,
		};
		assert_eq!(r.ratio(), Some(3.0));
		assert_eq!(Regression { history: 0.0, ..r }.ratio(), None);
		assert!((r.extra() - 100.0).abs() < f64::EPSILON);
	}
}
