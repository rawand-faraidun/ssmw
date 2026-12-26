//! Scheduled backups as a SQL Server Agent job (SSMS: the Back Up dialog's "Script Action to Job", maintenance
//! plans). One step per database; each run writes a new `<database>_<TYPE>_<job tag>_<yyyyMMdd_HHmmssfff>` file, named
//! at run time.

use std::fmt::Write as _;

use ssmw_domain::backup::{BackupPlan, BackupSchedule, BackupScope, BackupType, Destination, MediaWrite, Recurrence};
use ssmw_domain::server::Engine;
use ssmw_tsql::quote_string;

use crate::backup::{BackupError, options, scope, statement};

/// `FULL`, `DIFF`, `LOG`; backups of some files `FILES` / `FILESDIFF`, partial ones `PARTIAL` / `PARTIALDIFF`.
const fn type_label(plan: &BackupPlan) -> &'static str {
	match (&plan.scope, plan.kind) {
		(_, BackupType::Log) => "LOG",
		(BackupScope::Database, BackupType::Full) => "FULL",
		(BackupScope::Database, BackupType::Differential) => "DIFF",
		(BackupScope::Files { .. }, BackupType::Full) => "FILES",
		(BackupScope::Files { .. }, BackupType::Differential) => "FILESDIFF",
		(BackupScope::Partial { .. }, BackupType::Full) => "PARTIAL",
		(BackupScope::Partial { .. }, BackupType::Differential) => "PARTIALDIFF",
	}
}

/// A database name made safe for a file name or URL path: letters, digits and `-_.` kept, the rest `_`.
fn file_safe(name: &str) -> String {
	name
		.chars()
		.map(|c| {
			if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
				c
			} else {
				'_'
			}
		})
		.collect()
}

/// A short tag of the job in its file names, so one job's cleanup never touches another job's files.
fn job_tag(job_name: &str) -> String {
	// FNV-1a: stable across builds and machines.
	let hash = job_name
		.bytes()
		.fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
	format!("{hash:08x}")
}

/// A backup set's time in UTC (`time_zone` is in quarter hours; 127 = not known, taken as the server's now).
fn utc(column: &str) -> String {
	format!(
		"IIF(s.time_zone = 127, DATEADD(minute, DATEDIFF(minute, GETDATE(), GETUTCDATE()), s.{column}), DATEADD(minute, -15 * s.time_zone, s.{column}))"
	)
}

/// Deletes the job's own older files that no restore to a moment of the last `days` days needs. What stays: the
/// newest full backup of this database (same family) that finished before then and whose files are all still on
/// disk (not `NUL`), anything a differential or log backup of those days is based on, and everything after. Only
/// files in this server's history with exactly the job's names (its tag and type, copy-only or not); newest first,
/// and after twenty that are gone already the older ones are too. Times are compared in UTC. A job owned by someone
/// who isn't a sysadmin can't check or delete files: the step says so and fails.
fn cleanup(plan: &BackupPlan, prefix: &str, ext: &str, days: u16) -> String {
	let kind = match plan.kind {
		BackupType::Full => 'D',
		BackupType::Differential => 'I',
		BackupType::Log => 'L',
	};
	// Differential and log backups continue from a full backup that isn't copy-only.
	let base = if plan.copy_only { "" } else { " AND s.is_copy_only = 0" };
	let copy = u8::from(plan.copy_only);
	let (date, time) = ("[0-9]".repeat(8), "[0-9]".repeat(9));
	let server = "s.server_name IN (@@SERVERNAME, CONVERT(sysname, SERVERPROPERTY('ServerName')))";
	let (start, finish) = (utc("backup_start_date"), utc("backup_finish_date"));
	format!(
		"\n\t-- Delete this job's older files that no restore to a moment of the last {days} days needs.\n\
		 \tIF IS_SRVROLEMEMBER(N'sysadmin') = 0\n\
		 \t\tRAISERROR(N'Old backup files weren''t deleted: the job''s owner isn''t a sysadmin.', 16, 1);\n\
		 \tELSE\n\
		 \tBEGIN\n\
		 \t\tDECLARE @prefix nvarchar(4000) = {prefix}, @cutoff datetime = DATEADD(day, -{days}, GETUTCDATE()),\n\
		 \t\t\t@family uniqueidentifier = (SELECT family_guid FROM sys.database_recovery_status WHERE database_id = DB_ID(@db)),\n\
		 \t\t\t@needed datetime, @base datetime, @set int, @start datetime, @part nvarchar(260), @all bit,\n\
		 \t\t\t@old nvarchar(260), @exists int, @gone int = 0;\n\
		 \t\t-- The newest full backup from before then whose files are all still there.\n\
		 \t\tDECLARE fulls CURSOR LOCAL FAST_FORWARD FOR\n\
		 \t\t\tSELECT s.media_set_id, {start}\n\
		 \t\t\tFROM msdb.dbo.backupset AS s\n\
		 \t\t\tWHERE s.database_name = @db AND s.family_guid = @family AND s.type = 'D'{base} AND s.is_snapshot = 0 AND s.is_damaged = 0\n\
		 \t\t\t\tAND {server}\n\
		 \t\t\t\tAND s.backup_finish_date < DATEADD(day, 1 - {days}, GETDATE()) AND {finish} < @cutoff\n\
		 \t\t\t\tAND NOT EXISTS (SELECT 1 FROM msdb.dbo.backupmediafamily AS f WHERE f.media_set_id = s.media_set_id\n\
		 \t\t\t\t\tAND (f.device_type <> 2 OR f.physical_device_name IN (N'NUL', N'\\\\.\\NUL', N'/dev/null')))\n\
		 \t\t\tORDER BY s.backup_finish_date DESC;\n\
		 \t\tOPEN fulls;\n\
		 \t\tFETCH NEXT FROM fulls INTO @set, @start;\n\
		 \t\tWHILE @@FETCH_STATUS = 0 AND @needed IS NULL\n\
		 \t\tBEGIN\n\
		 \t\t\tSELECT @all = 1, @part = N'';\n\
		 \t\t\tWHILE @all = 1\n\
		 \t\t\tBEGIN\n\
		 \t\t\t\tSELECT TOP (1) @part = physical_device_name FROM msdb.dbo.backupmediafamily\n\
		 \t\t\t\tWHERE media_set_id = @set AND physical_device_name > @part ORDER BY physical_device_name;\n\
		 \t\t\t\tIF @@ROWCOUNT = 0\n\
		 \t\t\t\t\tBREAK;\n\
		 \t\t\t\tEXEC master.dbo.xp_fileexist @part, @exists OUTPUT;\n\
		 \t\t\t\tIF @exists <> 1\n\
		 \t\t\t\t\tSET @all = 0;\n\
		 \t\t\tEND;\n\
		 \t\t\tIF @all = 1\n\
		 \t\t\t\tSET @needed = @start;\n\
		 \t\t\tFETCH NEXT FROM fulls INTO @set, @start;\n\
		 \t\tEND;\n\
		 \t\tCLOSE fulls;\n\
		 \t\tDEALLOCATE fulls;\n\
		 \t\t-- A differential or log backup of those days may continue from an older full backup (after a restore).\n\
		 \t\tSELECT @base = MIN({start})\n\
		 \t\tFROM msdb.dbo.backupset AS b\n\
		 \t\tJOIN msdb.dbo.backupset AS s ON s.family_guid = b.family_guid AND s.type = 'D' AND s.checkpoint_lsn = b.database_backup_lsn\n\
		 \t\tWHERE b.database_name = @db AND b.family_guid = @family AND b.type IN ('I', 'L')\n\
		 \t\t\tAND b.backup_finish_date >= DATEADD(day, -1 - {days}, GETDATE());\n\
		 \t\tIF @base < @needed\n\
		 \t\t\tSET @needed = @base;\n\
		 \t\tIF @needed IS NULL\n\
		 \t\t\tRAISERROR(N'No old backup files deleted: the backup history has no full backup from before then whose files are all there.', 10, 1);\n\
		 \t\tELSE\n\
		 \t\tBEGIN\n\
		 \t\t\tDECLARE files CURSOR LOCAL FAST_FORWARD FOR\n\
		 \t\t\t\tSELECT f.physical_device_name\n\
		 \t\t\t\tFROM msdb.dbo.backupset AS s\n\
		 \t\t\t\tJOIN msdb.dbo.backupmediafamily AS f ON f.media_set_id = s.media_set_id\n\
		 \t\t\t\tWHERE s.database_name = @db AND s.type = '{kind}' AND s.is_copy_only = {copy} AND {server}\n\
		 \t\t\t\t\tAND {finish} < @needed\n\
		 \t\t\t\t\tAND LEFT(f.physical_device_name, LEN(@prefix)) = @prefix\n\
		 \t\t\t\t\tAND SUBSTRING(f.physical_device_name, LEN(@prefix) + 1, 260) LIKE N'{date}[_]{time}.{ext}'\n\
		 \t\t\t\tORDER BY s.backup_finish_date DESC;\n\
		 \t\t\tOPEN files;\n\
		 \t\t\tFETCH NEXT FROM files INTO @old;\n\
		 \t\t\tWHILE @@FETCH_STATUS = 0 AND @gone < 20\n\
		 \t\t\tBEGIN\n\
		 \t\t\t\tEXEC master.dbo.xp_fileexist @old, @exists OUTPUT;\n\
		 \t\t\t\tIF @exists = 1\n\
		 \t\t\t\tBEGIN\n\
		 \t\t\t\t\tSET @gone = 0;\n\
		 \t\t\t\t\tEXEC master.dbo.xp_delete_file 0, @old;\n\
		 \t\t\t\tEND\n\
		 \t\t\t\tELSE\n\
		 \t\t\t\t\tSET @gone += 1;\n\
		 \t\t\t\tFETCH NEXT FROM files INTO @old;\n\
		 \t\t\tEND;\n\
		 \t\t\tCLOSE files;\n\
		 \t\t\tDEALLOCATE files;\n\
		 \t\tEND;\n\
		 \tEND;\n",
		prefix = quote_string(prefix)
	)
}

/// The step's T-SQL: name the file from the clock (UTC, milliseconds: no repeats when daylight saving time ends),
/// back up to it, optionally verify it and delete old files (neither after a backup that failed). Only on the replica an
/// availability group prefers for backups (a missing database still fails the step).
fn step_command(
	plan: &BackupPlan,
	job_name: &str,
	folder: &str,
	keep_days: Option<u16>,
) -> Result<String, BackupError> {
	let url = matches!(plan.destination, Destination::Url(_));
	let sep = if !url && folder.contains('\\') && !folder.starts_with('/') {
		'\\'
	} else {
		'/'
	};
	let ext = if plan.kind == BackupType::Log { "trn" } else { "bak" };
	let prefix = format!(
		"{}{sep}{}_{}_{}_",
		folder.trim_end_matches(['/', '\\']),
		file_safe(&plan.database),
		type_label(plan),
		job_tag(job_name)
	);
	// A new file every run: FILE = 1. An encrypted backup needs a new media set. A fixed expiry date and
	// progress messages make no sense in a recurring job (and fill its 4000-character history).
	let media = if plan.encryption.is_some() {
		MediaWrite::NewMediaSet {
			name: format!("{} scheduled", plan.database).chars().take(128).collect(),
			description: String::new(),
		}
	} else {
		MediaWrite::Append
	};
	let plan = BackupPlan {
		media,
		expiry: None,
		stats: None,
		..plan.clone()
	};
	let kind = if url { "URL" } else { "DISK" };
	let mut out = format!(
		"DECLARE @db sysname = {};\n-- A missing database must fail the step (BACKUP raises it), not be skipped as \"not the preferred replica\".\nIF DB_ID(@db) IS NULL OR sys.fn_hadr_backup_is_preferred_replica(@db) = 1\nBEGIN\n\tDECLARE @file nvarchar(4000) = {} + REPLACE(REPLACE(REPLACE(REPLACE(CONVERT(nvarchar(23), SYSUTCDATETIME(), 126), N'-', N''), N':', N''), N'T', N'_'), N'.', N'') + N'.{ext}';\n",
		quote_string(&plan.database),
		quote_string(&prefix)
	);
	let _ = writeln!(
		out,
		"\t{} @db{}\n\tTO {kind} = @file\n\tWITH {};",
		statement(&plan),
		scope(&plan),
		options(&plan)?.join(",\n\t\t")
	);
	// An error doesn't end the batch by itself.
	let stop = "\tIF @@ERROR <> 0\n\t\tRETURN;\n";
	if plan.verify {
		out.push_str(stop);
		let _ = writeln!(
			out,
			"\tRESTORE VERIFYONLY FROM {kind} = @file WITH FILE = 1{};",
			if plan.checksum { ", CHECKSUM" } else { "" }
		);
	}
	if let Some(days) = keep_days {
		out.push_str(stop);
		out.push_str(&cleanup(&plan, &prefix, ext, days));
	}
	out.push_str("END;\n");
	Ok(out)
}

/// The last step of a several-database job: fail the job if any backup step of this run failed (each step goes on
/// to the next even when it fails, so the job's own outcome would only reflect the last one). Agent fills in the
/// `$(ESCAPE_NONE(…))` tokens.
const CHECK_STEP: &str = "IF EXISTS (\n\tSELECT 1 FROM msdb.dbo.sysjobhistory AS h\n\tWHERE h.job_id = CONVERT(uniqueidentifier, $(ESCAPE_NONE(JOBID)))\n\t\tAND h.step_id > 0 AND h.run_status = 0\n\t\tAND (h.run_date > $(ESCAPE_NONE(STRTDT)) OR (h.run_date = $(ESCAPE_NONE(STRTDT)) AND h.run_time >= $(ESCAPE_NONE(STRTTM))))\n)\n\tRAISERROR(N'One or more backups in this run failed; see the step history.', 16, 1);\n";

/// A literal for the outer script whose text never contains `$(` (so SQLCMD mode leaves it alone); the value
/// still does, which is how Agent sees its tokens.
fn command_literal(text: &str) -> String {
	quote_string(text).replace("$(", "$' + N'(")
}

/// `(freq_type, freq_interval, freq_subday_type, freq_subday_interval, freq_recurrence_factor)`.
const fn frequency(r: Recurrence) -> (u8, u32, u8, u32, u8) {
	match r {
		Recurrence::Daily => (4, 1, 1, 0, 0),
		Recurrence::Weekly { days } => (8, days as u32 & 0x7f, 1, 0, 1),
		Recurrence::EveryHours(h) => (4, 1, 8, h as u32, 0),
		Recurrence::EveryMinutes(m) => (4, 1, 4, m as u32, 0),
	}
}

/// The script that creates the job (one transaction: all or nothing). It is owned by `sa` when a sysadmin creates
/// it (a personal login that later goes away would stop it), otherwise by its creator.
pub fn backup_job_script(
	plans: &[BackupPlan],
	schedule: &BackupSchedule,
	engine: Engine,
) -> Result<String, BackupError> {
	let mut problems = schedule.problems(plans);
	for plan in plans {
		problems.extend(plan.problems());
		problems.extend(plan.engine_problems(engine));
	}
	problems.dedup();
	if !problems.is_empty() {
		return Err(BackupError::Invalid(problems));
	}
	let job = quote_string(&schedule.job_name);
	// The job runs as its owner, and only a sysadmin can check and delete files.
	let owner_check = if schedule.keep_days.is_some() {
		"IF IS_SRVROLEMEMBER(N'sysadmin') = 0\n\tTHROW 50000, N'Deleting old backup files needs a job owned by a sysadmin: ask one to create it, or leave that option off.', 1;\n"
	} else {
		""
	};
	let mut out = format!(
		"USE [msdb];\nGO\nSET XACT_ABORT ON;\n{owner_check}IF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs WHERE name = {job})\n\tTHROW 50000, N'A job with this name already exists.', 1;\n\
		 BEGIN TRY\n\tBEGIN TRANSACTION;\n\
		 \tIF NOT EXISTS (SELECT 1 FROM msdb.dbo.syscategories WHERE name = N'Database Maintenance' AND category_class = 1)\n\
		 \t\tEXEC msdb.dbo.sp_add_category @class = N'JOB', @type = N'LOCAL', @name = N'Database Maintenance';\n\
		 \tDECLARE @job_id uniqueidentifier, @schedule_id int, @command nvarchar(max);\n\
		 \tDECLARE @owner sysname = IIF(IS_SRVROLEMEMBER(N'sysadmin') = 1, SUSER_SNAME(0x01), SUSER_SNAME());\n\
		 \tEXEC msdb.dbo.sp_add_job @job_name = {job}, @enabled = 1, @description = N'Backups scheduled with SSMW.', @category_name = N'Database Maintenance', @owner_login_name = @owner, @notify_level_eventlog = 2, @job_id = @job_id OUTPUT;\n"
	);
	let several = plans.len() > 1;
	for (i, plan) in plans.iter().enumerate() {
		let name: String = format!("{}. Back up {}", i + 1, plan.database)
			.chars()
			.take(128)
			.collect();
		// Several databases: every backup goes on to the next one; the check step decides the outcome.
		let (on_success, on_fail) = if several { (3, 3) } else { (1, 2) };
		let _ = writeln!(
			out,
			"\tSET @command = {};\n\tEXEC msdb.dbo.sp_add_jobstep @job_id = @job_id, @step_name = {}, @subsystem = N'TSQL', @database_name = N'master', @command = @command, @on_success_action = {on_success}, @on_fail_action = {on_fail};",
			command_literal(&step_command(
				plan,
				&schedule.job_name,
				&schedule.folder,
				schedule.keep_days
			)?),
			quote_string(&name)
		);
	}
	if several {
		let _ = writeln!(
			out,
			"\tSET @command = {};\n\tEXEC msdb.dbo.sp_add_jobstep @job_id = @job_id, @step_name = N'Check the backups', @subsystem = N'TSQL', @database_name = N'msdb', @command = @command, @on_success_action = 1, @on_fail_action = 2;",
			command_literal(CHECK_STEP)
		);
	}
	let (freq, interval, subday, subday_interval, recurrence) = frequency(schedule.recurrence);
	let first = schedule.first_run_minute();
	let start = first / 60 * 10_000 + first % 60 * 100;
	let _ = write!(
		out,
		"\tEXEC msdb.dbo.sp_add_schedule @schedule_name = {job}, @freq_type = {freq}, @freq_interval = {interval}, @freq_subday_type = {subday}, @freq_subday_interval = {subday_interval}, @freq_recurrence_factor = {recurrence}, @active_start_time = {start}, @active_end_time = 235959, @owner_login_name = @owner, @schedule_id = @schedule_id OUTPUT;\n\
		 \tEXEC msdb.dbo.sp_attach_schedule @job_id = @job_id, @schedule_id = @schedule_id;\n\
		 \tEXEC msdb.dbo.sp_add_jobserver @job_id = @job_id, @server_name = N'(local)';\n\
		 \tCOMMIT TRANSACTION;\nEND TRY\nBEGIN CATCH\n\tIF @@TRANCOUNT > 0\n\t\tROLLBACK TRANSACTION;\n\tTHROW;\nEND CATCH;\nGO\n"
	);
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn schedule(recurrence: Recurrence) -> BackupSchedule {
		BackupSchedule {
			job_name: "Nightly O'Shop".into(),
			folder: "/var/opt/mssql/backup/".into(),
			recurrence,
			start: (1, 30),
			keep_days: None,
		}
	}

	fn job(plans: &[BackupPlan], s: &BackupSchedule) -> String {
		backup_job_script(plans, s, Engine::SqlServer).expect("script")
	}

	#[test]
	fn daily_full_backup_job() {
		let plan = BackupPlan {
			checksum: true,
			verify: true,
			..BackupPlan::full("Sh/op", "/var/opt/mssql/backup")
		};
		let script = job(&[plan], &schedule(Recurrence::Daily));
		insta::assert_snapshot!("job_daily_full_backup", script);
		for part in [
			"USE [msdb];\nGO\nSET XACT_ABORT ON;\nIF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs WHERE name = N'Nightly O''Shop')",
			"sp_add_category @class = N'JOB'",
			"@owner_login_name = @owner, @notify_level_eventlog = 2,",
			"@step_name = N'1. Back up Sh/op', @subsystem = N'TSQL', @database_name = N'master'",
			// The step command is itself a quoted string: its quotes are doubled.
			"DECLARE @db sysname = N''Sh/op'';\n",
			"IF DB_ID(@db) IS NULL OR sys.fn_hadr_backup_is_preferred_replica(@db) = 1",
			format!(
				"N''/var/opt/mssql/backup/Sh_op_FULL_{}_'' + REPLACE(",
				job_tag("Nightly O'Shop")
			)
			.as_str(),
			"SYSUTCDATETIME()",
			"\tBACKUP DATABASE @db\n\tTO DISK = @file\n\tWITH NOFORMAT,\n\t\tNOINIT,",
			"RESTORE VERIFYONLY FROM DISK = @file WITH FILE = 1, CHECKSUM;",
			"@on_success_action = 1, @on_fail_action = 2;",
			"@freq_type = 4, @freq_interval = 1, @freq_subday_type = 1, @freq_subday_interval = 0, @freq_recurrence_factor = 0, @active_start_time = 13000, @active_end_time = 235959,",
			"BEGIN CATCH\n\tIF @@TRANCOUNT > 0\n\t\tROLLBACK TRANSACTION;\n\tTHROW;\nEND CATCH;",
		] {
			assert!(script.contains(part), "{part}\n---\n{script}");
		}
		assert!(!script.contains("STATS ="), "no progress messages in a job");
		assert!(!script.contains("Check the backups"), "one database: no check step");
	}

	#[test]
	fn log_backups_every_15_minutes_for_two_databases() {
		let log = |db: &str| BackupPlan {
			kind: BackupType::Log,
			..BackupPlan::full(db, "D:\\Backup")
		};
		let s = BackupSchedule {
			folder: "D:\\Backup".into(),
			..schedule(Recurrence::EveryMinutes(15))
		};
		let script = job(&[log("Shop"), log("Crm")], &s);
		assert!(script.contains(&format!("N''D:\\Backup\\Shop_LOG_{}_''", job_tag(&s.job_name))));
		assert!(script.contains("N''.trn''"));
		assert!(script.contains("BACKUP LOG @db"));
		assert!(script.contains("@step_name = N'2. Back up Crm'"));
		assert!(script.contains("@on_success_action = 3, @on_fail_action = 3;"));
		// The check step fails the job when any backup failed; its Agent tokens are split in the outer script.
		assert!(script.contains("@step_name = N'Check the backups'"));
		assert!(script.contains("CONVERT(uniqueidentifier, $' + N'(ESCAPE_NONE(JOBID)))"));
		assert!(
			!script.contains("$("),
			"SQLCMD mode must not see $( in the outer script"
		);
		// Every 15 minutes all day: 01:30 is on the grid from midnight.
		assert!(script.contains(
			"@freq_subday_type = 4, @freq_subday_interval = 15, @freq_recurrence_factor = 0, @active_start_time = 0,"
		));
	}

	#[test]
	fn old_files_are_deleted_after_a_good_backup() {
		let plan = BackupPlan {
			verify: true,
			..BackupPlan::full("Shop", "/b")
		};
		let keeping = BackupSchedule {
			keep_days: Some(14),
			..schedule(Recurrence::Daily)
		};
		insta::assert_snapshot!(
			"job_step_with_cleanup",
			step_command(&plan, "Nightly", "/b", Some(14)).expect("step")
		);
		// The date pattern has no `$(`, and a copy-only job counts its own full backups.
		assert!(!job(std::slice::from_ref(&plan), &keeping).contains("$("));
		let copy = BackupPlan {
			copy_only: true,
			..plan.clone()
		};
		let copy_step = step_command(&copy, "Nightly", "/b", Some(14)).expect("step");
		assert!(copy_step.contains("s.is_copy_only = 1") && !copy_step.contains("AND s.is_copy_only = 0"));
		assert_ne!(
			job_tag("Nightly"),
			job_tag("Weekly"),
			"each job deletes only its own files"
		);
		assert!(job(std::slice::from_ref(&plan), &keeping).contains("IF IS_SRVROLEMEMBER(N'sysadmin') = 0\n\tTHROW"));
		let cloud = BackupPlan {
			destination: Destination::Url(vec!["https://a.blob.core.windows.net/c".into()]),
			..plan.clone()
		};
		assert!(backup_job_script(&[cloud], &keeping, Engine::SqlServer).is_err());
		let never = BackupSchedule {
			keep_days: Some(0),
			..keeping
		};
		assert!(backup_job_script(&[plan], &never, Engine::SqlServer).is_err());
	}

	#[test]
	fn weekly_and_invalid_schedules() {
		let plan = BackupPlan::full("Shop", "/b");
		let weekly = job(
			std::slice::from_ref(&plan),
			&schedule(Recurrence::Weekly { days: 0b100_0001 }),
		);
		assert!(weekly.contains(
			"@freq_type = 8, @freq_interval = 65, @freq_subday_type = 1, @freq_subday_interval = 0, @freq_recurrence_factor = 1,"
		));
		let bad = |plans: &[BackupPlan], s: &BackupSchedule, e: Engine| backup_job_script(plans, s, e).is_err();
		assert!(bad(
			std::slice::from_ref(&plan),
			&schedule(Recurrence::Weekly { days: 0 }),
			Engine::SqlServer
		));
		assert!(bad(&[], &schedule(Recurrence::Daily), Engine::SqlServer));
		// Managed Instance: copy-only full to URL only.
		assert!(bad(
			std::slice::from_ref(&plan),
			&schedule(Recurrence::Daily),
			Engine::AzureSqlManagedInstance
		));
		let tail = BackupPlan {
			kind: BackupType::Log,
			tail_log: true,
			..plan
		};
		assert!(bad(&[tail], &schedule(Recurrence::Daily), Engine::SqlServer));
	}
}
