//! CREATE DATABASE (SSMS's New Database dialog) and the settings that follow it; ALTER DATABASE for the Database
//! Properties page (only what changed).

use std::fmt::Write as _;

use ssmw_domain::database::{
	AttachDatabase, CaptureMode, ChangeTracking, DatabaseOptions, DatabaseOptionsChange, DatabaseTask, FilesChange,
	Growth, MaxSize, NewDatabase, NewFile, QueryStoreMode, QueryStoreOptions, ShrinkFile, UserAccess,
};
use ssmw_domain::server::Engine;
use ssmw_tsql::{QuoteError, quote_ident, quote_string};

fn file_spec(f: &NewFile) -> String {
	let mut spec = format!(
		"( NAME = {}, FILENAME = {}, SIZE = {}MB",
		quote_string(f.logical_name.trim()),
		quote_string(f.path.trim()),
		f.size_mb
	);
	match f.max_size_mb {
		Some(max) => {
			let _ = write!(spec, ", MAXSIZE = {max}MB");
		}
		None => spec.push_str(", MAXSIZE = UNLIMITED"),
	}
	match f.growth {
		Growth::Megabytes(mb) => {
			let _ = write!(spec, ", FILEGROWTH = {mb}MB");
		}
		Growth::Percent(p) => {
			let _ = write!(spec, ", FILEGROWTH = {p}%");
		}
		Growth::None => spec.push_str(", FILEGROWTH = 0"),
	}
	spec.push_str(" )");
	spec
}

/// The script, from `master`. Call [`NewDatabase::problems`] first.
pub fn create_database_script(db: &NewDatabase) -> Result<String, QuoteError> {
	let name = quote_ident(db.name.trim())?;
	let mut out = format!("USE [master];\nGO\nCREATE DATABASE {name}");
	let data: Vec<&NewFile> = db.files.iter().filter(|f| !f.log).collect();
	let logs: Vec<&NewFile> = db.files.iter().filter(|f| f.log).collect();
	if !data.is_empty() {
		let _ = write!(
			out,
			"\nON PRIMARY\n{}",
			data.iter().map(|f| file_spec(f)).collect::<Vec<_>>().join(",\n")
		);
	}
	if !logs.is_empty() {
		let _ = write!(
			out,
			"\nLOG ON\n{}",
			logs.iter().map(|f| file_spec(f)).collect::<Vec<_>>().join(",\n")
		);
	}
	// Checked by `problems`: letters, digits and underscores only.
	if let Some(collation) = db.collation.as_deref().filter(|c| !c.is_empty()) {
		let _ = write!(out, "\nCOLLATE {collation}");
	}
	out.push_str(";\nGO\n");
	if let Some(level) = db.compatibility {
		let _ = writeln!(out, "ALTER DATABASE {name} SET COMPATIBILITY_LEVEL = {level};");
	}
	if let Some(recovery) = db.recovery {
		let _ = writeln!(out, "ALTER DATABASE {name} SET RECOVERY {};", recovery.keyword());
	}
	if let Some(owner) = db.owner.as_deref().filter(|o| !o.trim().is_empty()) {
		let _ = writeln!(
			out,
			"ALTER AUTHORIZATION ON DATABASE::{name} TO {};",
			quote_ident(owner.trim())?
		);
	}
	if db.compatibility.is_some() || db.recovery.is_some() || db.owner.is_some() {
		out.push_str("GO\n");
	}
	Ok(out)
}

fn on_off(on: bool) -> &'static str {
	if on { "ON" } else { "OFF" }
}

/// One `ALTER DATABASE … SET` line; `wait`: one that waits for other sessions, ended with `exclusive`.
fn set(out: &mut String, name: &str, exclusive: &str, clause: &str, wait: bool) {
	let _ = writeln!(
		out,
		"ALTER DATABASE {name} SET {clause}{};",
		if wait { exclusive } else { "" }
	);
}

/// `SET CHANGE_TRACKING …` for a change, if any.
fn change_tracking_clause(b: Option<ChangeTracking>, a: Option<ChangeTracking>) -> Option<String> {
	let (b, a) = (b?, a?);
	if a == b {
		return None;
	}
	let settings = format!(
		"(CHANGE_RETENTION = {} {}, AUTO_CLEANUP = {})",
		a.retention,
		a.unit.keyword(),
		on_off(a.auto_cleanup)
	);
	Some(match (b.on, a.on) {
		(true, false) => "CHANGE_TRACKING = OFF".to_owned(),
		(false, true) => format!("CHANGE_TRACKING = ON {settings}"),
		(true, true) => format!("CHANGE_TRACKING {settings}"),
		(false, false) => return None,
	})
}

/// `SET QUERY_STORE …` for a change, if any: only the settings that changed (all of them when it is turned on).
fn query_store_clause(b: Option<QueryStoreOptions>, a: Option<QueryStoreOptions>) -> Option<String> {
	let (b, a) = (b?, a?);
	if a == b || a.mode == QueryStoreMode::Other {
		return None;
	}
	if a.mode == QueryStoreMode::Off {
		return (b.mode != QueryStoreMode::Off).then(|| "QUERY_STORE = OFF".to_owned());
	}
	let all = b.mode == QueryStoreMode::Off;
	let mut items = Vec::new();
	if all || a.mode != b.mode {
		let mode = if a.mode == QueryStoreMode::ReadOnly {
			"READ_ONLY"
		} else {
			"READ_WRITE"
		};
		items.push(format!("OPERATION_MODE = {mode}"));
	}
	if all || a.flush_seconds != b.flush_seconds {
		items.push(format!("DATA_FLUSH_INTERVAL_SECONDS = {}", a.flush_seconds));
	}
	if all || a.interval_minutes != b.interval_minutes {
		items.push(format!("INTERVAL_LENGTH_MINUTES = {}", a.interval_minutes));
	}
	if all || a.max_size_mb != b.max_size_mb {
		items.push(format!("MAX_STORAGE_SIZE_MB = {}", a.max_size_mb));
	}
	// A custom capture policy stays as it is.
	if (all || a.capture != b.capture) && a.capture != CaptureMode::Custom {
		items.push(format!("QUERY_CAPTURE_MODE = {}", a.capture.keyword()));
	}
	if all || a.size_cleanup != b.size_cleanup {
		items.push(format!(
			"SIZE_BASED_CLEANUP_MODE = {}",
			if a.size_cleanup { "AUTO" } else { "OFF" }
		));
	}
	if all || a.stale_days != b.stale_days {
		items.push(format!(
			"CLEANUP_POLICY = (STALE_QUERY_THRESHOLD_DAYS = {})",
			a.stale_days
		));
	}
	if all || a.max_plans != b.max_plans {
		items.push(format!("MAX_PLANS_PER_QUERY = {}", a.max_plans));
	}
	if let Some(wait) = a.wait_stats.filter(|w| all || Some(*w) != b.wait_stats) {
		items.push(format!("WAIT_STATS_CAPTURE_MODE = {}", on_off(wait)));
	}
	Some(format!("QUERY_STORE = ON ({})", items.join(", ")))
}

/// The `ALTER DATABASE … SET` statements for what changed, in an order that works: leaving single-user or read-only
/// first, entering them last; empty when nothing changed. Run from master (or, on Azure SQL Database, the database
/// itself). Call [`DatabaseOptionsChange::problems`] first.
#[allow(clippy::too_many_lines, reason = "one statement per option, in the order they run")]
pub fn database_options_script(change: &DatabaseOptionsChange) -> Result<String, QuoteError> {
	// A name read back from the catalog: kept as it is (a leading space is legal).
	let name = quote_ident(&change.database)?;
	let (b, a): (&DatabaseOptions, &DatabaseOptions) = (&change.before, &change.after);
	// Statements that wait for other sessions: fail at once, or roll their work back.
	let exclusive = if change.close_connections {
		" WITH ROLLBACK IMMEDIATE"
	} else {
		" WITH NO_WAIT"
	};
	let mut out = String::new();
	// Out of single-user before anything else (another session may hold the one connection), into it last.
	if b.access != a.access && (a.access == UserAccess::Multi || b.access == UserAccess::Single) {
		set(&mut out, &name, exclusive, a.access.keyword(), true);
	}
	if b.read_only && !a.read_only {
		set(&mut out, &name, exclusive, "READ_WRITE", true);
	}
	if let Some(recovery) = a.recovery.filter(|r| Some(*r) != b.recovery) {
		set(
			&mut out,
			&name,
			exclusive,
			&format!("RECOVERY {}", recovery.keyword()),
			false,
		);
	}
	if a.compatibility != b.compatibility {
		set(
			&mut out,
			&name,
			exclusive,
			&format!("COMPATIBILITY_LEVEL = {}", a.compatibility),
			false,
		);
	}
	if a.contained != b.contained {
		set(
			&mut out,
			&name,
			exclusive,
			if a.contained {
				"CONTAINMENT = PARTIAL"
			} else {
				"CONTAINMENT = NONE"
			},
			true,
		);
	}
	if a.page_verify != b.page_verify {
		set(
			&mut out,
			&name,
			exclusive,
			&format!("PAGE_VERIFY {}", a.page_verify.keyword()),
			false,
		);
	}
	for (on, was, option) in [
		(a.auto_close, b.auto_close, "AUTO_CLOSE"),
		(a.auto_shrink, b.auto_shrink, "AUTO_SHRINK"),
	] {
		if on != was {
			set(&mut out, &name, exclusive, &format!("{option} {}", on_off(on)), false);
		}
	}
	if a.auto_create_stats != b.auto_create_stats
		|| (a.auto_create_stats && a.auto_create_stats_incremental != b.auto_create_stats_incremental)
	{
		if a.auto_create_stats {
			set(
				&mut out,
				&name,
				exclusive,
				&format!(
					"AUTO_CREATE_STATISTICS ON (INCREMENTAL = {})",
					on_off(a.auto_create_stats_incremental)
				),
				false,
			);
		} else {
			set(&mut out, &name, exclusive, "AUTO_CREATE_STATISTICS OFF", false);
		}
	}
	for (on, was, option) in [
		(a.auto_update_stats, b.auto_update_stats, "AUTO_UPDATE_STATISTICS"),
		(
			a.auto_update_stats_async,
			b.auto_update_stats_async,
			"AUTO_UPDATE_STATISTICS_ASYNC",
		),
	] {
		if on != was {
			set(&mut out, &name, exclusive, &format!("{option} {}", on_off(on)), false);
		}
	}
	if a.read_committed_snapshot != b.read_committed_snapshot {
		set(
			&mut out,
			&name,
			exclusive,
			&format!("READ_COMMITTED_SNAPSHOT {}", on_off(a.read_committed_snapshot)),
			true,
		);
	}
	if a.snapshot_isolation != b.snapshot_isolation {
		set(
			&mut out,
			&name,
			exclusive,
			&format!("ALLOW_SNAPSHOT_ISOLATION {}", on_off(a.snapshot_isolation)),
			false,
		);
	}
	for (on, was, option) in [
		(a.ansi_null_default, b.ansi_null_default, "ANSI_NULL_DEFAULT"),
		(a.ansi_nulls, b.ansi_nulls, "ANSI_NULLS"),
		(a.ansi_padding, b.ansi_padding, "ANSI_PADDING"),
		(a.ansi_warnings, b.ansi_warnings, "ANSI_WARNINGS"),
		(a.arithabort, b.arithabort, "ARITHABORT"),
		(
			a.concat_null_yields_null,
			b.concat_null_yields_null,
			"CONCAT_NULL_YIELDS_NULL",
		),
		(a.numeric_roundabort, b.numeric_roundabort, "NUMERIC_ROUNDABORT"),
		(a.quoted_identifier, b.quoted_identifier, "QUOTED_IDENTIFIER"),
		(a.recursive_triggers, b.recursive_triggers, "RECURSIVE_TRIGGERS"),
		(
			a.cursor_close_on_commit,
			b.cursor_close_on_commit,
			"CURSOR_CLOSE_ON_COMMIT",
		),
	] {
		if on != was {
			set(&mut out, &name, exclusive, &format!("{option} {}", on_off(on)), false);
		}
	}
	if a.cursor_default_local != b.cursor_default_local {
		set(
			&mut out,
			&name,
			exclusive,
			if a.cursor_default_local {
				"CURSOR_DEFAULT LOCAL"
			} else {
				"CURSOR_DEFAULT GLOBAL"
			},
			false,
		);
	}
	if a.parameterization_forced != b.parameterization_forced {
		set(
			&mut out,
			&name,
			exclusive,
			if a.parameterization_forced {
				"PARAMETERIZATION FORCED"
			} else {
				"PARAMETERIZATION SIMPLE"
			},
			false,
		);
	}
	if a.target_recovery_seconds != b.target_recovery_seconds {
		set(
			&mut out,
			&name,
			exclusive,
			&format!("TARGET_RECOVERY_TIME = {} SECONDS", a.target_recovery_seconds),
			false,
		);
	}
	if a.delayed_durability != b.delayed_durability {
		set(
			&mut out,
			&name,
			exclusive,
			&format!("DELAYED_DURABILITY = {}", a.delayed_durability.keyword()),
			false,
		);
	}
	if let Some(clause) = change_tracking_clause(b.change_tracking, a.change_tracking) {
		set(&mut out, &name, exclusive, &clause, false);
	}
	if let Some(clause) = query_store_clause(b.query_store, a.query_store) {
		set(&mut out, &name, exclusive, &clause, false);
	}
	if a.owner != b.owner
		&& let Some(owner) = a.owner.as_deref().filter(|o| !o.trim().is_empty())
	{
		let _ = writeln!(
			out,
			"ALTER AUTHORIZATION ON DATABASE::{name} TO {};",
			quote_ident(owner)?
		);
	}
	if !b.read_only && a.read_only {
		set(&mut out, &name, exclusive, "READ_ONLY", true);
	}
	if b.access != a.access && a.access != UserAccess::Multi && b.access != UserAccess::Single {
		set(&mut out, &name, exclusive, a.access.keyword(), true);
	}
	if out.is_empty() {
		return Ok(out);
	}
	// A database that stays read-only takes no other change (5004, 3906): read-write around them.
	if b.read_only && a.read_only {
		let mut around = String::new();
		set(&mut around, &name, exclusive, "READ_WRITE", true);
		around.push_str(&out);
		set(&mut around, &name, exclusive, "READ_ONLY", true);
		out = around;
	}
	// The first refusal stops the rest instead of leaving half the options changed.
	Ok(format!("SET XACT_ABORT ON;\n{out}"))
}

/// `FILEGROWTH = …`.
fn growth_clause(growth: Growth) -> String {
	match growth {
		Growth::Megabytes(mb) => format!("FILEGROWTH = {mb}MB"),
		Growth::Percent(p) => format!("FILEGROWTH = {p}%"),
		Growth::None => "FILEGROWTH = 0".to_owned(),
	}
}

/// `MAXSIZE = …`.
fn max_clause(max: MaxSize) -> String {
	match max {
		MaxSize::Unlimited => "MAXSIZE = UNLIMITED".to_owned(),
		MaxSize::Megabytes(mb) => format!("MAXSIZE = {mb}MB"),
	}
}

/// `statements` with the database to itself when `change` closes connections: single-user, then back to its access,
/// also when one of them fails. Its filegroups were read in it, so this login may go into it.
fn with_database_to_itself(out: &mut String, db: &str, change: &FilesChange, statements: &str) {
	if statements.is_empty() {
		return;
	}
	if change.close_connections && change.access != UserAccess::Single {
		let back = format!(
			"ALTER DATABASE {db} SET {} WITH ROLLBACK IMMEDIATE;\n{LEAVE}",
			change.access.keyword()
		);
		enter(out, db);
		let _ = write!(
			out,
			"ALTER DATABASE {db} SET SINGLE_USER WITH ROLLBACK IMMEDIATE;\nBEGIN TRY\n{statements}END TRY\nBEGIN \
			 CATCH\n{back}THROW;\nEND CATCH;\n{back}"
		);
	} else {
		out.push_str(statements);
	}
}

/// The Files and Filegroups sections' statements, in an order that works: new filegroups, filegroups made writable,
/// new files, changes to files (maximum size before size and growth, renames last), the default, grow-all and
/// read-only filegroups (single-user around the ones that need it when connections are closed), removed files,
/// removed filegroups. Empty when nothing changed. Call [`FilesChange::problems`] first.
#[allow(clippy::too_many_lines, reason = "one statement per change, in the order they run")]
pub fn files_script(change: &FilesChange) -> Result<String, QuoteError> {
	if change.files.is_empty() && change.filegroups.is_empty() {
		return Ok(String::new());
	}
	let db = quote_ident(&change.database)?;
	let mut out = String::new();
	for g in change.filegroups.iter().filter(|g| g.add) {
		let _ = writeln!(
			out,
			"ALTER DATABASE {db} ADD FILEGROUP {};",
			quote_ident(g.name.trim())?
		);
	}
	// Writable before its files change.
	let mut writable = String::new();
	for g in change
		.filegroups
		.iter()
		.filter(|g| !g.remove && g.read_only == Some(false))
	{
		let _ = writeln!(
			writable,
			"ALTER DATABASE {db} MODIFY FILEGROUP {} READ_WRITE;",
			quote_ident(g.name.trim())?
		);
	}
	with_database_to_itself(&mut out, &db, change, &writable);
	for f in &change.files {
		let Some(added) = f.added.as_ref().filter(|_| !f.remove) else {
			continue;
		};
		let mut spec = format!("( NAME = {}", quote_string(f.name.trim()));
		if let Some(path) = added.path.as_deref() {
			let _ = write!(spec, ", FILENAME = {}", quote_string(path.trim()));
		}
		if let Some(size) = f.size_mb {
			let _ = write!(spec, ", SIZE = {size}MB");
		}
		if let Some(max) = f.max_size {
			let _ = write!(spec, ", {}", max_clause(max));
		}
		if let Some(growth) = f.growth {
			let _ = write!(spec, ", {}", growth_clause(growth));
		}
		spec.push_str(" )");
		if added.log {
			let _ = writeln!(out, "ALTER DATABASE {db} ADD LOG FILE {spec};");
		} else if let Some(group) = added.filegroup.as_deref() {
			let _ = writeln!(
				out,
				"ALTER DATABASE {db} ADD FILE {spec} TO FILEGROUP {};",
				quote_ident(group)?
			);
		} else {
			let _ = writeln!(out, "ALTER DATABASE {db} ADD FILE {spec};");
		}
	}
	for f in change.files.iter().filter(|f| f.added.is_none() && !f.remove) {
		let name = quote_string(&f.name);
		// One property per MODIFY FILE.
		if let Some(max) = f.max_size {
			let _ = writeln!(
				out,
				"ALTER DATABASE {db} MODIFY FILE ( NAME = {name}, {} );",
				max_clause(max)
			);
		}
		if let Some(size) = f.size_mb {
			let _ = writeln!(
				out,
				"ALTER DATABASE {db} MODIFY FILE ( NAME = {name}, SIZE = {size}MB );"
			);
		}
		if let Some(growth) = f.growth {
			let _ = writeln!(
				out,
				"ALTER DATABASE {db} MODIFY FILE ( NAME = {name}, {} );",
				growth_clause(growth)
			);
		}
		if let Some(to) = f.rename.as_deref().map(str::trim).filter(|t| *t != f.name) {
			let _ = writeln!(
				out,
				"ALTER DATABASE {db} MODIFY FILE ( NAME = {name}, NEWNAME = {} );",
				quote_string(to)
			);
		}
	}
	let mut exclusive = String::new();
	for g in change.filegroups.iter().filter(|g| !g.remove) {
		let name = quote_ident(g.name.trim())?;
		if g.make_default {
			let _ = writeln!(out, "ALTER DATABASE {db} MODIFY FILEGROUP {name} DEFAULT;");
		}
		if let Some(all) = g.autogrow_all {
			let how = if all {
				"AUTOGROW_ALL_FILES"
			} else {
				"AUTOGROW_SINGLE_FILE"
			};
			let _ = writeln!(exclusive, "ALTER DATABASE {db} MODIFY FILEGROUP {name} {how};");
		}
		if g.read_only == Some(true) {
			let _ = writeln!(exclusive, "ALTER DATABASE {db} MODIFY FILEGROUP {name} READ_ONLY;");
		}
	}
	with_database_to_itself(&mut out, &db, change, &exclusive);
	for f in change.files.iter().filter(|f| f.remove && f.added.is_none()) {
		let _ = writeln!(out, "ALTER DATABASE {db} REMOVE FILE {};", quote_ident(&f.name)?);
	}
	for g in change.filegroups.iter().filter(|g| g.remove && !g.add) {
		let _ = writeln!(out, "ALTER DATABASE {db} REMOVE FILEGROUP {};", quote_ident(&g.name)?);
	}
	if out.is_empty() {
		return Ok(out);
	}
	Ok(format!("SET XACT_ABORT ON;\n{out}"))
}

/// What a task's script needs to know about the database as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "independent facts about one database")]
pub struct TaskContext {
	pub engine: Engine,
	pub online: bool,
	/// It updates statistics asynchronously: that background work takes a connection in the database, so it is turned
	/// off while the database is single-user and on again after.
	pub async_stats: bool,
	/// Who may connect now: restored afterwards (and on failure) instead of opening it to everyone.
	pub access: UserAccess,
	/// A database snapshot (it can't go single-user).
	pub snapshot: bool,
	/// This login may go into it: a script with `USE` of a database it can't enter doesn't even start.
	pub enters: bool,
}

impl TaskContext {
	/// Whether other sessions can be closed: single-user needs the database online, isn't for snapshots or Azure, and a
	/// single-user database already is.
	fn can_close(&self) -> bool {
		self.online
			&& !self.snapshot
			&& self.access != UserAccess::Single
			&& !matches!(self.engine, Engine::AzureSqlDatabase | Engine::AzureSqlManagedInstance)
	}
}

/// Puts `name` back as it was: its access (rolling back whoever took the one connection meanwhile) and its
/// asynchronous statistics.
fn restore(out: &mut String, name: &str, ctx: &TaskContext) {
	let _ = writeln!(
		out,
		"ALTER DATABASE {name} SET {} WITH ROLLBACK IMMEDIATE;",
		ctx.access.keyword()
	);
	if ctx.async_stats {
		let _ = writeln!(out, "ALTER DATABASE {name} SET AUTO_UPDATE_STATISTICS_ASYNC ON;");
	}
}

/// [`restore`] after a rename. SQL Server lets go of the database for a moment while it changes the name, and another
/// connection can take the one place: this tries for ten seconds, so the database isn't left single-user.
fn restore_renamed(out: &mut String, name: &str, ctx: &TaskContext) {
	let mut back = String::new();
	restore(&mut back, name, ctx);
	if back.is_empty() {
		return;
	}
	let _ = write!(
		out,
		"DECLARE @tries int = 0;\nWHILE @tries < 40\nBEGIN TRY\n{back}SET @tries = 40;\nEND TRY\nBEGIN CATCH\nSET @tries += \
		 1;\nIF @tries = 40\n\tTHROW;\nWAITFOR DELAY '00:00:00.250';\nEND CATCH;\n"
	);
}

/// Goes into the database before it becomes single-user: from `master`, a connection that was waiting to get in is
/// faster than the next statement and takes the one place. Ends with [`LEAVE`].
fn enter(out: &mut String, name: &str) {
	let _ = writeln!(out, "SET DEADLOCK_PRIORITY HIGH;\nUSE {name};");
}

/// Back to where the script started.
const LEAVE: &str = "USE [master];\nSET DEADLOCK_PRIORITY NORMAL;\n";

/// `body` with the database to itself: asynchronous statistics off, `SET SINGLE_USER WITH ROLLBACK IMMEDIATE`, and
/// `body` in a TRY that puts the database back if it fails; just `body` when connections aren't closed. With `inside`,
/// for a body that works in the database, the script goes into it first; the caller adds [`LEAVE`] at the end.
fn exclusively(out: &mut String, name: &str, close: bool, inside: bool, ctx: &TaskContext, body: &str) {
	if !close {
		out.push_str(body);
		return;
	}
	if inside {
		enter(out, name);
	}
	if ctx.async_stats {
		let _ = writeln!(out, "ALTER DATABASE {name} SET AUTO_UPDATE_STATISTICS_ASYNC OFF;");
	}
	let _ = write!(
		out,
		"ALTER DATABASE {name} SET SINGLE_USER WITH ROLLBACK IMMEDIATE;\nBEGIN TRY\n{body}END TRY\nBEGIN CATCH\n"
	);
	restore(out, name, ctx);
	if inside {
		out.push_str(LEAVE);
	}
	out.push_str("THROW;\nEND CATCH;\n");
}

/// The script for a database task on `database`, and the database the query window should run it in (`None`:
/// master). Call [`DatabaseTask::problems`] first.
pub fn database_task_script(
	database: &str,
	task: &DatabaseTask,
	ctx: &TaskContext,
) -> Result<(String, Option<String>), QuoteError> {
	let name = quote_ident(database)?;
	let mut out = String::new();
	let mut run_in = None;
	match task {
		DatabaseTask::TakeOffline { close_connections } => {
			let end = if *close_connections {
				"ROLLBACK IMMEDIATE"
			} else {
				"NO_WAIT"
			};
			let _ = writeln!(out, "ALTER DATABASE {name} SET OFFLINE WITH {end};");
		}
		DatabaseTask::BringOnline => {
			let _ = writeln!(out, "ALTER DATABASE {name} SET ONLINE;");
		}
		DatabaseTask::Rename { to, close_connections } => {
			let to = quote_ident(to.trim())?;
			let close = *close_connections && ctx.can_close();
			exclusively(
				&mut out,
				&name,
				close,
				ctx.enters,
				ctx,
				&format!("ALTER DATABASE {name} MODIFY NAME = {to};\n"),
			);
			if close {
				restore_renamed(&mut out, &to, ctx);
				if ctx.enters {
					out.push_str(LEAVE);
				}
			}
		}
		DatabaseTask::Delete {
			close_connections,
			delete_history,
		} => {
			if ctx.engine == Engine::AzureSqlDatabase {
				// The only statement in its batch there.
				let _ = writeln!(out, "DROP DATABASE {name};");
				return Ok((out, None));
			}
			let close = *close_connections && ctx.can_close();
			exclusively(&mut out, &name, close, false, ctx, &format!("DROP DATABASE {name};\n"));
			// After the drop, so a refused drop keeps the history; only where this login may (sysadmin by default).
			if *delete_history && ctx.engine == Engine::SqlServer {
				let _ = writeln!(
					out,
					"IF HAS_PERMS_BY_NAME(N'msdb.dbo.sp_delete_database_backuphistory', N'OBJECT', N'EXECUTE') = 1\n\t\
					 EXEC msdb.dbo.sp_delete_database_backuphistory @database_name = {};",
					quote_string(database)
				);
			}
		}
		DatabaseTask::ShrinkDatabase { reorganize } => {
			let how = reorganize.map_or_else(|| "TRUNCATEONLY".to_owned(), |p| p.to_string());
			let _ = writeln!(out, "DBCC SHRINKDATABASE ({}, {how});", quote_string(database));
			run_in = Some(database.to_owned());
		}
		DatabaseTask::ShrinkFile { file, how } => {
			let how = match how {
				ShrinkFile::Release => "0, TRUNCATEONLY".to_owned(),
				ShrinkFile::Target(mb) => mb.to_string(),
				ShrinkFile::Empty => "EMPTYFILE".to_owned(),
			};
			let _ = writeln!(out, "DBCC SHRINKFILE ({}, {how});", quote_string(file));
			run_in = Some(database.to_owned());
		}
		DatabaseTask::Detach {
			close_connections,
			update_statistics,
		} => {
			let close = *close_connections && ctx.can_close();
			let body = format!(
				"EXEC master.dbo.sp_detach_db @dbname = {}, @skipchecks = N'{}';\n",
				quote_string(database),
				if *update_statistics { "false" } else { "true" }
			);
			exclusively(&mut out, &name, close, false, ctx, &body);
		}
	}
	Ok((out, run_in))
}

/// `CREATE DATABASE … FOR ATTACH` (or `FOR ATTACH_REBUILD_LOG`), then the owner if it attached. Call
/// [`AttachDatabase::problems`] first.
pub fn attach_database_script(db: &AttachDatabase) -> Result<String, QuoteError> {
	let name = quote_ident(db.name.trim())?;
	let files: Vec<String> = db
		.files
		.iter()
		.map(|f| f.trim())
		.filter(|f| !f.is_empty())
		.map(|f| format!("( FILENAME = {} )", quote_string(f)))
		.collect();
	let mode = if db.rebuild_log {
		"FOR ATTACH_REBUILD_LOG"
	} else {
		"FOR ATTACH"
	};
	let mut out = format!("CREATE DATABASE {name} ON\n{}\n{mode};\n", files.join(",\n"));
	if let Some(owner) = db.owner.as_deref().filter(|o| !o.trim().is_empty()) {
		let _ = writeln!(
			out,
			"IF DB_ID({}) IS NOT NULL\n\tALTER AUTHORIZATION ON DATABASE::{name} TO {};",
			quote_string(db.name.trim()),
			quote_ident(owner)?
		);
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use ssmw_domain::database::RecoveryModel;

	#[test]
	fn create_with_files_and_settings() {
		let db = NewDatabase {
			name: "Sh]op".into(),
			owner: Some("sa".into()),
			files: vec![
				NewFile {
					logical_name: "Shop".into(),
					log: false,
					path: "/var/opt/mssql/data/Shop.mdf".into(),
					size_mb: 8,
					growth: Growth::Megabytes(64),
					max_size_mb: None,
				},
				NewFile {
					logical_name: "Shop_log".into(),
					log: true,
					path: "/var/opt/mssql/data/Shop_log.ldf".into(),
					size_mb: 8,
					growth: Growth::Percent(10),
					max_size_mb: Some(2048),
				},
			],
			collation: Some("Latin1_General_100_CI_AS_SC_UTF8".into()),
			recovery: Some(RecoveryModel::Simple),
			compatibility: Some(160),
		};
		assert_eq!(
			create_database_script(&db).expect("script"),
			"USE [master];\nGO\nCREATE DATABASE [Sh]]op]\nON PRIMARY\n( NAME = N'Shop', FILENAME = \
			 N'/var/opt/mssql/data/Shop.mdf', SIZE = 8MB, MAXSIZE = UNLIMITED, FILEGROWTH = 64MB )\nLOG ON\n( NAME = \
			 N'Shop_log', FILENAME = N'/var/opt/mssql/data/Shop_log.ldf', SIZE = 8MB, MAXSIZE = 2048MB, FILEGROWTH = 10% \
			 )\nCOLLATE Latin1_General_100_CI_AS_SC_UTF8;\nGO\nALTER DATABASE [Sh]]op] SET COMPATIBILITY_LEVEL = 160;\n\
			 ALTER DATABASE [Sh]]op] SET RECOVERY SIMPLE;\nALTER AUTHORIZATION ON DATABASE::[Sh]]op] TO [sa];\nGO\n"
		);
		let plain = NewDatabase {
			name: "Plain".into(),
			..NewDatabase::default()
		};
		assert_eq!(
			create_database_script(&plain).expect("script"),
			"USE [master];\nGO\nCREATE DATABASE [Plain];\nGO\n"
		);
	}

	#[test]
	fn only_changed_options_are_scripted_in_an_order_that_works() {
		use ssmw_domain::database::{DatabaseOptions, DatabaseOptionsChange, PageVerify, RecoveryModel, UserAccess};
		let before = DatabaseOptions {
			owner: Some("sa".into()),
			recovery: Some(RecoveryModel::Full),
			compatibility: 150,
			access: UserAccess::Single,
			auto_create_stats: true,
			..DatabaseOptions::default()
		};
		let mut change = DatabaseOptionsChange {
			database: "Sh]op".into(),
			before: before.clone(),
			after: before,
			close_connections: false,
		};
		assert_eq!(database_options_script(&change).expect("script"), "", "nothing changed");
		let a = &mut change.after;
		a.access = UserAccess::Multi;
		a.recovery = Some(RecoveryModel::Simple);
		a.compatibility = 160;
		a.auto_create_stats_incremental = true;
		a.read_committed_snapshot = true;
		a.page_verify = PageVerify::None;
		a.read_only = true;
		a.owner = Some("o'wner".into());
		assert_eq!(
			database_options_script(&change).expect("script"),
			"SET XACT_ABORT ON;\nALTER DATABASE [Sh]]op] SET MULTI_USER WITH NO_WAIT;\nALTER DATABASE [Sh]]op] SET \
			 RECOVERY SIMPLE;\n\
			 ALTER DATABASE [Sh]]op] SET COMPATIBILITY_LEVEL = 160;\nALTER DATABASE [Sh]]op] SET PAGE_VERIFY NONE;\n\
			 ALTER DATABASE [Sh]]op] SET AUTO_CREATE_STATISTICS ON (INCREMENTAL = ON);\nALTER DATABASE [Sh]]op] SET \
			 READ_COMMITTED_SNAPSHOT ON WITH NO_WAIT;\nALTER AUTHORIZATION ON DATABASE::[Sh]]op] TO [o'wner];\nALTER \
			 DATABASE [Sh]]op] SET READ_ONLY WITH NO_WAIT;\n"
		);
		change.close_connections = true;
		change.before.access = UserAccess::Multi;
		change.after.access = UserAccess::Restricted;
		let script = database_options_script(&change).expect("script");
		assert!(script.ends_with(
			"SET READ_ONLY WITH ROLLBACK IMMEDIATE;\nALTER DATABASE [Sh]]op] SET RESTRICTED_USER WITH ROLLBACK \
			 IMMEDIATE;\n"
		));
	}
	#[test]
	fn a_read_only_database_is_made_writable_around_its_changes() {
		use ssmw_domain::database::{DatabaseOptions, DatabaseOptionsChange, UserAccess};
		let before = DatabaseOptions {
			read_only: true,
			access: UserAccess::Single,
			compatibility: 160,
			..DatabaseOptions::default()
		};
		let mut change = DatabaseOptionsChange {
			database: "d".into(),
			before: before.clone(),
			after: before,
			close_connections: true,
		};
		change.after.auto_shrink = true;
		change.after.access = UserAccess::Restricted;
		assert_eq!(
			database_options_script(&change).expect("script"),
			"SET XACT_ABORT ON;\nALTER DATABASE [d] SET READ_WRITE WITH ROLLBACK IMMEDIATE;\nALTER DATABASE [d] SET \
			 RESTRICTED_USER WITH ROLLBACK IMMEDIATE;\nALTER DATABASE [d] SET AUTO_SHRINK ON;\nALTER DATABASE [d] SET \
			 READ_ONLY WITH ROLLBACK IMMEDIATE;\n"
		);
	}
	#[test]
	fn a_rename_goes_only_into_a_database_this_login_can_enter() {
		let rename = DatabaseTask::Rename {
			to: "b".into(),
			close_connections: true,
		};
		let script = |enters: bool| {
			let ctx = TaskContext {
				engine: Engine::SqlServer,
				online: true,
				async_stats: false,
				access: UserAccess::Multi,
				snapshot: false,
				enters,
			};
			database_task_script("a", &rename, &ctx).expect("script").0
		};
		assert!(script(true).contains("USE [a];"));
		assert!(
			!script(false).contains("USE "),
			"with a USE of a database it can't enter, the script wouldn't even start"
		);
	}
	#[test]
	#[allow(clippy::too_many_lines, reason = "every task with its script")]
	fn database_tasks_script_like_ssms_but_safer() {
		use ssmw_domain::database::{AttachDatabase, DatabaseTask, ShrinkFile};
		let ctx = TaskContext {
			engine: Engine::SqlServer,
			online: true,
			async_stats: true,
			access: UserAccess::Restricted,
			snapshot: false,
			enters: true,
		};
		let script = |task: &DatabaseTask, ctx: &TaskContext| database_task_script("Sh]o'p", task, ctx).expect("script");
		assert_eq!(
			script(
				&DatabaseTask::TakeOffline {
					close_connections: false
				},
				&ctx
			)
			.0,
			"ALTER DATABASE [Sh]]o'p] SET OFFLINE WITH NO_WAIT;\n"
		);
		assert_eq!(
			script(
				&DatabaseTask::Rename {
					to: "New]".into(),
					close_connections: true
				},
				&ctx
			)
			.0,
			"SET DEADLOCK_PRIORITY HIGH;\nUSE [Sh]]o'p];\nALTER DATABASE [Sh]]o'p] SET AUTO_UPDATE_STATISTICS_ASYNC \
			 OFF;\nALTER DATABASE [Sh]]o'p] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;\nBEGIN TRY\nALTER DATABASE \
			 [Sh]]o'p] MODIFY NAME = [New]]];\nEND TRY\nBEGIN CATCH\nALTER DATABASE [Sh]]o'p] SET RESTRICTED_USER WITH \
			 ROLLBACK IMMEDIATE;\nALTER DATABASE [Sh]]o'p] SET AUTO_UPDATE_STATISTICS_ASYNC ON;\nUSE [master];\nSET \
			 DEADLOCK_PRIORITY NORMAL;\nTHROW;\nEND CATCH;\nDECLARE @tries int = 0;\nWHILE @tries < 40\nBEGIN TRY\nALTER \
			 DATABASE [New]]] SET RESTRICTED_USER WITH ROLLBACK IMMEDIATE;\nALTER DATABASE [New]]] SET \
			 AUTO_UPDATE_STATISTICS_ASYNC ON;\nSET @tries = 40;\nEND TRY\nBEGIN CATCH\nSET @tries += 1;\nIF @tries = \
			 40\n\tTHROW;\nWAITFOR DELAY '00:00:00.250';\nEND CATCH;\nUSE [master];\nSET DEADLOCK_PRIORITY NORMAL;\n",
			"back as it was, not opened to everyone"
		);
		let delete = DatabaseTask::Delete {
			close_connections: true,
			delete_history: true,
		};
		assert!(script(&delete, &ctx).0.ends_with(
			"THROW;\nEND CATCH;\nIF HAS_PERMS_BY_NAME(N'msdb.dbo.sp_delete_database_backuphistory', N'OBJECT', \
			 N'EXECUTE') = 1\n\tEXEC msdb.dbo.sp_delete_database_backuphistory @database_name = N'Sh]o''p';\n"
		));
		let snapshot = TaskContext { snapshot: true, ..ctx };
		assert!(
			script(&delete, &snapshot).0.starts_with("DROP DATABASE [Sh]]o'p];\n"),
			"a snapshot can't go single-user"
		);
		let azure = TaskContext {
			engine: Engine::AzureSqlDatabase,
			..ctx
		};
		assert_eq!(
			script(&delete, &azure).0,
			"DROP DATABASE [Sh]]o'p];\n",
			"alone in its batch"
		);
		assert_eq!(
			script(&DatabaseTask::ShrinkDatabase { reorganize: None }, &ctx),
			(
				"DBCC SHRINKDATABASE (N'Sh]o''p', TRUNCATEONLY);\n".to_owned(),
				Some("Sh]o'p".to_owned())
			)
		);
		assert_eq!(
			script(
				&DatabaseTask::ShrinkFile {
					file: "data2".into(),
					how: ShrinkFile::Empty
				},
				&ctx
			)
			.0,
			"DBCC SHRINKFILE (N'data2', EMPTYFILE);\n"
		);
		assert!(
			script(
				&DatabaseTask::Detach {
					close_connections: true,
					update_statistics: false
				},
				&ctx
			)
			.0
			.contains("BEGIN TRY\nEXEC master.dbo.sp_detach_db @dbname = N'Sh]o''p', @skipchecks = N'true';\n")
		);
		let attach = AttachDatabase {
			name: "Shop".into(),
			files: vec!["/d/Shop.mdf".into(), "/d/Shop_log.ldf".into()],
			rebuild_log: false,
			owner: Some("sa".into()),
		};
		assert_eq!(
			attach_database_script(&attach).expect("attach"),
			"CREATE DATABASE [Shop] ON\n( FILENAME = N'/d/Shop.mdf' ),\n( FILENAME = N'/d/Shop_log.ldf' )\nFOR \
			 ATTACH;\nIF DB_ID(N'Shop') IS NOT NULL\n\tALTER AUTHORIZATION ON DATABASE::[Shop] TO [sa];\n"
		);
	}
	#[test]
	fn change_tracking_and_query_store_script_what_changed() {
		use ssmw_domain::database::{
			CaptureMode, ChangeTracking, DatabaseOptions, DatabaseOptionsChange, QueryStoreMode, QueryStoreOptions,
			RetentionUnit,
		};
		let qs = QueryStoreOptions {
			mode: QueryStoreMode::ReadWrite,
			max_size_mb: 1000,
			flush_seconds: 900,
			interval_minutes: 60,
			stale_days: 30,
			max_plans: 200,
			capture: CaptureMode::Auto,
			size_cleanup: true,
			wait_stats: Some(true),
		};
		let before = DatabaseOptions {
			compatibility: 160,
			change_tracking: Some(ChangeTracking::default()),
			query_store: Some(QueryStoreOptions {
				mode: QueryStoreMode::Off,
				..qs
			}),
			..DatabaseOptions::default()
		};
		let mut change = DatabaseOptionsChange {
			database: "d".into(),
			before: before.clone(),
			after: before,
			close_connections: false,
		};
		change.after.change_tracking = Some(ChangeTracking {
			on: true,
			retention: 3,
			unit: RetentionUnit::Hours,
			auto_cleanup: false,
		});
		change.after.query_store = Some(qs);
		assert_eq!(
			database_options_script(&change).expect("script"),
			"SET XACT_ABORT ON;\nALTER DATABASE [d] SET CHANGE_TRACKING = ON (CHANGE_RETENTION = 3 HOURS, AUTO_CLEANUP = \
			 OFF);\nALTER DATABASE [d] SET QUERY_STORE = ON (OPERATION_MODE = READ_WRITE, DATA_FLUSH_INTERVAL_SECONDS = \
			 900, INTERVAL_LENGTH_MINUTES = 60, MAX_STORAGE_SIZE_MB = 1000, QUERY_CAPTURE_MODE = AUTO, \
			 SIZE_BASED_CLEANUP_MODE = AUTO, CLEANUP_POLICY = (STALE_QUERY_THRESHOLD_DAYS = 30), MAX_PLANS_PER_QUERY = 200, \
			 WAIT_STATS_CAPTURE_MODE = ON);\n"
		);
		change.before = change.after.clone();
		change.after.query_store = Some(QueryStoreOptions {
			max_size_mb: 2000,
			..qs
		});
		change.after.change_tracking = Some(ChangeTracking::default());
		assert_eq!(
			database_options_script(&change).expect("script"),
			"SET XACT_ABORT ON;\nALTER DATABASE [d] SET CHANGE_TRACKING = OFF;\nALTER DATABASE [d] SET QUERY_STORE = ON \
			 (MAX_STORAGE_SIZE_MB = 2000);\n"
		);
	}
	#[test]
	fn files_and_filegroups_change_in_an_order_that_works() {
		use ssmw_domain::database::{AddedFile, FileChange, FilegroupChange, FilesChange};
		let change = FilesChange {
			database: "Sh]op".into(),
			files: vec![
				FileChange {
					name: "Shop".into(),
					size_mb: Some(100),
					max_size: Some(MaxSize::Megabytes(1000)),
					growth: Some(Growth::Percent(10)),
					rename: Some("Shop_data".into()),
					..FileChange::default()
				},
				FileChange {
					name: "Archive1".into(),
					added: Some(AddedFile {
						log: false,
						filegroup: Some("Archive".into()),
						path: Some("/d/a1.ndf".into()),
					}),
					size_mb: Some(8),
					growth: Some(Growth::Megabytes(64)),
					max_size: Some(MaxSize::Unlimited),
					..FileChange::default()
				},
				FileChange {
					name: "old".into(),
					remove: true,
					..FileChange::default()
				},
			],
			filegroups: vec![
				FilegroupChange {
					name: "Archive".into(),
					add: true,
					make_default: true,
					..FilegroupChange::default()
				},
				FilegroupChange {
					name: "Gone".into(),
					remove: true,
					..FilegroupChange::default()
				},
			],
			..FilesChange::default()
		};
		assert_eq!(
			files_script(&change).expect("script"),
			"SET XACT_ABORT ON;\nALTER DATABASE [Sh]]op] ADD FILEGROUP [Archive];\nALTER DATABASE [Sh]]op] ADD FILE ( NAME \
			 = N'Archive1', FILENAME = N'/d/a1.ndf', SIZE = 8MB, MAXSIZE = UNLIMITED, FILEGROWTH = 64MB ) TO FILEGROUP \
			 [Archive];\nALTER DATABASE [Sh]]op] MODIFY FILE ( NAME = N'Shop', MAXSIZE = 1000MB );\nALTER DATABASE \
			 [Sh]]op] MODIFY FILE ( NAME = N'Shop', SIZE = 100MB );\nALTER DATABASE [Sh]]op] MODIFY FILE ( NAME = N'Shop', \
			 FILEGROWTH = 10% );\nALTER DATABASE [Sh]]op] MODIFY FILE ( NAME = N'Shop', NEWNAME = N'Shop_data' );\nALTER \
			 DATABASE [Sh]]op] MODIFY FILEGROUP [Archive] DEFAULT;\nALTER DATABASE [Sh]]op] REMOVE FILE [old];\nALTER \
			 DATABASE [Sh]]op] REMOVE FILEGROUP [Gone];\n"
		);
		assert_eq!(files_script(&FilesChange::default()).expect("nothing"), "");
		let locked = FilesChange {
			database: "d".into(),
			filegroups: vec![FilegroupChange {
				name: "Archive".into(),
				read_only: Some(true),
				..FilegroupChange::default()
			}],
			close_connections: true,
			..FilesChange::default()
		};
		assert_eq!(
			files_script(&locked).expect("script"),
			"SET XACT_ABORT ON;\nSET DEADLOCK_PRIORITY HIGH;\nUSE [d];\nALTER DATABASE [d] SET SINGLE_USER WITH ROLLBACK \
			 IMMEDIATE;\nBEGIN TRY\nALTER DATABASE [d] MODIFY FILEGROUP [Archive] READ_ONLY;\nEND TRY\nBEGIN CATCH\n\
			 ALTER DATABASE [d] SET MULTI_USER WITH ROLLBACK IMMEDIATE;\nUSE [master];\nSET DEADLOCK_PRIORITY NORMAL;\n\
			 THROW;\nEND CATCH;\nALTER DATABASE [d] SET MULTI_USER WITH ROLLBACK IMMEDIATE;\nUSE [master];\nSET \
			 DEADLOCK_PRIORITY NORMAL;\n"
		);
	}
}
