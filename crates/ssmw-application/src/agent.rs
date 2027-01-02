//! SQL Server Agent: the job activity monitor and job control.

use std::sync::Arc;

use ssmw_domain::agent::{Job, JobAction, JobRun};
use ssmw_domain::identity::Permission;

use crate::audit::TARGET as AUDIT;
use crate::connections::ConnectionId;
use crate::ports::AgentJobs;
use crate::scope::{CallScope, QUICK};
use crate::{Error, Result};

pub struct Agent {
	jobs: Arc<dyn AgentJobs>,
}

impl std::fmt::Debug for Agent {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Agent")
	}
}

impl Agent {
	pub fn new(jobs: Arc<dyn AgentJobs>) -> Self {
		Self { jobs }
	}

	/// Whether SQL Server Agent runs (`None`: this login can't tell).
	pub async fn running(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Option<bool>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.agent_running(&mut *session)).await
	}

	/// The jobs with what they are doing now.
	pub async fn jobs(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Vec<Job>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.jobs(&mut *session)).await
	}

	/// A job's history.
	pub async fn job_history(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		job_id: &str,
	) -> Result<Vec<JobRun>> {
		scope.require(Permission::Operate)?;
		check_job_id(job_id)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.job_history(&mut *session, job_id)).await
	}

	/// Starts, stops, enables or disables a job (audited).
	pub async fn control_job(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		job_id: &str,
		action: JobAction,
		step: Option<&str>,
	) -> Result<()> {
		scope.require(Permission::Operate)?;
		check_job_id(job_id)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		let result = scope
			.run(QUICK, self.jobs.control_job(&mut *session, job_id, action, step))
			.await;
		tracing::info!(target: AUDIT, user = scope.user(), connection, job_id, action = action.code(), ok = result.is_ok(), "agent job");
		result
	}

	/// The Job page's data (`job_id: None`: a new job; changes run as a script in a query window).
	pub async fn job_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		job_id: Option<&str>,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent::JobForm> {
		scope.require(Permission::Operate)?;
		job_id.map_or(Ok(()), check_job_id)?;
		if name.is_some_and(|n| n.chars().count() > 128) {
			return Err(Error::Invalid("A job's name has at most 128 characters.".into()));
		}
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.job_form(&mut *session, job_id, name)).await
	}

	/// A job's steps (Start at Step).
	pub async fn job_steps(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		job_id: &str,
	) -> Result<Vec<(i32, String)>> {
		scope.require(Permission::Operate)?;
		check_job_id(job_id)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.job_steps(&mut *session, job_id)).await
	}

	/// The Operator page's data (`name: None`: a new operator; changes run as a script in a query window).
	pub async fn operator_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::OperatorForm> {
		scope.require(Permission::Operate)?;
		check_name(name)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.operator_form(&mut *session, name)).await
	}

	/// The Alert page's data (`name: None`: a new alert).
	pub async fn alert_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::AlertForm> {
		scope.require(Permission::Operate)?;
		check_name(name)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.alert_form(&mut *session, name)).await
	}

	/// The Proxy page's data (`name: None`: a new proxy).
	pub async fn proxy_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::ProxyForm> {
		scope.require(Permission::Operate)?;
		check_name(name)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.jobs.proxy_form(&mut *session, name)).await
	}
}

/// An Agent object's name: a `sysname` (at most 128 characters, no control characters).
fn check_name(name: Option<&str>) -> Result<()> {
	match name {
		Some(n) if n.is_empty() || n.chars().count() > 128 || n.chars().any(char::is_control) => {
			Err(Error::Invalid("not a name SQL Server Agent takes".into()))
		}
		_ => Ok(()),
	}
}

/// A job id is a GUID (`8-4-4-4-12` hex digits).
fn check_job_id(id: &str) -> Result<()> {
	let groups: Vec<&str> = id.split('-').collect();
	let lengths = [8, 4, 4, 4, 12];
	if groups.len() == 5
		&& groups
			.iter()
			.zip(lengths)
			.all(|(g, n)| g.len() == n && g.chars().all(|c| c.is_ascii_hexdigit()))
	{
		Ok(())
	} else {
		Err(crate::Error::Invalid("not a job id".into()))
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn job_ids_are_guids() {
		assert!(super::check_job_id("6f9619ff-8b86-d011-b42d-00c04fc964ff").is_ok());
		assert!(super::check_job_id("6F9619FF-8B86-D011-B42D-00C04FC964FF").is_ok());
		for bad in [
			"",
			"6f9619ff8b86d011b42d00c04fc964ff",
			"6f9619ff-8b86-d011-b42d-00c04fc964f'",
			"x",
		] {
			assert!(super::check_job_id(bad).is_err(), "{bad}");
		}
	}
}
