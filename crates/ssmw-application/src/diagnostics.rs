//! How the server runs: Activity Monitor (sessions, counters, live plans, kill), Query Store and the standard
//! reports.

use std::sync::Arc;

use ssmw_domain::activity::{KillOutcome, Locks, Processes, ServerStats};
use ssmw_domain::identity::Permission;
use ssmw_domain::plan::Plan;
use ssmw_domain::querystore::{Metric, Report, StoredPlan, TopQueries};
use ssmw_domain::reports::{CacheRank, CachedQueries, DiskUsage, IndexReport, ServerReport, ServerReportData};

use crate::Result;
use crate::audit::TARGET as AUDIT;
use crate::connections::ConnectionId;
use crate::ports::ServerDiagnostics;
use crate::scope::{CallScope, HEAVY, QUICK};

pub struct Diagnostics {
	server: Arc<dyn ServerDiagnostics>,
}

impl std::fmt::Debug for Diagnostics {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Diagnostics")
	}
}

impl Diagnostics {
	pub fn new(server: Arc<dyn ServerDiagnostics>) -> Self {
		Self { server }
	}

	/// User sessions and what they run (Activity Monitor).
	pub async fn processes(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Processes> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.server.processes(&mut *session)).await
	}

	/// The server's locks (Activity Monitor).
	pub async fn locks(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Locks> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.server.locks(&mut *session)).await
	}

	/// Server-wide counters for Activity Monitor; `expensive` adds the recent expensive queries (a plan cache scan).
	pub async fn server_stats(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		expensive: bool,
	) -> Result<ServerStats> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(QUICK, self.server.server_stats(&mut *session, expensive))
			.await
	}

	/// A running request's plan with its counters so far.
	pub async fn live_plan(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		session_id: i32,
	) -> Result<Option<Plan>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.server.live_plan(&mut *session, session_id)).await
	}

	/// Kills a user session (audited).
	pub async fn kill_session(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		session_id: i32,
		login_time: &str,
	) -> Result<KillOutcome> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		let kill = self.server.kill_session(&mut *session, session_id, login_time);
		let outcome = scope.run(QUICK, kill).await?;
		tracing::info!(target: AUDIT, user = scope.user(), connection, session_id, outcome = ?outcome, "session kill");
		Ok(outcome)
	}

	/// A Query Store report (the most expensive queries, the regressed ones, …), 1 to 720 hours back.
	pub async fn top_queries(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		report: Report,
		metric: Metric,
		hours: u32,
	) -> Result<TopQueries> {
		let mut session = scope
			.session_in(connection, Permission::Operate, Some(database))
			.await?;
		let top = self
			.server
			.top_queries(&mut *session, database, report, metric, hours.clamp(1, 720));
		scope.run(HEAVY, top).await
	}

	/// A Query Store query's plans, with statistics over the same window as [`Self::top_queries`].
	pub async fn query_plans(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		query_id: i64,
		hours: u32,
	) -> Result<Vec<StoredPlan>> {
		let mut session = scope
			.session_in(connection, Permission::Operate, Some(database))
			.await?;
		let plans = self
			.server
			.query_plans(&mut *session, database, query_id, hours.clamp(1, 720));
		scope.run(HEAVY, plans).await
	}

	/// Forces or unforces a plan (audited).
	pub async fn force_plan(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		query_id: i64,
		plan_id: i64,
		force: bool,
	) -> Result<()> {
		let mut session = scope
			.session_in(connection, Permission::Operate, Some(database))
			.await?;
		let forcing = self
			.server
			.force_plan(&mut *session, database, query_id, plan_id, force);
		scope.run(QUICK, forcing).await?;
		tracing::info!(target: AUDIT, user = scope.user(), connection, database, query_id, plan_id, force, "query store plan forcing");
		Ok(())
	}

	/// The plan cache's top statements: everyone's queries, so only for those who operate the server.
	pub async fn cached_queries(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		rank: CacheRank,
	) -> Result<CachedQueries> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(HEAVY, self.server.cached_queries(&mut *session, rank)).await
	}

	/// The Server reports page's other reports (dashboard, memory, schema changes): server-wide state, so only for
	/// those who operate the server.
	pub async fn server_report(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		report: ServerReport,
	) -> Result<ServerReportData> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(HEAVY, self.server.server_report(&mut *session, report)).await
	}

	/// The Extended Events Session page's data (`name: None`: a new session; changes run as a script in a query
	/// window). Events and actions are server state, so only for those who operate the server.
	pub async fn xe_session_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		name: Option<&str>,
	) -> Result<ssmw_domain::xevents::XeSessionForm> {
		if let Some(n) = name {
			check_session_name(n)?;
		}
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.server.xe_session_form(&mut *session, name)).await
	}

	/// What a session's event files or ring buffer keep (query texts, logins …: operators only).
	pub async fn xe_read(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		name: &str,
		read: &ssmw_domain::xevents::XeRead,
	) -> Result<ssmw_domain::xevents::XeEventBatch> {
		check_session_name(name)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(HEAVY, self.server.xe_read(&mut *session, name, read)).await
	}

	/// Starts or stops an Extended Events session (audited).
	pub async fn xe_state(&self, scope: &CallScope<'_>, connection: ConnectionId, name: &str, start: bool) -> Result<()> {
		check_session_name(name)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(QUICK, self.server.xe_state(&mut *session, name, start))
			.await?;
		tracing::info!(target: AUDIT, user = scope.user(), connection, session = name, start, "extended events session state");
		Ok(())
	}

	/// Disk Usage report (any role: it only reads sizes).
	pub async fn disk_usage(&self, scope: &CallScope<'_>, connection: ConnectionId, database: &str) -> Result<DiskUsage> {
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope.run(HEAVY, self.server.disk_usage(&mut *session, database)).await
	}

	/// Index usage, and fragmentation when asked — measuring that reads every index, so only for those who operate
	/// the server.
	pub async fn index_stats(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		fragmentation: bool,
	) -> Result<IndexReport> {
		let needs = if fragmentation {
			Permission::Operate
		} else {
			Permission::Browse
		};
		let mut session = scope.session_in(connection, needs, Some(database)).await?;
		scope
			.run(HEAVY, self.server.index_stats(&mut *session, database, fragmentation))
			.await
	}
}

/// An Extended Events session's name: a `sysname` (at most 128 characters, no control characters).
fn check_session_name(name: &str) -> Result<()> {
	if name.is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
		return Err(crate::Error::Invalid("not an Extended Events session's name".into()));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use async_trait::async_trait;
	use ssmw_domain::identity::Role;
	use tokio_util::sync::CancellationToken;

	use super::*;
	use crate::Error;
	use crate::ports::SqlSession;
	use crate::scope::testing::tab;

	/// Answers the reports, never answers the monitors.
	struct Stuck;

	#[async_trait]
	impl ServerDiagnostics for Stuck {
		async fn processes(&self, _: &mut dyn SqlSession) -> Result<Processes> {
			std::future::pending().await
		}
		async fn server_stats(&self, _: &mut dyn SqlSession, _: bool) -> Result<ServerStats> {
			std::future::pending().await
		}
		async fn locks(&self, _: &mut dyn SqlSession) -> Result<Locks> {
			std::future::pending().await
		}
		async fn live_plan(&self, _: &mut dyn SqlSession, _: i32) -> Result<Option<Plan>> {
			Ok(None)
		}
		async fn kill_session(&self, _: &mut dyn SqlSession, _: i32, _: &str) -> Result<KillOutcome> {
			std::future::pending().await
		}
		async fn top_queries(&self, _: &mut dyn SqlSession, _: &str, _: Report, _: Metric, _: u32) -> Result<TopQueries> {
			std::future::pending().await
		}
		async fn query_plans(&self, _: &mut dyn SqlSession, _: &str, _: i64, _: u32) -> Result<Vec<StoredPlan>> {
			Ok(Vec::new())
		}
		async fn force_plan(&self, _: &mut dyn SqlSession, _: &str, _: i64, _: i64, _: bool) -> Result<()> {
			Ok(())
		}
		async fn disk_usage(&self, _: &mut dyn SqlSession, _: &str) -> Result<DiskUsage> {
			Ok(DiskUsage::default())
		}
		async fn index_stats(&self, _: &mut dyn SqlSession, _: &str, _: bool) -> Result<IndexReport> {
			Ok(IndexReport::default())
		}
		async fn cached_queries(&self, _: &mut dyn SqlSession, _: CacheRank) -> Result<CachedQueries> {
			Ok(CachedQueries::default())
		}
		async fn server_report(&self, _: &mut dyn SqlSession, _: ServerReport) -> Result<ServerReportData> {
			Ok(ServerReportData::SchemaChanges(
				ssmw_domain::reports::SchemaChanges::default(),
			))
		}
		async fn xe_session_form(
			&self,
			_: &mut dyn SqlSession,
			_: Option<&str>,
		) -> Result<ssmw_domain::xevents::XeSessionForm> {
			Ok(ssmw_domain::xevents::XeSessionForm::default())
		}
		async fn xe_read(
			&self,
			_: &mut dyn SqlSession,
			_: &str,
			_: &ssmw_domain::xevents::XeRead,
		) -> Result<ssmw_domain::xevents::XeEventBatch> {
			Ok(ssmw_domain::xevents::XeEventBatch::default())
		}
		async fn xe_state(&self, _: &mut dyn SqlSession, _: &str, _: bool) -> Result<()> {
			Ok(())
		}
	}

	#[tokio::test]
	async fn readers_get_the_size_reports_and_nothing_that_steers_the_server() {
		let (workspace, connection) = tab(Role::Reader).await;
		let cancel = CancellationToken::new();
		let scope = CallScope::new(&workspace, &cancel);
		let d = Diagnostics::new(Arc::new(Stuck));
		assert!(d.disk_usage(&scope, connection, "db").await.is_ok());
		assert!(d.index_stats(&scope, connection, "db", false).await.is_ok());
		let forbidden = |r: Result<()>| matches!(r, Err(Error::Forbidden));
		assert!(forbidden(d.index_stats(&scope, connection, "db", true).await.map(drop)));
		assert!(forbidden(d.processes(&scope, connection).await.map(drop)));
		assert!(forbidden(d.locks(&scope, connection).await.map(drop)));
		assert!(forbidden(
			d.cached_queries(&scope, connection, CacheRank::TotalCpu)
				.await
				.map(drop)
		));
		assert!(forbidden(
			d.server_report(&scope, connection, ServerReport::Dashboard)
				.await
				.map(drop)
		));
		assert!(forbidden(d.server_stats(&scope, connection, false).await.map(drop)));
		assert!(forbidden(d.live_plan(&scope, connection, 51).await.map(drop)));
		assert!(forbidden(d.kill_session(&scope, connection, 51, "t").await.map(drop)));
		assert!(forbidden(
			d.top_queries(&scope, connection, "db", Report::Top, Metric::Duration, 1)
				.await
				.map(drop)
		));
		assert!(forbidden(d.query_plans(&scope, connection, "db", 1, 1).await.map(drop)));
		assert!(forbidden(
			d.force_plan(&scope, connection, "db", 1, 1, true).await.map(drop)
		));
		assert!(forbidden(d.xe_session_form(&scope, connection, None).await.map(drop)));
		let read = ssmw_domain::xevents::XeRead::RingBuffer;
		assert!(forbidden(d.xe_read(&scope, connection, "s", &read).await.map(drop)));
		assert!(forbidden(d.xe_state(&scope, connection, "s", true).await));
	}

	#[tokio::test(start_paused = true)]
	async fn a_stuck_monitor_times_out_and_the_tree_keeps_working() {
		let (workspace, connection) = tab(Role::Operator).await;
		let cancel = CancellationToken::new();
		let scope = CallScope::new(&workspace, &cancel);
		let d = Diagnostics::new(Arc::new(Stuck));
		// Two monitors hang on the server at once…
		let (a, b) = tokio::join!(d.processes(&scope, connection), async {
			// …and meanwhile another call still gets a session and its answer.
			let report = d.disk_usage(&scope, connection, "db").await;
			(report, d.server_stats(&scope, connection, true).await)
		});
		assert!(matches!(a, Err(Error::Timeout(_))));
		assert!(b.0.is_ok(), "not stuck behind the monitors");
		assert!(matches!(b.1, Err(Error::Timeout(_))));
	}

	#[tokio::test]
	async fn cancelling_stops_a_running_call() {
		let (workspace, connection) = tab(Role::Operator).await;
		let cancel = CancellationToken::new();
		let scope = CallScope::new(&workspace, &cancel);
		let d = Diagnostics::new(Arc::new(Stuck));
		let stop = async {
			tokio::time::sleep(std::time::Duration::from_millis(20)).await;
			cancel.cancel();
		};
		let (result, ()) = tokio::join!(
			d.top_queries(&scope, connection, "db", Report::Top, Metric::Duration, 1),
			stop
		);
		assert!(matches!(result, Err(Error::Cancelled)));
	}
}
