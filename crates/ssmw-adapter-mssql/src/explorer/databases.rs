//! A database's properties for the Database Properties page: its state, options, files, size and last backups, read
//! from master (so a database that isn't online still shows).

use ssmw_application::ports::{Rows, SqlParam, SqlSession};
use ssmw_application::{Error, Result};
use ssmw_domain::database::{
	CaptureMode, ChangeTracking, DatabaseFile, DatabaseOptions, DatabaseProperties, DelayedDurability, Filegroup,
	PageVerify, QueryStoreMode, QueryStoreOptions, RecoveryModel, RetentionUnit, UserAccess,
};

use super::{Row, int_of, int32};

/// Logins listed as possible owners.
const MAX_LOGINS: usize = 5_000;

pub(super) async fn database_properties(session: &mut dyn SqlSession, database: &str) -> Result<DatabaseProperties> {
	let sets = session
		.query(
			include_str!("../../sql/server/database_properties.sql"),
			&[("name", SqlParam::Text(database.to_owned()))],
			MAX_LOGINS,
		)
		.await?;
	from_sets(&sets).ok_or(Error::NotFound)
}

fn rows(sets: &[Rows], i: usize) -> impl Iterator<Item = Row<'_>> {
	sets
		.get(i)
		.into_iter()
		.flat_map(|rows| rows.rows.iter().map(move |r| Row(rows, r)))
}

fn from_sets(sets: &[Rows]) -> Option<DatabaseProperties> {
	let d = rows(sets, 0).next()?;
	let head = rows(sets, 2).next();
	let (change_tracking, query_store) = per_database(head);
	let options = DatabaseOptions {
		owner: d.text("owner"),
		recovery: d.text("recovery").and_then(|r| RecoveryModel::from_keyword(&r)),
		compatibility: int32(d, "compatibility")
			.and_then(|n| u16::try_from(n).ok())
			.unwrap_or_default(),
		contained: d.text("containment").is_some_and(|c| c == "PARTIAL"),
		auto_close: d.flag("auto_close"),
		auto_shrink: d.flag("auto_shrink"),
		auto_create_stats: d.flag("auto_create_stats"),
		auto_create_stats_incremental: d.flag("auto_create_stats_incremental"),
		auto_update_stats: d.flag("auto_update_stats"),
		auto_update_stats_async: d.flag("auto_update_stats_async"),
		page_verify: PageVerify::from_keyword(&d.text("page_verify").unwrap_or_default()),
		read_committed_snapshot: d.flag("read_committed_snapshot"),
		snapshot_isolation: d
			.text("snapshot_isolation")
			.is_some_and(|s| s == "ON" || s == "IN_TRANSITION_TO_ON"),
		ansi_null_default: d.flag("ansi_null_default"),
		ansi_nulls: d.flag("ansi_nulls"),
		ansi_padding: d.flag("ansi_padding"),
		ansi_warnings: d.flag("ansi_warnings"),
		arithabort: d.flag("arithabort"),
		concat_null_yields_null: d.flag("concat_null_yields_null"),
		numeric_roundabort: d.flag("numeric_roundabort"),
		quoted_identifier: d.flag("quoted_identifier"),
		recursive_triggers: d.flag("recursive_triggers"),
		cursor_close_on_commit: d.flag("cursor_close_on_commit"),
		cursor_default_local: d.flag("cursor_default_local"),
		parameterization_forced: d.flag("parameterization_forced"),
		read_only: d.flag("read_only"),
		access: UserAccess::from_keyword(&d.text("user_access").unwrap_or_default()),
		target_recovery_seconds: int32(d, "target_recovery_seconds").unwrap_or_default(),
		delayed_durability: DelayedDurability::from_keyword(&d.text("delayed_durability").unwrap_or_default()),
		change_tracking,
		query_store,
	};
	let files = rows(sets, 1)
		.filter_map(|f| {
			Some(DatabaseFile {
				file_id: int32(f, "file_id").unwrap_or_default(),
				name: f.text("name")?,
				kind: f.text("type").unwrap_or_default(),
				filegroup: f.text("filegroup"),
				path: f.text("path").unwrap_or_default(),
				size_mb: f.text("size_mb").unwrap_or_default(),
				max_size_mb: f.text("max_size_mb"),
				growth: int_of(f, "growth").unwrap_or_default(),
				growth_percent: f.flag("growth_percent"),
				state: f.text("state").unwrap_or_default(),
			})
		})
		.collect();
	let text = |name: &str| head.and_then(|h| h.text(name));
	Some(DatabaseProperties {
		name: d.text("name")?,
		database_id: int32(d, "database_id").unwrap_or_default(),
		state: d.text("state").unwrap_or_default(),
		collation: d.text("collation"),
		created: d.text("created"),
		options,
		replica: d.flag("replica"),
		mirrored: d.flag("mirrored"),
		published: d.flag("published"),
		snapshot_of: d.text("snapshot_of"),
		has_snapshots: d.flag("has_snapshots"),
		system: d.flag("system"),
		cdc: d.flag("cdc"),
		tracked_tables: head.and_then(|h| int32(h, "tracked_tables")),
		query_store_actual: text("qs_actual"),
		query_store_used_mb: head.and_then(|h| int_of(h, "qs_used_mb")),
		files,
		size_mb: text("size_mb"),
		used_mb: text("used_mb"),
		last_full: text("last_full"),
		last_diff: text("last_diff"),
		last_log: text("last_log"),
		sessions: head.and_then(|h| int32(h, "sessions")),
		logins: rows(sets, 3).filter_map(|r| r.text("name")).collect(),
		filegroups: rows(sets, 4)
			.filter_map(|g| {
				Some(Filegroup {
					name: g.text("name")?,
					kind: g.text("type").unwrap_or_default(),
					default: g.flag("is_default"),
					read_only: g.flag("is_read_only"),
					autogrow_all: g.flag("autogrow_all"),
					files: int32(g, "files").unwrap_or_default(),
				})
			})
			.collect(),
	})
}

/// Change tracking and Query Store, from the head row (`None` each: the database couldn't be entered).
fn per_database(head: Option<Row<'_>>) -> (Option<ChangeTracking>, Option<QueryStoreOptions>) {
	let number = |name: &str| head.and_then(|h| int_of(h, name)).and_then(|n| u32::try_from(n).ok());
	let change_tracking = head.and_then(|h| h.maybe("ct_on")).map(|on| ChangeTracking {
		on,
		retention: number("ct_retention").unwrap_or(2),
		unit: RetentionUnit::from_keyword(&head.and_then(|h| h.text("ct_units")).unwrap_or_default()),
		auto_cleanup: head.and_then(|h| h.maybe("ct_cleanup")).unwrap_or(true),
	});
	let query_store = head
		.and_then(|h| h.text("qs_desired"))
		.map(|desired| QueryStoreOptions {
			mode: QueryStoreMode::from_keyword(&desired),
			max_size_mb: number("qs_max_mb").unwrap_or_default(),
			flush_seconds: number("qs_flush_seconds").unwrap_or_default(),
			interval_minutes: number("qs_interval_minutes").unwrap_or_default(),
			stale_days: number("qs_stale_days").unwrap_or_default(),
			max_plans: number("qs_max_plans").unwrap_or_default(),
			capture: CaptureMode::from_keyword(&head.and_then(|h| h.text("qs_capture")).unwrap_or_default()),
			size_cleanup: head
				.and_then(|h| h.text("qs_size_cleanup"))
				.is_some_and(|c| c == "AUTO"),
			wait_stats: head.and_then(|h| h.text("qs_wait_stats")).map(|w| w == "ON"),
		});
	(change_tracking, query_store)
}

/// The Server Properties page's facts and registry settings.
pub(super) async fn server_properties(session: &mut dyn SqlSession) -> Result<ssmw_domain::server::ServerProperties> {
	let sets = session
		.query(include_str!("../../sql/server/server_properties.sql"), &[], 1)
		.await?;
	let r = rows(&sets, 0).next().ok_or(Error::NotFound)?;
	let small = |name: &str| int_of(r, name).and_then(|n| u8::try_from(n).ok());
	Ok(ssmw_domain::server::ServerProperties {
		name: r.text("name").unwrap_or_default(),
		edition: r.text("edition").unwrap_or_default(),
		version: r.text("version").unwrap_or_default(),
		level: r.text("level"),
		update_level: r.text("update_level"),
		collation: r.text("collation"),
		clustered: r.flag("clustered"),
		hadr: r.flag("hadr"),
		full_text: r.flag("full_text"),
		windows_only: r.flag("windows_only"),
		// 0 is the legacy value for mixed mode, still on some upgraded instances.
		login_mode: small("login_mode").map(|m| if m == 0 { 2 } else { m }),
		audit_level: small("audit_level"),
		linux: r.flag("linux"),
		host: r.text("host"),
		cpus: int32(r, "cpus"),
		memory_mb: int_of(r, "memory_mb"),
		started: r.text("started"),
		data_path: r.text("data_path"),
		log_path: r.text("log_path"),
		backup_path: r.text("backup_path"),
		sysadmin: r.flag("sysadmin"),
		managed_instance: r.flag("managed_instance"),
	})
}
