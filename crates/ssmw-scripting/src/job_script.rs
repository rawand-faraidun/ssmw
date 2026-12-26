//! Script Job As CREATE / DROP: the msdb procedures SSMS's script calls, in one transaction that rolls back on the
//! first failure. DROP and CREATE drops the old job in that transaction too, so a failed create keeps it (SSMS drops
//! it first, in its own batch). Net send notifications (gone since SQL Server 2012) aren't scripted.

use std::fmt::Write as _;

use ssmw_domain::metadata::{JobDefinition, JobSchedule, JobStep, ScriptAction};
use ssmw_tsql::quote_string;

use crate::principal::ObjectScriptError;

/// After each procedure call: leave on the first failure.
const CHECK: &str = "IF @@ERROR <> 0 OR @ReturnCode <> 0 GOTO QuitWithRollback;\n";

/// The script for a job (without `USE [msdb]`), ending in `GO`.
pub(crate) fn job(j: &JobDefinition, action: ScriptAction) -> Result<String, ObjectScriptError> {
	if j.multi_server {
		return Err(ObjectScriptError::Unsupported(format!(
			"job {}: multiserver jobs",
			j.name
		)));
	}
	let name = quote_string(&j.name);
	let exists = format!("IF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs_view WHERE name = {name})");
	let delete = format!("msdb.dbo.sp_delete_job @job_name = {name}, @delete_unused_schedule = 1;");
	if !action.creates() {
		return Ok(format!("{exists}\n\tEXEC {delete}\nGO\n"));
	}
	let mut create = String::new();
	if j.owner.is_none() {
		create.push_str("-- The job's owner has no login any more: the login running this script will own it.\n");
	}
	if action.drops() {
		let _ = writeln!(
			create,
			"DECLARE @oldJobId uniqueidentifier = (SELECT job_id FROM msdb.dbo.sysjobs_view WHERE name = {name});"
		);
	}
	create.push_str("BEGIN TRANSACTION;\nDECLARE @ReturnCode int = 0;\n");
	if action.drops() {
		let _ = write!(
			create,
			"{exists}\nBEGIN\n\tEXEC @ReturnCode = {delete}\n\t{CHECK}END;\n"
		);
	}
	if let Some(category) = &j.category {
		let category = quote_string(category);
		let _ = write!(
			create,
			"IF NOT EXISTS (SELECT 1 FROM msdb.dbo.syscategories WHERE name = {category} AND category_class = 1)\n\
			 BEGIN\n\
			 \tEXEC @ReturnCode = msdb.dbo.sp_add_category @class = N'JOB', @type = N'LOCAL', @name = {category};\n\
			 \t{CHECK}\
			 END;\n"
		);
	}
	create.push_str("DECLARE @jobId binary(16);\n");
	call(&mut create, "sp_add_job", &job_params(j, name));
	for step in &j.steps {
		call(&mut create, "sp_add_jobstep", &step_params(step));
	}
	if !j.steps.is_empty() {
		call(
			&mut create,
			"sp_update_job",
			&[
				("job_id", "@jobId".to_owned()),
				("start_step_id", j.start_step_id.to_string()),
			],
		);
	}
	for schedule in &j.schedules {
		call(&mut create, "sp_add_jobschedule", &schedule_params(schedule));
	}
	if j.on_local_server {
		call(
			&mut create,
			"sp_add_jobserver",
			&[
				("job_id", "@jobId".to_owned()),
				("server_name", "N'(local)'".to_owned()),
			],
		);
	}
	create
		.push_str("COMMIT TRANSACTION;\nGOTO EndSave;\nQuitWithRollback:\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n");
	if action.drops() {
		// sp_delete_job told Agent the old job was gone before the rollback brought it back.
		create.push_str(
			"\tIF @oldJobId IS NOT NULL AND EXISTS (SELECT 1 FROM msdb.dbo.sysjobs_view WHERE job_id = @oldJobId)\n\
			 \t\tEXEC msdb.dbo.sp_sqlagent_notify @op_type = N'J', @job_id = @oldJobId, @action_type = N'U';\n",
		);
	}
	create.push_str("EndSave:\nGO\n");
	Ok(create)
}

/// `sp_add_job`'s parameters.
fn job_params(j: &JobDefinition, name: String) -> Vec<(&'static str, String)> {
	let mut add = vec![
		("job_name", name),
		("enabled", u8::from(j.enabled).to_string()),
		("notify_level_eventlog", j.notify.eventlog.to_string()),
		("notify_level_email", j.notify.email.to_string()),
		("notify_level_page", j.notify.page.to_string()),
		("delete_level", j.delete_level.to_string()),
	];
	let texts = [
		("description", &j.description),
		("category_name", &j.category),
		("owner_login_name", &j.owner),
		// An operator with level 0 (never) is refused (error 14266).
		(
			"notify_email_operator_name",
			if j.notify.email == 0 {
				&None
			} else {
				&j.notify.email_operator
			},
		),
		(
			"notify_page_operator_name",
			if j.notify.page == 0 {
				&None
			} else {
				&j.notify.page_operator
			},
		),
	];
	add.extend(
		texts
			.into_iter()
			.filter_map(|(p, v)| Some((p, quote_string(v.as_ref()?)))),
	);
	add.push(("job_id", "@jobId OUTPUT".to_owned()));
	add
}

/// `EXEC @ReturnCode = msdb.dbo.<procedure> @a = …,` one parameter a line, then the check.
fn call(out: &mut String, procedure: &str, params: &[(&str, String)]) {
	let _ = write!(out, "EXEC @ReturnCode = msdb.dbo.{procedure}");
	for (i, (name, value)) in params.iter().enumerate() {
		let _ = write!(out, "{}@{name} = {value}", if i == 0 { " " } else { ",\n\t" });
	}
	out.push_str(";\n");
	out.push_str(CHECK);
}

fn step_params(s: &JobStep) -> Vec<(&'static str, String)> {
	let mut params = vec![
		("job_id", "@jobId".to_owned()),
		("step_name", quote_string(&s.name)),
		("step_id", s.id.to_string()),
		("subsystem", quote_string(&s.subsystem)),
		("cmdexec_success_code", s.success_code.to_string()),
		("on_success_action", s.on_success_action.to_string()),
		("on_success_step_id", s.on_success_step.to_string()),
		("on_fail_action", s.on_fail_action.to_string()),
		("on_fail_step_id", s.on_fail_step.to_string()),
		("retry_attempts", s.retry_attempts.to_string()),
		("retry_interval", s.retry_interval.to_string()),
		("os_run_priority", s.os_run_priority.to_string()),
		("flags", s.flags.to_string()),
	];
	let texts = [
		("command", &s.command),
		("database_name", &s.database),
		("database_user_name", &s.database_user),
		("output_file_name", &s.output_file),
		("proxy_name", &s.proxy),
		("server", &s.server),
	];
	params.extend(
		texts
			.into_iter()
			.filter_map(|(p, v)| Some((p, quote_string(v.as_ref()?)))),
	);
	params
}

fn schedule_params(s: &JobSchedule) -> Vec<(&'static str, String)> {
	[
		("job_id", "@jobId".to_owned()),
		("name", quote_string(&s.name)),
		("enabled", u8::from(s.enabled).to_string()),
		("freq_type", s.freq_type.to_string()),
		("freq_interval", s.freq_interval.to_string()),
		("freq_subday_type", s.freq_subday_type.to_string()),
		("freq_subday_interval", s.freq_subday_interval.to_string()),
		("freq_relative_interval", s.freq_relative_interval.to_string()),
		("freq_recurrence_factor", s.freq_recurrence_factor.to_string()),
		("active_start_date", s.active_start_date.to_string()),
		("active_end_date", s.active_end_date.to_string()),
		("active_start_time", s.active_start_time.to_string()),
		("active_end_time", s.active_end_time.to_string()),
	]
	.into_iter()
	// The same schedule again: one shared with other jobs stays shared (a new one has no uid yet).
	.chain((!s.uid.is_empty()).then(|| ("schedule_uid", quote_string(&s.uid))))
	.collect()
}

/// `sp_update_schedule`'s parameters for a schedule changed in place.
fn schedule_update(s: &JobSchedule) -> Vec<(&'static str, String)> {
	vec![
		("schedule_id", s.id.to_string()),
		("new_name", quote_string(&s.name)),
		("enabled", u8::from(s.enabled).to_string()),
		("freq_type", s.freq_type.to_string()),
		("freq_interval", s.freq_interval.to_string()),
		("freq_subday_type", s.freq_subday_type.to_string()),
		("freq_subday_interval", s.freq_subday_interval.to_string()),
		("freq_relative_interval", s.freq_relative_interval.to_string()),
		("freq_recurrence_factor", s.freq_recurrence_factor.to_string()),
		("active_start_date", s.active_start_date.to_string()),
		("active_end_date", s.active_end_date.to_string()),
		("active_start_time", s.active_start_time.to_string()),
		("active_end_time", s.active_end_time.to_string()),
	]
}

/// The Job page's save: a new job as Script As CREATE has it, or the calls that change `before` into `after`, in one
/// transaction that rolls back on the first failure and refuses a job changed since it was read. Steps that changed
/// at all are deleted and added again in order (their history keeps the old numbers); schedules change in place, by
/// id — a shared one for every job that has it. Empty when nothing changed. Call
/// [`JobDefinition::problems`](ssmw_domain::metadata::JobDefinition::problems) first.
#[allow(clippy::too_many_lines, reason = "the calls in the order they run")]
/// `sp_update_jobstep`'s parameters: every value, an empty one cleared with `N''` (`NULL` keeps the stored one).
fn step_update(s: &JobStep) -> Vec<(&'static str, String)> {
	let text = |v: &Option<String>| v.as_deref().map_or_else(|| "N''".to_owned(), quote_string);
	vec![
		("job_id", "@jobId".to_owned()),
		("step_id", s.id.to_string()),
		("step_name", quote_string(&s.name)),
		("subsystem", quote_string(&s.subsystem)),
		("command", text(&s.command)),
		("cmdexec_success_code", s.success_code.to_string()),
		("on_success_action", s.on_success_action.to_string()),
		("on_success_step_id", s.on_success_step.to_string()),
		("on_fail_action", s.on_fail_action.to_string()),
		("on_fail_step_id", s.on_fail_step.to_string()),
		("server", text(&s.server)),
		("database_name", text(&s.database)),
		("database_user_name", text(&s.database_user)),
		("retry_attempts", s.retry_attempts.to_string()),
		("retry_interval", s.retry_interval.to_string()),
		("os_run_priority", s.os_run_priority.to_string()),
		("output_file_name", text(&s.output_file)),
		("flags", s.flags.to_string()),
		("proxy_name", text(&s.proxy)),
	]
}

/// The steps from `was` to `now` (both numbered 1, 2, …), keeping what stays: a step changed in place is updated
/// (its history, logs and last run kept), steps past the new end are deleted (highest first, so none moves) and new
/// ones added at the end. When a changed step would take the name another one still has, the steps from the first
/// change on are deleted and added again instead; earlier steps that go to one of them get their flow back.
fn steps_save(out: &mut String, was: &[JobStep], now: &[JobStep]) {
	let common = was.len().min(now.len());
	let same_name = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
	// A changed or new step taking the name a kept step has (or had, until it is updated in turn).
	let clash = now.iter().enumerate().any(|(i, n)| {
		(i >= common || *n != was[i])
			&& was[..common]
				.iter()
				.enumerate()
				.any(|(j, w)| j != i && same_name(&w.name, &n.name))
	});
	let first = if clash {
		(0..common).find(|i| now[*i] != was[*i]).unwrap_or(common)
	} else {
		common
	};
	let delete = |out: &mut String, id: usize| {
		call(
			out,
			"sp_delete_jobstep",
			&[("job_id", "@jobId".to_owned()), ("step_id", id.to_string())],
		);
	};
	for id in (first + 1..=was.len()).rev() {
		delete(out, id);
	}
	for i in 0..first {
		if now[i] != was[i] {
			call(out, "sp_update_jobstep", &step_update(&now[i]));
		}
	}
	for step in &now[first..] {
		call(out, "sp_add_jobstep", &step_params(step));
	}
	// A delete turns a go-to to the deleted step into a quit: the steps kept that go to a re-added one get it back.
	let first_id = i32::try_from(first).unwrap_or(i32::MAX);
	for (i, step) in now[..first].iter().enumerate() {
		let goes_past = |action: i32, target: i32| action == 4 && target > first_id;
		if now[i] == was[i]
			&& (goes_past(step.on_success_action, step.on_success_step) || goes_past(step.on_fail_action, step.on_fail_step))
		{
			call(
				out,
				"sp_update_jobstep",
				&[
					("job_id", "@jobId".to_owned()),
					("step_id", step.id.to_string()),
					("on_success_action", step.on_success_action.to_string()),
					("on_success_step_id", step.on_success_step.to_string()),
					("on_fail_action", step.on_fail_action.to_string()),
					("on_fail_step_id", step.on_fail_step.to_string()),
				],
			);
		}
	}
}

#[allow(clippy::too_many_lines, reason = "the edit in the order msdb takes it")]
pub fn job_save_script(before: Option<&JobDefinition>, after: &JobDefinition) -> Result<String, ObjectScriptError> {
	let Some(b) = before else {
		return job(after, ScriptAction::Create);
	};
	let Some(job_id) = b.job_id.as_deref() else {
		return job(after, ScriptAction::Create);
	};
	if b.multi_server {
		return Err(ObjectScriptError::Unsupported(format!(
			"job {}: multiserver jobs",
			b.name
		)));
	}
	let mut body = String::new();
	let mut update: Vec<(&'static str, String)> = Vec::new();
	if after.name != b.name {
		update.push(("new_name", quote_string(&after.name)));
	}
	if after.enabled != b.enabled {
		update.push(("enabled", u8::from(after.enabled).to_string()));
	}
	if after.description != b.description {
		update.push(("description", quote_string(after.description.as_deref().unwrap_or(""))));
	}
	if after.category != b.category
		&& let Some(category) = &after.category
	{
		update.push(("category_name", quote_string(category)));
	}
	if after.owner != b.owner
		&& let Some(owner) = &after.owner
	{
		update.push(("owner_login_name", quote_string(owner)));
	}
	for (name, now, was) in [
		("notify_level_eventlog", after.notify.eventlog, b.notify.eventlog),
		("notify_level_email", after.notify.email, b.notify.email),
		("notify_level_page", after.notify.page, b.notify.page),
		("delete_level", after.delete_level, b.delete_level),
	] {
		if now != was {
			update.push((name, now.to_string()));
		}
	}
	for (name, level, level_before, now, was) in [
		(
			"notify_email_operator_name",
			after.notify.email,
			b.notify.email,
			&after.notify.email_operator,
			&b.notify.email_operator,
		),
		(
			"notify_page_operator_name",
			after.notify.page,
			b.notify.page,
			&after.notify.page_operator,
			&b.notify.page_operator,
		),
	] {
		// Sent whenever its level or operator changed: `sp_update_job` otherwise keeps the stored operator, and an
		// operator with level 0 is refused.
		if now != was || level != level_before {
			// An operator with level 0 (never) is refused (14266): cleared with an empty name.
			let value = if level == 0 {
				"N''".to_owned()
			} else {
				quote_string(now.as_deref().unwrap_or(""))
			};
			update.push((name, value));
		}
	}
	if !update.is_empty() {
		update.insert(0, ("job_id", "@jobId".to_owned()));
		call(&mut body, "sp_update_job", &update);
	}
	// A job without a target server never runs.
	if after.on_local_server && !b.on_local_server {
		call(
			&mut body,
			"sp_add_jobserver",
			&[
				("job_id", "@jobId".to_owned()),
				("server_name", "N'(local)'".to_owned()),
			],
		);
	}
	let steps_changed = after.steps != b.steps;
	if steps_changed {
		steps_save(&mut body, &b.steps, &after.steps);
	}
	if after.steps.is_empty() {
		// No steps left: `sp_verify_job` then takes only 1 as the start step, on every later change.
		if !b.steps.is_empty() && b.start_step_id != 1 {
			call(
				&mut body,
				"sp_update_job",
				&[("job_id", "@jobId".to_owned()), ("start_step_id", "1".to_owned())],
			);
		}
	} else if steps_changed || after.start_step_id != b.start_step_id {
		call(
			&mut body,
			"sp_update_job",
			&[
				("job_id", "@jobId".to_owned()),
				("start_step_id", after.start_step_id.to_string()),
			],
		);
	}
	for gone in b
		.schedules
		.iter()
		.filter(|s| !after.schedules.iter().any(|a| a.id == s.id))
	{
		call(
			&mut body,
			"sp_detach_schedule",
			&[
				("job_id", "@jobId".to_owned()),
				("schedule_id", gone.id.to_string()),
				("delete_unused_schedule", "1".to_owned()),
			],
		);
	}
	for s in &after.schedules {
		match b.schedules.iter().find(|x| x.id == s.id && s.id != 0) {
			None => call(
				&mut body,
				"sp_add_jobschedule",
				&schedule_params(&JobSchedule {
					uid: String::new(),
					..s.clone()
				}),
			),
			Some(was) if was != s => call(&mut body, "sp_update_schedule", &schedule_update(s)),
			Some(_) => {}
		}
	}
	if body.is_empty() {
		return Ok(String::new());
	}
	// The job and its schedules as they were read (a schedule's change doesn't bump the job's version); the lock is
	// kept, so two saves at once don't both pass.
	let read: Vec<String> = b
		.schedules
		.iter()
		.map(|s| format!("({}, {})", s.id, s.version))
		.collect();
	let schedules_moved = if read.is_empty() {
		"EXISTS (SELECT 1 FROM msdb.dbo.sysjobschedules WHERE job_id = @jobId)".to_owned()
	} else {
		format!(
			"EXISTS (SELECT js.schedule_id, CAST(c.version_number AS int) FROM msdb.dbo.sysjobschedules AS js\n\
			 \t\tJOIN msdb.dbo.sysschedules AS c ON c.schedule_id = js.schedule_id WHERE js.job_id = @jobId\n\
			 \t\tEXCEPT SELECT id, version FROM (VALUES {}) AS v (id, version))\n\
			 \tOR (SELECT COUNT(*) FROM msdb.dbo.sysjobschedules WHERE job_id = @jobId) <> {}",
			read.join(", "),
			read.len()
		)
	};
	let mut out = format!(
		"SET XACT_ABORT ON;\nBEGIN TRANSACTION;\nDECLARE @ReturnCode int = 0;\nDECLARE @jobId uniqueidentifier = {};\n\
		 IF NOT EXISTS (SELECT 1 FROM msdb.dbo.sysjobs WITH (UPDLOCK, HOLDLOCK) WHERE job_id = @jobId AND version_number = \
		 {})\n\tOR {schedules_moved}\nBEGIN\n\
		 \tRAISERROR(N'The job changed since it was read: reload it and make the change again.', 16, 1);\n\
		 \tGOTO QuitWithRollback;\nEND;\n",
		quote_string(job_id),
		b.version
	);
	out.push_str(&body);
	// The procedures told Agent about each change before the rollback took it back.
	out.push_str(
		"COMMIT TRANSACTION;\nGOTO EndSave;\nQuitWithRollback:\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n\
		 \tIF EXISTS (SELECT 1 FROM msdb.dbo.sysjobservers WHERE job_id = @jobId AND server_id = 0)\n\
		 \t\tEXEC msdb.dbo.sp_sqlagent_notify @op_type = N'J', @job_id = @jobId, @action_type = N'U', @error_flag = 0;\n\
		 EndSave:\nGO\n",
	);
	Ok(out)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::JobNotify;

	use super::*;

	fn nightly() -> JobDefinition {
		JobDefinition {
			job_id: None,
			version: 0,
			name: "Night'ly".into(),
			enabled: true,
			description: None,
			category: Some("[Uncategorized (Local)]".into()),
			owner: Some("sa".into()),
			notify: JobNotify {
				eventlog: 2,
				..JobNotify::default()
			},
			delete_level: 0,
			start_step_id: 1,
			on_local_server: true,
			multi_server: false,
			steps: vec![JobStep {
				id: 1,
				name: "Run".into(),
				subsystem: "TSQL".into(),
				command: Some("SELECT 1;".into()),
				success_code: 0,
				on_success_action: 1,
				on_success_step: 0,
				on_fail_action: 2,
				on_fail_step: 0,
				retry_attempts: 0,
				retry_interval: 0,
				os_run_priority: 0,
				database: Some("master".into()),
				database_user: None,
				output_file: None,
				flags: 0,
				proxy: None,
				server: None,
			}],
			schedules: vec![JobSchedule {
				id: 0,
				job_count: 1,
				version: 0,
				name: "Daily".into(),
				enabled: true,
				freq_type: 4,
				freq_interval: 1,
				freq_subday_type: 1,
				freq_subday_interval: 0,
				freq_relative_interval: 0,
				freq_recurrence_factor: 0,
				active_start_date: 20_260_101,
				active_end_date: 99_991_231,
				active_start_time: 0,
				active_end_time: 235_959,
				uid: "0B0D5E0A-1111-2222-3333-444455556666".into(),
			}],
		}
	}

	#[test]
	fn a_job_with_its_steps_schedules_and_server() {
		assert_eq!(
			job(&nightly(), ScriptAction::Drop).expect("drop"),
			"IF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs_view WHERE name = N'Night''ly')\n\
			 \tEXEC msdb.dbo.sp_delete_job @job_name = N'Night''ly', @delete_unused_schedule = 1;\nGO\n"
		);
		let create = job(&nightly(), ScriptAction::Create).expect("create");
		assert!(create.starts_with("BEGIN TRANSACTION;\nDECLARE @ReturnCode int = 0;\nIF NOT EXISTS"));
		assert!(create.contains(
			"EXEC @ReturnCode = msdb.dbo.sp_add_job @job_name = N'Night''ly',\n\t@enabled = 1,\n\
			 \t@notify_level_eventlog = 2,"
		));
		assert!(create.contains("\t@owner_login_name = N'sa',\n\t@job_id = @jobId OUTPUT;\n"));
		assert!(create.contains("\t@command = N'SELECT 1;',\n\t@database_name = N'master';\n"));
		assert!(create.contains("@start_step_id = 1;\n"));
		assert!(create.contains("@name = N'Daily',\n\t@enabled = 1,\n\t@freq_type = 4,"));
		assert!(create.contains("sp_add_jobserver @job_id = @jobId,\n\t@server_name = N'(local)';\n"));
		assert!(create.ends_with(
			"COMMIT TRANSACTION;\nGOTO EndSave;\nQuitWithRollback:\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\nEndSave:\nGO\n"
		));
		assert!(create.contains(",\n\t@schedule_uid = N'0B0D5E0A-1111-2222-3333-444455556666';\n"));
		assert_eq!(create.matches(CHECK).count(), 6);
		// DROP and CREATE: the old job goes in the same transaction.
		let both = job(&nightly(), ScriptAction::DropAndCreate).expect("both");
		assert!(both.starts_with("DECLARE @oldJobId uniqueidentifier = (SELECT job_id"));
		assert!(both.contains("@action_type = N'U';\nEndSave:\nGO\n"));
		assert!(both.contains(
			"DECLARE @ReturnCode int = 0;\nIF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs_view WHERE name = N'Night''ly')\n\
			 BEGIN\n\tEXEC @ReturnCode = msdb.dbo.sp_delete_job @job_name = N'Night''ly', @delete_unused_schedule = 1;\n\
			 \tIF @@ERROR"
		));
		assert_eq!(both.matches(CHECK).count(), 7);
		// An operator without a level isn't named; an owner without a login says so.
		let unowned = JobDefinition {
			owner: None,
			notify: JobNotify {
				email_operator: Some("DBA".into()),
				..JobNotify::default()
			},
			..nightly()
		};
		let create = job(&unowned, ScriptAction::Create).expect("unowned");
		assert!(create.starts_with("-- The job's owner has no login any more") && !create.contains("DBA"));
		let multi = JobDefinition {
			multi_server: true,
			..nightly()
		};
		assert!(job(&multi, ScriptAction::Create).is_err());
	}
	#[test]
	fn an_edited_job_changes_only_what_changed() {
		let mut before = nightly();
		before.job_id = Some("6f9619ff-8b86-d011-b42d-00c04fc964ff".into());
		before.version = 3;
		before.schedules[0].id = 7;
		assert_eq!(job_save_script(Some(&before), &before).expect("nothing"), "");
		let mut after = before.clone();
		after.enabled = false;
		after.schedules[0].freq_interval = 2;
		let script = job_save_script(Some(&before), &after).expect("script");
		assert!(script.contains("AND version_number = 3)"), "{script}");
		assert!(script.contains("EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId,\n\t@enabled = 0;"));
		assert!(script.contains("msdb.dbo.sp_update_schedule @schedule_id = 7"));
		assert!(!script.contains("sp_delete_jobstep"), "steps untouched");
		after.steps[0].command = Some("SELECT 2;".into());
		after.schedules.push(JobSchedule {
			id: 0,
			name: "Extra".into(),
			..after.schedules[0].clone()
		});
		let script = job_save_script(Some(&before), &after).expect("script");
		assert!(
			script.contains("sp_update_jobstep @job_id = @jobId,\n\t@step_id = 1,"),
			"{script}"
		);
		assert!(
			!script.contains("sp_delete_jobstep"),
			"a step changed in place keeps its history"
		);
		assert!(script.contains("sp_add_jobschedule") && !script.contains("schedule_uid"));
		assert!(
			script.contains("VALUES (7, 0)") && script.contains("WITH (UPDLOCK, HOLDLOCK)"),
			"{script}"
		);
	}

	#[test]
	fn notifications_steps_and_start_step_follow_the_procedures_rules() {
		let mut before = nightly();
		before.job_id = Some("6f9619ff-8b86-d011-b42d-00c04fc964ff".into());
		before.notify.email = 2;
		before.notify.email_operator = Some("DBA".into());
		let mut after = before.clone();
		// Off: the operator goes with it (14266 otherwise).
		after.notify.email = 0;
		let script = job_save_script(Some(&before), &after).expect("script");
		assert!(script.contains("@notify_email_operator_name = N''"), "{script}");
		// Two steps trading places: their names clash, so they are deleted and added again.
		let mut two = before.clone();
		let mut second = two.steps[0].clone();
		second.id = 2;
		second.name = "Second".into();
		two.steps[0].on_success_action = 3;
		two.steps.push(second);
		let mut swapped = two.clone();
		swapped.steps.swap(0, 1);
		swapped.steps[0].id = 1;
		swapped.steps[1].id = 2;
		let script = job_save_script(Some(&two), &swapped).expect("script");
		let deletes = script.find("@step_id = 2;").expect("step 2 deleted first");
		assert!(deletes < script.find("@step_id = 1;").expect("then step 1"), "{script}");
		assert!(!script.contains("sp_update_jobstep"), "{script}");
		// Every step gone: the start step goes back to 1.
		let mut started = two.clone();
		started.start_step_id = 2;
		let mut empty = started.clone();
		empty.steps.clear();
		let script = job_save_script(Some(&started), &empty).expect("script");
		assert!(script.contains("@start_step_id = 1;"), "{script}");
	}
}
