//! SQL Server Agent: jobs, their history, and starting / stopping them.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
	/// `uniqueidentifier` as text.
	pub id: String,
	pub name: String,
	pub enabled: bool,
	pub category: String,
	pub owner: String,
	pub description: String,
	/// Agent is working on it (executing, waiting for a thread, between retries, finishing).
	pub running: bool,
	/// `Executing`, `Waiting for thread`, `Between retries`, `Idle`, `Suspended`, `Performing completion actions`.
	pub status: String,
	/// The step running now: id and name.
	pub current_step: Option<(i32, String)>,
	/// `Succeeded`, `Failed`, `Canceled`, `Unknown`; `None` when it never ran.
	pub last_outcome: Option<String>,
	/// Server local time, `yyyy-mm-dd hh:mm:ss`.
	pub last_run: Option<String>,
	/// Known for runs since Agent started.
	pub last_duration_s: Option<i64>,
	/// `None` when the job is disabled or not scheduled.
	pub next_run: Option<String>,
}

/// One row of a job's history: the job's outcome (`step_id` 0) or a step's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRun {
	pub instance_id: i64,
	pub step_id: i32,
	pub step_name: String,
	pub outcome: String,
	pub run: String,
	pub duration_s: i64,
	pub message: String,
	pub retries: i32,
	pub sql_severity: i32,
	pub sql_message_id: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobAction {
	Start,
	Stop,
	Enable,
	Disable,
}

impl JobAction {
	pub const fn code(self) -> &'static str {
		match self {
			Self::Start => "start",
			Self::Stop => "stop",
			Self::Enable => "enable",
			Self::Disable => "disable",
		}
	}
}
/// What the Job page needs: the job (`None`: a new one) and what its fields pick from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "independent facts about the server and the reader"
)]
pub struct JobForm {
	pub job: Option<crate::metadata::JobDefinition>,
	pub categories: Vec<String>,
	pub operators: Vec<String>,
	/// A proxy and the subsystems it may run.
	pub proxies: Vec<(String, Vec<String>)>,
	/// The subsystems Agent has here (`TSQL`, `CmdExec`, `PowerShell`, …).
	pub subsystems: Vec<String>,
	pub databases: Vec<String>,
	pub logins: Vec<String>,
	pub linux: bool,
	pub managed_instance: bool,
	/// The login reading: a new job's owner.
	pub me: String,
	/// Every job's name: a new or renamed job can't take one.
	pub job_names: Vec<String>,
	/// The reader is sysadmin: only sysadmin changes others' jobs, a job's owner or a step's run-as user.
	pub sysadmin: bool,
	/// The reader owns the job.
	pub owned: bool,
	/// The job runs now: rewriting its steps would confuse the running instance's history.
	pub running: bool,
}

impl crate::metadata::JobDefinition {
	/// What has to be fixed before it can be saved.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		if self.name.trim().is_empty() {
			out.push("Give the job a name.".to_owned());
		} else if self.name.chars().count() > 128 {
			out.push("A job's name has at most 128 characters.".to_owned());
		}
		let mut names: Vec<String> = self.steps.iter().map(|s| s.name.trim().to_lowercase()).collect();
		if names.iter().any(String::is_empty) {
			out.push("Every step needs a name.".to_owned());
		}
		names.sort();
		if names.windows(2).any(|w| w[0] == w[1]) {
			out.push("Step names must differ.".to_owned());
		}
		let count = i32::try_from(self.steps.len()).unwrap_or(i32::MAX);
		for (i, s) in self.steps.iter().enumerate() {
			let id = i32::try_from(i).unwrap_or(0) + 1;
			for (action, target) in [
				(s.on_success_action, s.on_success_step),
				(s.on_fail_action, s.on_fail_step),
			] {
				if action == 4 && (target < 1 || target > count || target == id) {
					out.push(format!("{}: go to another step of this job.", s.name));
				}
				if action == 3 && id == count {
					out.push(format!("{}: the last step can't go on to a next one.", s.name));
				}
			}
			if s.command.as_deref().is_none_or(|c| c.trim().is_empty()) {
				out.push(format!("{}: give the step's command.", s.name));
			}
			if s.retry_attempts < 0 || s.retry_interval < 0 {
				out.push(format!("{}: retries can't be negative.", s.name));
			}
			if s.output_file.as_deref().is_some_and(|f| f.chars().count() > 200) {
				out.push(format!("{}: an output file's path has at most 200 characters.", s.name));
			}
		}
		if !self.steps.is_empty() && (self.start_step_id < 1 || self.start_step_id > count) {
			out.push("Pick the step the job starts with.".to_owned());
		}
		for s in &self.schedules {
			if s.name.trim().is_empty() {
				out.push("Every schedule needs a name.".to_owned());
			}
			if s.freq_type == 8 && s.freq_interval == 0 {
				out.push(format!("{}: pick the days it runs on.", s.name));
			}
			if s.freq_subday_type == 2 && s.freq_subday_interval < 10 {
				out.push(format!("{}: every 10 seconds at the most.", s.name));
			}
			if s.active_end_date < s.active_start_date {
				out.push(format!("{}: it ends before it starts.", s.name));
			}
		}
		for (level, operator, problem) in [
			(
				self.notify.email,
				&self.notify.email_operator,
				"Pick the operator to e-mail.",
			),
			(
				self.notify.page,
				&self.notify.page_operator,
				"Pick the operator to page.",
			),
		] {
			if level != 0 && operator.as_deref().is_none_or(str::is_empty) {
				out.push(problem.to_owned());
			}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use crate::metadata::{JobDefinition, JobSchedule, JobStep};

	fn step(name: &str) -> JobStep {
		JobStep {
			name: name.into(),
			subsystem: "TSQL".into(),
			command: Some("SELECT 1;".into()),
			on_success_action: 1,
			on_fail_action: 2,
			..JobStep::default()
		}
	}

	#[test]
	fn a_sound_job_has_no_problems() {
		let job = JobDefinition {
			name: "Nightly".into(),
			start_step_id: 1,
			steps: vec![step("One")],
			..JobDefinition::default()
		};
		assert!(job.problems().is_empty(), "{:?}", job.problems());
	}

	#[test]
	fn broken_steps_and_schedules_are_named() {
		let mut first = step("One");
		first.on_success_action = 4;
		first.on_success_step = 1;
		let mut last = step("one");
		last.on_success_action = 3;
		last.command = None;
		let weekly = JobSchedule {
			name: "Weekly".into(),
			freq_type: 8,
			..JobSchedule::default()
		};
		let mut job = JobDefinition {
			name: String::new(),
			start_step_id: 5,
			steps: vec![first, last],
			schedules: vec![weekly],
			..JobDefinition::default()
		};
		job.notify.email = 2;
		let problems = job.problems();
		for wanted in [
			"Give the job a name.",
			"Step names must differ.",
			"One: go to another step of this job.",
			"one: the last step can't go on to a next one.",
			"one: give the step's command.",
			"Pick the step the job starts with.",
			"Weekly: pick the days it runs on.",
			"Pick the operator to e-mail.",
		] {
			assert!(
				problems.iter().any(|p| p == wanted),
				"{wanted} missing from {problems:?}"
			);
		}
	}
}
