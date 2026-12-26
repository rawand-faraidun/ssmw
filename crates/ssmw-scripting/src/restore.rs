//! `RESTORE DATABASE / LOG` chains from a [`RestorePlan`], with the optional tail-log backup and connection handling.

use std::fmt::Write as _;

use ssmw_domain::backup::{BackupType, Broker, Recovery, RestorePlan, RestoreScope, RestoreStep, point_in_time};
use ssmw_tsql::{quote_ident, quote_string};

use crate::backup::BackupError;

fn sources(step: &RestoreStep) -> String {
	let kind = if step.url { "URL" } else { "DISK" };
	step
		.files
		.iter()
		.map(|f| format!("{kind} = {}", quote_string(f)))
		.collect::<Vec<_>>()
		.join(",\n\t")
}

fn status(database: &str) -> String {
	format!(
		"CONVERT(nvarchar(60), DATABASEPROPERTYEX({}, 'Status'))",
		quote_string(database)
	)
}

/// Whether `msdb` knows a log backup (not copy-only) of the database taken after the last chosen set: a condition.
/// Then a tail-log backup starts where that one ended, and can't follow the chosen sets. `None` if where they end
/// isn't known.
fn newer_log_backup(plan: &RestorePlan) -> Option<String> {
	let end = plan.steps.last().map(|s| s.last_lsn.as_str())?;
	if end.is_empty() || end.len() > 25 || !end.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	let name = quote_string(&plan.database);
	// The family: msdb also remembers databases of the same name that are gone.
	Some(format!(
		"SELECT 1 FROM msdb.dbo.backupset AS b WHERE b.database_name = {name} AND b.type = 'L' AND b.is_copy_only = 0\n\
		 \t\tAND b.last_lsn > {end} AND b.family_guid = (SELECT r.family_guid FROM sys.database_recovery_status AS r WHERE r.database_id = DB_ID({name}))"
	))
}

/// Stops the batch before anything is changed if a newer log backup exists.
fn stop_at_newer_log_backup(plan: &RestorePlan) -> String {
	newer_log_backup(plan)
		.map(|newer| {
			format!(
				"IF EXISTS (\n\t{newer}\n)\nBEGIN\n\tRAISERROR(N'There is a newer log backup than the chosen ones, so nothing was changed. Read the backup sets again and choose it too.', 16, 1);\n\tRETURN;\nEND;\n"
			)
		})
		.unwrap_or_default()
}

/// The options of step `i`; `back`: this step brings the database back as `plan.recovery` says.
fn step_options(plan: &RestorePlan, step: &RestoreStep, i: usize, back: bool) -> Vec<String> {
	let mut options = vec![format!("FILE = {}", step.position)];
	if i == 0 {
		for (logical, physical) in &plan.relocate {
			options.push(format!("MOVE {} TO {}", quote_string(logical), quote_string(physical)));
		}
		if plan.replace {
			options.push("REPLACE".into());
		}
	}
	if back {
		// These take effect on recovery, so they go with the step that brings the database back.
		if plan.keep_replication {
			options.push("KEEP_REPLICATION".into());
		}
		if plan.keep_cdc {
			options.push("KEEP_CDC".into());
		}
		match plan.broker {
			Broker::Disabled => {}
			Broker::Enable => options.push("ENABLE_BROKER".into()),
			Broker::New => options.push("NEW_BROKER".into()),
			Broker::EndConversations => options.push("ERROR_BROKER_CONVERSATIONS".into()),
		}
		if plan.restricted_user {
			options.push("RESTRICTED_USER".into());
		}
	}
	if plan.checksum {
		options.push("CHECKSUM".into());
	}
	if step.kind == BackupType::Log {
		if let Some(at) = plan.stop_at.as_deref().and_then(point_in_time) {
			options.push(format!("STOPAT = {}", quote_string(&at)));
		}
		if let Some(mark) = &plan.stop_mark {
			let after = mark.after.as_deref().and_then(point_in_time);
			options.push(format!(
				"{} = {}{}",
				if mark.before { "STOPBEFOREMARK" } else { "STOPATMARK" },
				quote_string(&mark.mark),
				after
					.map(|t| format!(" AFTER {}", quote_string(&t)))
					.unwrap_or_default()
			));
		}
	}
	options.push(if back {
		match &plan.recovery {
			Recovery::Recovery => "RECOVERY".into(),
			Recovery::NoRecovery => "NORECOVERY".into(),
			Recovery::Standby(undo) => format!("STANDBY = {}", quote_string(undo)),
		}
	} else {
		"NORECOVERY".into()
	});
	if let Some(n) = plan.stats {
		options.push(format!("STATS = {n}"));
	}
	options
}

/// One part of a restore run a step at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptStep {
	/// Backs up the tail of the log (a part of its own: a restore that fails can then be tried again). Otherwise
	/// restores the backup set.
	pub backs_up: bool,
	pub kind: BackupType,
	/// The backup files and the position in them.
	pub files: Vec<String>,
	pub position: u32,
	pub text: String,
}

/// The script (batches separated by `GO`).
///
/// With a tail-log backup the order is SSMS's: single-user, `BACKUP LOG … NORECOVERY`, the chain, then the tail
/// itself as the last log restored. If the tail-log backup fails the restore doesn't start, so nothing is
/// overwritten without it.
///
/// Stopping at a time or a mark: which log holds it isn't known for sure (a mark's name is typed, a clock was
/// changed), and SQL Server refuses logs after it. So every log is restored `WITH RECOVERY` and the stop option — one
/// that doesn't get there leaves the database restoring, without an error — and only while it is still restoring.
pub fn restore_script(plan: &RestorePlan) -> Result<String, BackupError> {
	if plan.scope == RestoreScope::Database {
		return Ok(restore_steps(plan)?.into_iter().map(|s| s.text).collect());
	}
	let problems = plan.problems();
	if !problems.is_empty() {
		return Err(BackupError::Invalid(problems));
	}
	let db = quote_ident(&plan.database)?;
	Ok(if plan.online {
		online_script(plan, &db)
	} else {
		offline_script(plan, &db)
	})
}

/// The last batches: let everyone in again once the database is online (or if the restore never started; not in
/// standby, which is read-only), and say if it isn't back although it should be.
fn finish(plan: &RestorePlan, db: &str, close: bool, chain: bool, out: &mut String) {
	let status = status(&plan.database);
	if close {
		let access = if plan.restricted_user {
			"RESTRICTED_USER"
		} else {
			"MULTI_USER"
		};
		let _ = writeln!(
			out,
			"IF {status} = N'ONLINE' AND DATABASEPROPERTYEX({}, 'IsInStandBy') = 0\n\tALTER DATABASE {db} SET {access};\nGO",
			quote_string(&plan.database)
		);
	}
	if chain && plan.recovery == Recovery::Recovery {
		let why = if plan.stops() {
			"No log backup reached the point to stop at, or a step failed."
		} else {
			"A step failed: see the first error above."
		};
		let _ = writeln!(
			out,
			"IF {status} = N'RESTORING'\n\tRAISERROR(N'{why} The database is still restoring. More log backups can be restored, or RESTORE DATABASE … WITH RECOVERY brings it back as it is now.', 16, 1);\nGO"
		);
	}
}

/// A restore of a whole database as parts to run one after the other (SSMS's "Prompt before restoring each
/// backup"): together they are [`restore_script`]. The first closes connections and, if asked, takes the tail-log
/// backup; the last lets everyone in again.
pub fn restore_steps(plan: &RestorePlan) -> Result<Vec<ScriptStep>, BackupError> {
	let mut problems = plan.problems();
	if plan.scope != RestoreScope::Database {
		problems.push("Files and pages are restored in one go.".into());
	}
	if !problems.is_empty() {
		return Err(BackupError::Invalid(problems));
	}
	let db = quote_ident(&plan.database)?;
	let part = |step: &RestoreStep, text: String| ScriptStep {
		backs_up: false,
		kind: step.kind,
		files: step.files.clone(),
		position: step.position,
		text,
	};
	if plan.managed_instance {
		let full = &plan.steps[0];
		let text = format!("RESTORE DATABASE {db}\nFROM {};\nGO\n", sources(full));
		return Ok(vec![part(full, text)]);
	}
	let status = status(&plan.database);
	let close = plan.close_connections || plan.tail_log_backup.is_some();
	// Only if it is online: a restore to a new name has nothing to close.
	let single_user =
		format!("IF {status} = N'ONLINE'\n\tALTER DATABASE {db} SET SINGLE_USER WITH ROLLBACK IMMEDIATE;\n");
	// Still online means nothing was restored: let everyone in again.
	let give_back = format!("IF {status} = N'ONLINE'\n\tALTER DATABASE {db} SET MULTI_USER;\nGO\n");
	let mut out = String::from("USE [master];\nGO\n");
	let mut steps = plan.steps.clone();
	let mut parts = Vec::with_capacity(steps.len() + 2);
	if let Some(file) = &plan.tail_log_backup {
		if !plan.stops() {
			out.push_str(&stop_at_newer_log_backup(plan));
		}
		// A new media set each time, so the tail is always FILE = 1.
		let _ = write!(
			out,
			"{single_user}BACKUP LOG {db}\nTO DISK = {}\nWITH FORMAT,\n\tINIT,\n\tNAME = {},\n\tNORECOVERY,\n\tSTATS = 5;\nGO\n{give_back}",
			quote_string(file),
			quote_string(&format!("{}_LogBackup (tail)", plan.database))
		);
		let tail = RestoreStep {
			kind: BackupType::Log,
			files: vec![file.clone()],
			position: 1,
			url: false,
			last_lsn: String::new(),
		};
		parts.push(ScriptStep {
			backs_up: true,
			..part(&tail, std::mem::take(&mut out))
		});
		steps.push(tail);
	} else if close {
		let _ = writeln!(out, "{single_user}GO");
	}
	let recovers = plan.recovery == Recovery::Recovery;
	for (i, step) in steps.iter().enumerate() {
		let last = i == steps.len() - 1;
		if i == 0 && plan.tail_log_backup.is_some() {
			let _ = writeln!(
				out,
				"IF ISNULL({status}, N'') <> N'RESTORING'\nBEGIN\n\tRAISERROR(N'The tail-log backup didn''t complete, so the restore was not started.', 16, 1);\n\tRETURN;\nEND"
			);
		}
		// Any log may be the one that gets to the stop point.
		let tries = step.kind == BackupType::Log && recovers && plan.stops();
		if tries {
			let _ = writeln!(out, "IF {status} = N'RESTORING'");
		}
		let what = if step.kind == BackupType::Log {
			"LOG"
		} else {
			"DATABASE"
		};
		let _ = writeln!(
			out,
			"RESTORE {what} {db}\nFROM {}\nWITH {};\nGO",
			sources(step),
			step_options(plan, step, i, last || tries).join(",\n\t")
		);
		if i == 0 && !last && close {
			out.push_str(&give_back);
		}
		if last {
			finish(plan, &db, close, steps.len() > 1, &mut out);
		}
		parts.push(part(step, std::mem::take(&mut out)));
	}
	Ok(parts)
}

const NEEDS_FULL: &str = "File and page restores need the FULL or BULK_LOGGED recovery model.";

/// A file or page restore, in place and offline (single-user) — the sequence that works on every edition and for
/// files of the primary filegroup:
/// 1. stop unless the database is in the `FULL` or `BULK_LOGGED` recovery model and the chosen sets go up to its
///    newest log backup, close connections and back up the tail of the log `WITH COPY_ONLY, NORECOVERY` (nothing
///    written since the last log backup is lost, the log chain is left as it was);
/// 2. only if that worked: the files or pages from the full backup, the differential (pages: without the PAGE
///    clause, SQL Server applies it to the pages being restored), every log backup, all `NORECOVERY`;
/// 3. the tail `WITH RECOVERY`, then back to multi-user — or, if a step failed, say the database is still restoring.
fn offline_script(plan: &RestorePlan, db: &str) -> String {
	let name = quote_string(&plan.database);
	let status = status(&plan.database);
	let stats = plan.stats.map(|n| format!(",\n\tSTATS = {n}")).unwrap_or_default();
	let tail = quote_string(plan.tail_log_backup.as_deref().unwrap_or_default());
	let mut out = format!(
		"USE [master];\nGO\n\
		 IF ISNULL((SELECT recovery_model FROM sys.databases WHERE name = {name}), 3) NOT IN (1, 2)\n\
		 BEGIN\n\tRAISERROR(N'{NEEDS_FULL}', 16, 1);\n\tRETURN;\nEND;\n\
		 {}ALTER DATABASE {db} SET SINGLE_USER WITH ROLLBACK IMMEDIATE;\n\
		 BACKUP LOG {db}\nTO DISK = {tail}\nWITH COPY_ONLY,\n\tFORMAT,\n\tINIT,\n\tNAME = {},\n\tNORECOVERY{stats};\nGO\n\
		 IF ISNULL({status}, N'') <> N'RESTORING'\nBEGIN\n\tRAISERROR(N'The tail-log backup didn''t complete, so the restore was not started.', 16, 1);\n\tRETURN;\nEND;\n",
		stop_at_newer_log_backup(plan),
		quote_string(&format!("{}_LogBackup (tail)", plan.database))
	);
	scoped_steps(plan, db, &mut out);
	let _ = writeln!(
		out,
		"RESTORE LOG {db}\nFROM DISK = {tail}\nWITH FILE = 1,\n\tRECOVERY{stats};\nGO\n\
		 IF {status} = N'ONLINE'\n\tALTER DATABASE {db} SET MULTI_USER;\n\
		 ELSE\n\tRAISERROR(N'The restore didn''t finish and the database is still restoring: see the first error above. If no file or page was restored yet, RESTORE DATABASE … WITH RECOVERY brings it back as it was.', 16, 1);\nGO"
	);
	out
}

/// A file or page restore with the database online (Enterprise): only what is being restored is unavailable.
/// 1. stop (`SET NOEXEC ON` skips the rest) unless the edition, the recovery model and the files allow it — one of the
///    primary filegroup needs the offline sequence — and the chosen sets go up to the newest log backup;
/// 2. the files or pages from the full backup, the differential and every log backup, `NORECOVERY`;
/// 3. a log backup of what was written meanwhile (copy-only, so the log chain stays as it was), then that
///    `WITH RECOVERY`. A backup job may have taken a log backup in between: then say which one is missing.
fn online_script(plan: &RestorePlan, db: &str) -> String {
	let name = quote_string(&plan.database);
	let stats = plan.stats.map(|n| format!(",\n\tSTATS = {n}")).unwrap_or_default();
	let last = quote_string(plan.tail_log_backup.as_deref().unwrap_or_default());
	let newer = newer_log_backup(plan);
	let mut refuse = format!(
		"\tWHEN CONVERT(int, SERVERPROPERTY('EngineEdition')) <> 3\n\t\tTHEN N'Online file and page restores need Enterprise edition.'\n\
		 \tWHEN ISNULL((SELECT recovery_model FROM sys.databases WHERE name = {name}), 3) NOT IN (1, 2)\n\t\tTHEN N'{NEEDS_FULL}'\n"
	);
	if let RestoreScope::Files(files) = &plan.scope {
		let files = files.iter().map(|f| quote_string(f)).collect::<Vec<_>>().join(", ");
		let _ = writeln!(
			refuse,
			"\tWHEN EXISTS (SELECT 1 FROM sys.master_files WHERE database_id = DB_ID({name}) AND data_space_id = 1 AND name IN ({files}))\n\
			 \t\tTHEN N'Files of the PRIMARY filegroup can''t be restored while the database is online.'"
		);
	}
	if let Some(newer) = &newer {
		let _ = writeln!(
			refuse,
			"\tWHEN EXISTS (\n\t\t{newer}\n\t)\n\t\tTHEN N'There is a newer log backup than the chosen ones. Read the backup sets again and choose it too.'"
		);
	}
	let mut out = format!(
		"USE [master];\nGO\n\
		 DECLARE @refused nvarchar(400) = CASE\n{refuse}END;\n\
		 IF @refused IS NOT NULL\nBEGIN\n\tRAISERROR(N'%s Nothing was changed.', 16, 1, @refused);\n\tSET NOEXEC ON;\nEND;\nGO\n"
	);
	scoped_steps(plan, db, &mut out);
	let _ = writeln!(
		out,
		"BACKUP LOG {db}\nTO DISK = {last}\nWITH COPY_ONLY,\n\tFORMAT,\n\tINIT,\n\tNAME = {}{stats};\nGO",
		quote_string(&format!("{}_LogBackup (online restore)", plan.database)),
	);
	if let Some(newer) = newer {
		let _ = writeln!(
			out,
			"IF EXISTS (\n\t{newer}\n)\n\
			 \tRAISERROR(N'A log backup was taken while this ran, and the next step needs it: restore it WITH NORECOVERY (see the backup history), then run the RESTORE LOG below again.', 16, 1);"
		);
	}
	let _ = writeln!(
		out,
		"RESTORE LOG {db}\nFROM DISK = {last}\nWITH FILE = 1,\n\tRECOVERY{stats};\n\
		 IF @@ERROR <> 0\n\tRAISERROR(N'What was being restored can''t be used yet: see the first error above. The rest of the database is online.', 16, 1);\nGO\n\
		 SET NOEXEC OFF;\nGO"
	);
	out
}

/// The backup sets of a file or page restore, each `NORECOVERY`.
fn scoped_steps(plan: &RestorePlan, db: &str, out: &mut String) {
	let stats = plan.stats.map(|n| format!(",\n\tSTATS = {n}")).unwrap_or_default();
	let checksum = if plan.checksum { ",\n\tCHECKSUM" } else { "" };
	let pages = match &plan.scope {
		RestoreScope::Pages(pages) => pages.iter().map(ToString::to_string).collect::<Vec<_>>().join(","),
		_ => String::new(),
	};
	for (i, step) in plan.steps.iter().enumerate() {
		let what = match (&plan.scope, step.kind) {
			(_, BackupType::Log) => format!("LOG {db}\n"),
			(RestoreScope::Files(files), _) => format!(
				"DATABASE {db}\n\t{}\n",
				files
					.iter()
					.map(|f| format!("FILE = {}", quote_string(f)))
					.collect::<Vec<_>>()
					.join(",\n\t")
			),
			// The page list goes through a variable: a literal is capped at 4000 characters.
			(RestoreScope::Pages(_), BackupType::Full) => {
				let _ = writeln!(out, "DECLARE @pages varchar(8000) = {};", quote_varchar(&pages));
				format!("DATABASE {db}\n\tPAGE = @pages\n")
			}
			_ => format!("DATABASE {db}\n"),
		};
		let mut options = format!("FILE = {}", step.position);
		if i == 0 {
			for (logical, physical) in &plan.relocate {
				let _ = write!(
					options,
					",\n\tMOVE {} TO {}",
					quote_string(logical),
					quote_string(physical)
				);
			}
		}
		let _ = writeln!(
			out,
			"RESTORE {what}FROM {}\nWITH {options}{checksum},\n\tNORECOVERY{stats};\nGO",
			sources(step)
		);
	}
}

/// `DBCC CHECKDB` that reads every page and lists what is damaged. SQL Server notes the pages it finds in
/// `msdb.dbo.suspect_pages`, where the page restore picks them up.
pub fn check_script(database: &str) -> String {
	format!(
		"-- Reads the whole database, which can take long and slow it down.\n-- Pages that can't be read or have a wrong checksum are noted in msdb.dbo.suspect_pages; the messages name every error.\nDBCC CHECKDB ({}) WITH PHYSICAL_ONLY, NO_INFOMSGS, ALL_ERRORMSGS;\nGO\n",
		quote_string(database)
	)
}

/// `'…'` (varchar: `RESTORE … PAGE` takes no nvarchar(max)); only digits, `:` and `,` go in.
fn quote_varchar(text: &str) -> String {
	format!("'{}'", text.replace('\'', "''"))
}

/// `RESTORE VERIFYONLY` of each backup set (SSMS's "Verify Backup Media"): readable and complete, and with
/// `checksum` its page checksums too. Nothing is restored.
pub fn verify_script(steps: &[RestoreStep], checksum: bool) -> String {
	let mut out = String::new();
	for step in steps {
		let _ = writeln!(
			out,
			"RESTORE VERIFYONLY FROM {}\nWITH FILE = {}{};\nGO",
			sources(step),
			step.position,
			if checksum { ", CHECKSUM" } else { "" }
		);
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn step(kind: BackupType, position: u32) -> RestoreStep {
		RestoreStep {
			kind,
			files: vec!["/var/opt/mssql/backup/Shop.bak".into()],
			position,
			url: false,
			last_lsn: format!("{position}00"),
		}
	}

	#[test]
	fn single_full_restore_to_a_new_name_with_relocation() {
		let plan = RestorePlan {
			relocate: vec![
				("Shop".into(), "/var/opt/mssql/data/ShopCopy.mdf".into()),
				("Shop_log".into(), "/var/opt/mssql/data/ShopCopy_log.ldf".into()),
			],
			..RestorePlan::new("ShopCopy", vec![step(BackupType::Full, 1)])
		};
		assert_eq!(
			restore_script(&plan).expect("script"),
			"USE [master];\nGO\nRESTORE DATABASE [ShopCopy]\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 1,\n\tMOVE N'Shop' TO N'/var/opt/mssql/data/ShopCopy.mdf',\n\tMOVE N'Shop_log' TO N'/var/opt/mssql/data/ShopCopy_log.ldf',\n\tRECOVERY,\n\tSTATS = 5;\nGO\n"
		);
	}

	#[test]
	fn chain_with_tail_log_point_in_time_and_connections() {
		let plan = RestorePlan {
			replace: true,
			stop_at: Some("2026-11-07 10:15:00".into()),
			tail_log_backup: Some("/b/Shop_tail.trn".into()),
			close_connections: true,
			..RestorePlan::new(
				"Shop",
				vec![
					step(BackupType::Full, 1),
					step(BackupType::Differential, 2),
					step(BackupType::Log, 3),
				],
			)
		};
		let script = restore_script(&plan).expect("script");
		insta::assert_snapshot!("restore_chain_tail_log_point_in_time", script);
		let order = [
			"IF CONVERT(nvarchar(60), DATABASEPROPERTYEX(N'Shop', 'Status')) = N'ONLINE'\n\tALTER DATABASE [Shop] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;",
			"BACKUP LOG [Shop]\nTO DISK = N'/b/Shop_tail.trn'\nWITH FORMAT,\n\tINIT,",
			"NORECOVERY,\n\tSTATS = 5;\nGO",
			"IF ISNULL(CONVERT(nvarchar(60), DATABASEPROPERTYEX(N'Shop', 'Status')), N'') <> N'RESTORING'\nBEGIN",
			"RETURN;\nEND\nRESTORE DATABASE [Shop]\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 1,\n\tREPLACE,\n\tNORECOVERY,",
			"RESTORE DATABASE [Shop]\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 2,\n\tNORECOVERY,",
			// Each log gets there or not: the first that does brings the database back, the others are skipped.
			"= N'RESTORING'\nRESTORE LOG [Shop]\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 3,\n\tSTOPAT = N'2026-11-07T10:15:00',\n\tRECOVERY,",
			"= N'RESTORING'\nRESTORE LOG [Shop]\nFROM DISK = N'/b/Shop_tail.trn'\nWITH FILE = 1,\n\tSTOPAT = N'2026-11-07T10:15:00',\n\tRECOVERY,",
			"ALTER DATABASE [Shop] SET MULTI_USER;",
		];
		let mut at = 0;
		for part in order {
			let found = script[at..]
				.find(part)
				.unwrap_or_else(|| panic!("{part}\n---\n{script}"));
			at += found + part.len();
		}
	}

	#[test]
	fn standby_and_invalid_plans() {
		let plan = RestorePlan {
			recovery: Recovery::Standby("/b/undo.dat".into()),
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1)])
		};
		assert!(
			restore_script(&plan)
				.expect("script")
				.contains("STANDBY = N'/b/undo.dat'")
		);
		assert!(restore_script(&RestorePlan::new("Shop", vec![])).is_err());
	}

	#[test]
	fn replication_and_restricted_user_go_with_recovery() {
		let plan = RestorePlan {
			keep_replication: true,
			restricted_user: true,
			close_connections: true,
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1), step(BackupType::Log, 2)])
		};
		let script = restore_script(&plan).expect("script");
		let (first, last) = script.split_once("FILE = 2").expect("two steps");
		assert!(!first.contains("KEEP_REPLICATION") && !first.contains("RESTRICTED_USER,"));
		assert!(last.contains("KEEP_REPLICATION,\n\tRESTRICTED_USER,\n\tRECOVERY"));
		assert!(last.contains("SET RESTRICTED_USER;") && !last.contains("MULTI_USER"));
	}

	#[test]
	fn online_file_restore_never_takes_the_database_away() {
		let plan = RestorePlan {
			scope: RestoreScope::Files(vec!["Shop_data2".into()]),
			online: true,
			tail_log_backup: Some("/b/Shop_now.trn".into()),
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1), step(BackupType::Log, 3)])
		};
		let script = restore_script(&plan).expect("script");
		insta::assert_snapshot!("restore_file_online", script);
		assert!(
			!script.contains("SINGLE_USER")
				&& !script.contains("BACKUP LOG [Shop]\nTO DISK = N'/b/Shop_now.trn'\nWITH NORECOVERY")
		);
		assert_eq!(
			check_script("It's").lines().nth(2),
			Some("DBCC CHECKDB (N'It''s') WITH PHYSICAL_ONLY, NO_INFOMSGS, ALL_ERRORMSGS;")
		);
	}

	#[test]
	fn stops_at_a_marked_transaction() {
		use ssmw_domain::backup::StopMark;
		let plan = RestorePlan {
			tail_log_backup: Some("/b/Shop_tail.trn".into()),
			keep_cdc: true,
			broker: Broker::New,
			stop_mark: Some(StopMark {
				mark: "Price's update".into(),
				before: true,
				after: Some("2026-12-16T18:30:57.803".into()),
			}),
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1), step(BackupType::Log, 2)])
		};
		insta::assert_snapshot!("restore_to_a_mark", restore_script(&plan).expect("script"));
		let steps = restore_steps(&plan).expect("steps");
		assert_eq!(steps.len(), 4);
		assert!(steps[0].backs_up && !steps[0].text.contains("RESTORE DATABASE"));
		// Every log may hold the mark, and none is restored once one did.
		for log in &steps[2..] {
			assert!(
				log.text.starts_with("IF ") && log.text.contains("= N'RESTORING'\nRESTORE LOG [Shop]"),
				"{}",
				log.text
			);
			assert!(log.text.contains(
				"KEEP_CDC,\n\tNEW_BROKER,\n\tSTOPBEFOREMARK = N'Price''s update' AFTER N'2026-12-16T18:30:57.803',\n\tRECOVERY,"
			));
		}
		let pages = RestorePlan {
			scope: RestoreScope::Files(vec!["Shop".into()]),
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1)])
		};
		assert!(restore_steps(&pages).is_err(), "never the whole database instead");
	}

	#[test]
	fn managed_instance_restores_from_url_without_options() {
		let plan = RestorePlan {
			managed_instance: true,
			..RestorePlan::new(
				"Shop",
				vec![RestoreStep {
					kind: BackupType::Full,
					files: vec!["https://acct.blob.core.windows.net/c/Shop.bak".into()],
					position: 1,
					url: true,
					last_lsn: String::new(),
				}],
			)
		};
		assert_eq!(
			restore_script(&plan).expect("script"),
			"RESTORE DATABASE [Shop]\nFROM URL = N'https://acct.blob.core.windows.net/c/Shop.bak';\nGO\n"
		);
	}

	#[test]
	fn verify_each_set() {
		let script = verify_script(&[step(BackupType::Full, 1), step(BackupType::Log, 2)], true);
		assert_eq!(
			script,
			"RESTORE VERIFYONLY FROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 1, CHECKSUM;\nGO\nRESTORE VERIFYONLY FROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 2, CHECKSUM;\nGO\n"
		);
	}

	#[test]
	fn page_restore_is_offline_and_stops_on_failure() {
		use ssmw_domain::backup::PageId;
		let plan = RestorePlan {
			scope: RestoreScope::Pages(vec![PageId { file: 1, page: 57 }, PageId { file: 1, page: 202 }]),
			tail_log_backup: Some("/b/Shop_tail.trn".into()),
			..RestorePlan::new(
				"Shop",
				vec![
					step(BackupType::Full, 1),
					step(BackupType::Differential, 2),
					step(BackupType::Log, 3),
				],
			)
		};
		let script = restore_script(&plan).expect("script");
		insta::assert_snapshot!("restore_pages_in_place", script);
		let order = [
			"IF ISNULL((SELECT recovery_model FROM sys.databases WHERE name = N'Shop'), 3) NOT IN (1, 2)",
			"AND b.last_lsn > 300 AND b.family_guid =",
			"ALTER DATABASE [Shop] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;\nBACKUP LOG [Shop]\nTO DISK = N'/b/Shop_tail.trn'\nWITH COPY_ONLY,",
			"NORECOVERY,\n\tSTATS = 5;\nGO",
			"<> N'RESTORING'\nBEGIN",
			"DECLARE @pages varchar(8000) = '1:57,1:202';\nRESTORE DATABASE [Shop]\n\tPAGE = @pages\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 1,\n\tNORECOVERY,",
			// The differential: no PAGE clause.
			"RESTORE DATABASE [Shop]\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 2,\n\tNORECOVERY,",
			"RESTORE LOG [Shop]\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 3,\n\tNORECOVERY",
			"RESTORE LOG [Shop]\nFROM DISK = N'/b/Shop_tail.trn'\nWITH FILE = 1,\n\tRECOVERY,",
			"= N'ONLINE'\n\tALTER DATABASE [Shop] SET MULTI_USER;\nELSE\n\tRAISERROR(",
		];
		let mut at = 0;
		for part in order {
			let found = script[at..]
				.find(part)
				.unwrap_or_else(|| panic!("{part}\n---\n{script}"));
			at += found + part.len();
		}
		let files = RestorePlan {
			scope: RestoreScope::Files(vec!["Shop_data2".into()]),
			relocate: vec![("Shop_data2".into(), "/new/Shop_data2.ndf".into())],
			..plan
		};
		let script = restore_script(&files).expect("files");
		assert!(script.contains("RESTORE DATABASE [Shop]\n\tFILE = N'Shop_data2'\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 1,\n\tMOVE N'Shop_data2' TO N'/new/Shop_data2.ndf',"), "{script}");
		assert!(
			script.contains(
				"RESTORE DATABASE [Shop]\n\tFILE = N'Shop_data2'\nFROM DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH FILE = 2,"
			),
			"{script}"
		);
	}
}
