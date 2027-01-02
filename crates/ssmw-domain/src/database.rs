//! Creating databases (SSMS's New Database dialog) and a database's properties: its state, files and options, and the
//! changes the Database Properties page makes to them.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Growth {
	/// Megabytes per growth.
	Megabytes(u32),
	Percent(u32),
	/// Autogrowth off.
	None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFile {
	pub logical_name: String,
	/// Log file (else data, in PRIMARY).
	pub log: bool,
	/// The full path on the server.
	pub path: String,
	pub size_mb: u32,
	pub growth: Growth,
	/// `None`: unlimited.
	pub max_size_mb: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryModel {
	Full,
	BulkLogged,
	Simple,
}

impl RecoveryModel {
	pub const fn keyword(self) -> &'static str {
		match self {
			Self::Full => "FULL",
			Self::BulkLogged => "BULK_LOGGED",
			Self::Simple => "SIMPLE",
		}
	}

	/// From `sys.databases.recovery_model_desc`.
	pub fn from_keyword(keyword: &str) -> Option<Self> {
		match keyword {
			"FULL" => Some(Self::Full),
			"BULK_LOGGED" => Some(Self::BulkLogged),
			"SIMPLE" => Some(Self::Simple),
			_ => None,
		}
	}
}

/// A database to create; `None` / empty fields take the server's defaults (`model`'s settings, default paths).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDatabase {
	pub name: String,
	/// Login that owns it (`ALTER AUTHORIZATION`); `None`: whoever creates it.
	pub owner: Option<String>,
	/// Empty: the default files where the server puts them.
	pub files: Vec<NewFile>,
	pub collation: Option<String>,
	pub recovery: Option<RecoveryModel>,
	pub compatibility: Option<u16>,
}

impl NewDatabase {
	/// What has to be fixed before it can be scripted.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let name = self.name.trim();
		if name.is_empty() {
			out.push("Give the database a name.".to_owned());
		} else if name.chars().count() > 123 {
			out.push("The name can have at most 123 characters (SQL Server adds suffixes to file names).".to_owned());
		}
		if !self.files.is_empty() {
			if !self.files.iter().any(|f| !f.log) || !self.files.iter().any(|f| f.log) {
				out.push("A database needs at least one data file and one log file.".to_owned());
			}
			let mut names: Vec<String> = self
				.files
				.iter()
				.map(|f| f.logical_name.trim().to_lowercase())
				.collect();
			if names.iter().any(String::is_empty) {
				out.push("Every file needs a logical name.".to_owned());
			}
			names.sort();
			if names.windows(2).any(|w| w[0] == w[1]) {
				out.push("Logical file names must differ.".to_owned());
			}
			let mut paths: Vec<String> = self.files.iter().map(|f| f.path.trim().to_lowercase()).collect();
			if paths.iter().any(String::is_empty) {
				out.push("Every file needs a path.".to_owned());
			}
			paths.sort();
			if paths.windows(2).any(|w| w[0] == w[1]) {
				out.push("Two files can't share a path.".to_owned());
			}
			for f in &self.files {
				if f.size_mb == 0 {
					out.push(format!("{}: the initial size must be at least 1 MB.", f.logical_name));
				}
				if f.max_size_mb.is_some_and(|m| m < f.size_mb) {
					out.push(format!(
						"{}: the maximum size is below the initial size.",
						f.logical_name
					));
				}
				if f.growth == Growth::Megabytes(0) || f.growth == Growth::Percent(0) {
					out.push(format!("{}: growth must be more than 0 (or off).", f.logical_name));
				}
			}
		}
		if self
			.collation
			.as_deref()
			.is_some_and(|c| !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
		{
			out.push("A collation name has letters, digits and underscores only.".to_owned());
		}
		out
	}
}

/// How SQL Server checks pages for damage (`PAGE_VERIFY`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PageVerify {
	#[default]
	Checksum,
	TornPageDetection,
	None,
}

impl PageVerify {
	pub const fn keyword(self) -> &'static str {
		match self {
			Self::Checksum => "CHECKSUM",
			Self::TornPageDetection => "TORN_PAGE_DETECTION",
			Self::None => "NONE",
		}
	}

	/// From `sys.databases.page_verify_option_desc`.
	pub fn from_keyword(keyword: &str) -> Self {
		match keyword {
			"TORN_PAGE_DETECTION" => Self::TornPageDetection,
			"NONE" => Self::None,
			_ => Self::Checksum,
		}
	}
}

/// Who may connect (`MULTI_USER` / `SINGLE_USER` / `RESTRICTED_USER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UserAccess {
	#[default]
	Multi,
	Single,
	Restricted,
}

impl UserAccess {
	pub const fn keyword(self) -> &'static str {
		match self {
			Self::Multi => "MULTI_USER",
			Self::Single => "SINGLE_USER",
			Self::Restricted => "RESTRICTED_USER",
		}
	}

	/// From `sys.databases.user_access_desc`.
	pub fn from_keyword(keyword: &str) -> Self {
		match keyword {
			"SINGLE_USER" => Self::Single,
			"RESTRICTED_USER" => Self::Restricted,
			_ => Self::Multi,
		}
	}
}

/// `DELAYED_DURABILITY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DelayedDurability {
	#[default]
	Disabled,
	Allowed,
	Forced,
}

impl DelayedDurability {
	pub const fn keyword(self) -> &'static str {
		match self {
			Self::Disabled => "DISABLED",
			Self::Allowed => "ALLOWED",
			Self::Forced => "FORCED",
		}
	}

	/// From `sys.databases.delayed_durability_desc`.
	pub fn from_keyword(keyword: &str) -> Self {
		match keyword {
			"ALLOWED" => Self::Allowed,
			"FORCED" => Self::Forced,
			_ => Self::Disabled,
		}
	}
}

/// `CHANGE_RETENTION`'s unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RetentionUnit {
	Minutes,
	Hours,
	#[default]
	Days,
}

impl RetentionUnit {
	pub const fn keyword(self) -> &'static str {
		match self {
			Self::Minutes => "MINUTES",
			Self::Hours => "HOURS",
			Self::Days => "DAYS",
		}
	}

	/// From `sys.change_tracking_databases.retention_period_units_desc`.
	pub fn from_keyword(keyword: &str) -> Self {
		match keyword {
			"MINUTES" => Self::Minutes,
			"HOURS" => Self::Hours,
			_ => Self::Days,
		}
	}
}

/// A database's change tracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTracking {
	pub on: bool,
	pub retention: u32,
	pub unit: RetentionUnit,
	pub auto_cleanup: bool,
}

impl Default for ChangeTracking {
	/// SQL Server's defaults: off, 2 days, cleaned up automatically.
	fn default() -> Self {
		Self {
			on: false,
			retention: 2,
			unit: RetentionUnit::Days,
			auto_cleanup: true,
		}
	}
}

/// Query Store's `OPERATION_MODE` (`Other`: a state SSMW doesn't change, like reading captures on a secondary).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum QueryStoreMode {
	#[default]
	Off,
	ReadOnly,
	ReadWrite,
	Other,
}

impl QueryStoreMode {
	/// From `sys.database_query_store_options.desired_state_desc`.
	pub fn from_keyword(keyword: &str) -> Self {
		match keyword {
			"OFF" => Self::Off,
			"READ_ONLY" => Self::ReadOnly,
			"READ_WRITE" => Self::ReadWrite,
			_ => Self::Other,
		}
	}
}

/// Query Store's `QUERY_CAPTURE_MODE` (`Custom`, with its capture policy, is kept as it is).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CaptureMode {
	All,
	#[default]
	Auto,
	None,
	Custom,
}

impl CaptureMode {
	pub const fn keyword(self) -> &'static str {
		match self {
			Self::All => "ALL",
			Self::Auto => "AUTO",
			Self::None => "NONE",
			Self::Custom => "CUSTOM",
		}
	}

	/// From `sys.database_query_store_options.query_capture_mode_desc`.
	pub fn from_keyword(keyword: &str) -> Self {
		match keyword {
			"ALL" => Self::All,
			"NONE" => Self::None,
			"CUSTOM" => Self::Custom,
			_ => Self::Auto,
		}
	}
}

/// Query Store's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct QueryStoreOptions {
	pub mode: QueryStoreMode,
	pub max_size_mb: u32,
	pub flush_seconds: u32,
	/// One of 1, 5, 10, 15, 30, 60, 1440.
	pub interval_minutes: u32,
	pub stale_days: u32,
	pub max_plans: u32,
	pub capture: CaptureMode,
	/// `SIZE_BASED_CLEANUP_MODE = AUTO` (else `OFF`).
	pub size_cleanup: bool,
	/// `WAIT_STATS_CAPTURE_MODE` (SQL Server 2017+; `None` before).
	pub wait_stats: Option<bool>,
}

/// Query Store's statistics intervals SQL Server takes.
pub const QUERY_STORE_INTERVALS: [u32; 7] = [1, 5, 10, 15, 30, 60, 1440];

/// What the Options section edits: a database's settings as `sys.databases` has them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent database options")]
pub struct DatabaseOptions {
	/// The login that owns it (`None`: orphaned, its owner's login is gone).
	pub owner: Option<String>,
	pub recovery: Option<RecoveryModel>,
	pub compatibility: u16,
	/// `CONTAINMENT = PARTIAL`.
	pub contained: bool,
	pub auto_close: bool,
	pub auto_shrink: bool,
	pub auto_create_stats: bool,
	pub auto_create_stats_incremental: bool,
	pub auto_update_stats: bool,
	pub auto_update_stats_async: bool,
	pub page_verify: PageVerify,
	pub read_committed_snapshot: bool,
	/// `ALLOW_SNAPSHOT_ISOLATION` (on, or on its way there).
	pub snapshot_isolation: bool,
	pub ansi_null_default: bool,
	pub ansi_nulls: bool,
	pub ansi_padding: bool,
	pub ansi_warnings: bool,
	pub arithabort: bool,
	pub concat_null_yields_null: bool,
	pub numeric_roundabort: bool,
	pub quoted_identifier: bool,
	pub recursive_triggers: bool,
	pub cursor_close_on_commit: bool,
	/// `CURSOR_DEFAULT LOCAL` (else `GLOBAL`).
	pub cursor_default_local: bool,
	/// `PARAMETERIZATION FORCED` (else `SIMPLE`).
	pub parameterization_forced: bool,
	pub read_only: bool,
	pub access: UserAccess,
	pub target_recovery_seconds: i32,
	pub delayed_durability: DelayedDurability,
	/// `None`: not read (the database isn't online, or this login can't see it).
	pub change_tracking: Option<ChangeTracking>,
	/// `None`: not read.
	pub query_store: Option<QueryStoreOptions>,
}

/// One of a database's files.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DatabaseFile {
	/// 1: the primary data file.
	pub file_id: i32,
	pub name: String,
	/// `ROWS`, `LOG`, `FILESTREAM`, `FULLTEXT`.
	pub kind: String,
	pub filegroup: Option<String>,
	pub path: String,
	/// Megabytes, two decimals.
	pub size_mb: String,
	/// `None`: unlimited.
	pub max_size_mb: Option<String>,
	/// Megabytes, or percent with `growth_percent`; 0: off.
	pub growth: i64,
	pub growth_percent: bool,
	pub state: String,
}

/// What the Database Properties page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent facts SQL Server reports")]
pub struct DatabaseProperties {
	pub name: String,
	pub database_id: i32,
	/// `ONLINE`, `OFFLINE`, `RESTORING`, `RECOVERING`, `SUSPECT`, `EMERGENCY`, …
	pub state: String,
	pub collation: Option<String>,
	/// UTC.
	pub created: Option<String>,
	pub options: DatabaseOptions,
	/// In an availability group.
	pub replica: bool,
	pub mirrored: bool,
	/// Published for replication, or the distributor.
	pub published: bool,
	/// A database snapshot of this one.
	pub snapshot_of: Option<String>,
	/// Database snapshots of it exist.
	pub has_snapshots: bool,
	/// master, tempdb, model, msdb (or the distributor).
	pub system: bool,
	/// Change data capture: its Agent jobs name the database.
	pub cdc: bool,
	/// Tables with change tracking on (`None`: not read): change tracking stays on while there are.
	pub tracked_tables: Option<i32>,
	/// Query Store as it is (`actual_state_desc`), when that isn't what was asked for, e.g. `READ_ONLY` once full.
	pub query_store_actual: Option<String>,
	/// Megabytes Query Store uses now.
	pub query_store_used_mb: Option<i64>,
	pub files: Vec<DatabaseFile>,
	/// Megabytes, two decimals.
	pub size_mb: Option<String>,
	/// `None`: not read (the database isn't online, or can't be entered).
	pub used_mb: Option<String>,
	pub last_full: Option<String>,
	pub last_diff: Option<String>,
	pub last_log: Option<String>,
	/// Other sessions in it; `None`: needs `VIEW SERVER STATE`.
	pub sessions: Option<i32>,
	/// Logins that can own it.
	pub logins: Vec<String>,
	/// Its filegroups (read only while it is online).
	pub filegroups: Vec<Filegroup>,
}

impl DatabaseProperties {
	/// Online: its options can be changed (others only show).
	pub fn online(&self) -> bool {
		self.state == "ONLINE"
	}

	/// Why its recovery model, access and read-only state stay as they are (an availability group or mirroring
	/// needs it online, multi-user, read-write and in full recovery).
	pub fn pinned(&self) -> Option<&'static str> {
		if self.database_id <= 2 {
			Some("SQL Server keeps master's and tempdb's options as they are.")
		} else if self.replica {
			Some("It is in an availability group.")
		} else if self.mirrored {
			Some("It is mirrored.")
		} else {
			None
		}
	}
}

/// Changes to a database's options, from how the page loaded them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DatabaseOptionsChange {
	pub database: String,
	pub before: DatabaseOptions,
	pub after: DatabaseOptions,
	/// Roll back other sessions' work instead of failing when the change needs the database to itself.
	pub close_connections: bool,
}

impl DatabaseOptionsChange {
	/// What has to be fixed before it can be scripted.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let (b, a) = (&self.before, &self.after);
		if a.owner != b.owner && a.owner.as_deref().is_none_or(|o| o.trim().is_empty()) {
			out.push("Pick the login that owns the database.".to_owned());
		}
		if !(100..=200).contains(&a.compatibility) || a.compatibility % 10 != 0 {
			out.push("The compatibility level is a multiple of 10, like 160.".to_owned());
		}
		if a.target_recovery_seconds < 0 {
			out.push("The target recovery time can't be negative.".to_owned());
		}
		if a.recovery != b.recovery && a.recovery.is_none() {
			out.push("Pick a recovery model.".to_owned());
		}
		if let Some(ct) = a
			.change_tracking
			.filter(|c| c.on && a.change_tracking != b.change_tracking)
			&& ct.retention == 0
		{
			out.push("Change tracking keeps changes for at least 1 minute.".to_owned());
		}
		if let Some(qs) = a.query_store.filter(|_| a.query_store != b.query_store) {
			if qs.mode != QueryStoreMode::Off && b.query_store.is_some_and(|q| q.mode == QueryStoreMode::Other) {
				out.push("Query Store's current mode isn't one SSMW changes: change it in a query window.".to_owned());
			}
			if qs.max_size_mb == 0 || qs.max_plans == 0 {
				out.push("Query Store's size and plans per query are at least 1.".to_owned());
			}
			if qs.flush_seconds < 60 {
				out.push("Query Store writes to disk at most every 60 seconds.".to_owned());
			}
			if !QUERY_STORE_INTERVALS.contains(&qs.interval_minutes) {
				out.push("Query Store's interval is 1, 5, 10, 15, 30, 60 or 1440 minutes.".to_owned());
			}
		}
		out
	}
}

/// A filegroup as `sys.filegroups` has it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Filegroup {
	pub name: String,
	/// `ROWS_FILEGROUP`, `FILESTREAM_DATA_FILEGROUP`, `MEMORY_OPTIMIZED_DATA_FILEGROUP`.
	pub kind: String,
	pub default: bool,
	pub read_only: bool,
	/// Grow all its files together (SQL Server 2016+).
	pub autogrow_all: bool,
	pub files: i32,
}

/// A file to add.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AddedFile {
	pub log: bool,
	/// Data files: the filegroup (`None`: the default one).
	pub filegroup: Option<String>,
	/// The full path on the server (`None`: where the server puts it, on Managed Instance).
	pub path: Option<String>,
}

/// A file's maximum size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaxSize {
	Unlimited,
	Megabytes(u32),
}

/// One file's change on the Files section: only what is `Some` changes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FileChange {
	/// Its logical name now (a new file: the name it gets).
	pub name: String,
	/// `Some`: a file to add.
	pub added: Option<AddedFile>,
	pub rename: Option<String>,
	/// A bigger size, in MB (smaller is Shrink's job).
	pub size_mb: Option<u32>,
	pub growth: Option<Growth>,
	pub max_size: Option<MaxSize>,
	pub remove: bool,
}

/// One filegroup's change.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FilegroupChange {
	pub name: String,
	/// A filegroup to add (before its files).
	pub add: bool,
	/// Make it the default filegroup.
	pub make_default: bool,
	pub read_only: Option<bool>,
	pub autogrow_all: Option<bool>,
	/// Remove it (after its files).
	pub remove: bool,
}

/// The Files and Filegroups sections' changes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FilesChange {
	pub database: String,
	pub files: Vec<FileChange>,
	pub filegroups: Vec<FilegroupChange>,
	/// Making a filegroup read-only or read-write needs the database to itself: roll the others' work back.
	pub close_connections: bool,
	/// Who may connect now (put back after a filegroup change that took the database to itself).
	pub access: UserAccess,
}

/// A log file's largest size SQL Server takes (2 TB).
const LOG_MAX_MB: u32 = 2_097_152;

impl FilesChange {
	/// What has to be fixed before it can be scripted; `current` / `groups`: the database's files and filegroups as
	/// read.
	pub fn problems(&self, current: &[DatabaseFile], groups: &[Filegroup]) -> Vec<String> {
		let mut out = Vec::new();
		// Every name the files end with: changed ones as changed, the others as they are.
		let mut names: Vec<String> = current
			.iter()
			.filter(|c| !self.files.iter().any(|f| f.added.is_none() && f.name == c.name))
			.map(|c| c.name.to_lowercase())
			.collect();
		for f in &self.files {
			let now = current.iter().find(|c| c.name == f.name && f.added.is_none());
			let name = f.rename.as_deref().unwrap_or(&f.name).trim().to_lowercase();
			if name.is_empty() {
				out.push("Every file needs a logical name.".to_owned());
			} else if !f.remove {
				names.push(name);
			}
			if f.added.as_ref().is_some_and(|a| {
				a.path
					.as_deref()
					.is_some_and(|p| p.trim().is_empty() || p.trim().ends_with(['/', '\\']))
			}) {
				out.push(format!("{}: give the file's path.", f.name));
			}
			if f.size_mb == Some(0) {
				out.push(format!("{}: the size is at least 1 MB.", f.name));
			}
			let now_mb = now.and_then(|n| n.size_mb.parse::<f64>().ok());
			if let (Some(size), Some(n)) = (f.size_mb, now_mb)
				&& f64::from(size) <= n
			{
				out.push(format!("{}: a file only grows here; Shrink makes it smaller.", f.name));
			}
			if let Some(MaxSize::Megabytes(max)) = f.max_size {
				let size = f.size_mb.map(f64::from).or(now_mb).unwrap_or_default();
				if f64::from(max) < size {
					out.push(format!("{}: the maximum size is below the size.", f.name));
				}
				let log = f
					.added
					.as_ref()
					.map_or_else(|| now.is_some_and(|n| n.kind == "LOG"), |a| a.log);
				if log && max > LOG_MAX_MB {
					out.push(format!("{}: a log file grows to at most 2 TB (2097152 MB).", f.name));
				}
			}
			if matches!(f.growth, Some(Growth::Megabytes(0) | Growth::Percent(0))) {
				out.push(format!("{}: growth is more than 0, or off.", f.name));
			}
			if f.remove && now.is_some_and(|n| n.file_id == 1) {
				out.push("The primary data file can't be removed.".to_owned());
			}
			if f.remove && now.is_some_and(|n| n.kind == "LOG") && current.iter().filter(|c| c.kind == "LOG").count() < 2 {
				out.push("A database keeps at least one log file.".to_owned());
			}
		}
		names.sort();
		if names.windows(2).any(|w| w[0] == w[1]) {
			out.push("Logical file names must differ.".to_owned());
		}
		for g in &self.filegroups {
			if g.name.trim().is_empty() {
				out.push("A filegroup needs a name.".to_owned());
			}
			if g.name.eq_ignore_ascii_case("PRIMARY") && (g.remove || g.read_only == Some(true)) {
				out.push("PRIMARY can't be removed or made read-only.".to_owned());
			}
			// Files it keeps, and files added to it.
			let kept = current
				.iter()
				.filter(|c| c.filegroup.as_deref() == Some(g.name.as_str()))
				.filter(|c| {
					!self
						.files
						.iter()
						.any(|f| f.remove && f.added.is_none() && f.name == c.name)
				})
				.count();
			let added = self
				.files
				.iter()
				.filter(|f| {
					!f.remove
						&& f
							.added
							.as_ref()
							.is_some_and(|a| a.filegroup.as_deref() == Some(g.name.as_str()))
				})
				.count();
			let empty = groups.iter().find(|c| c.name == g.name).map_or(0, |c| c.files) == 0 && added == 0;
			if (g.make_default || g.autogrow_all.is_some() || g.read_only.is_some()) && empty {
				out.push(format!("{}: add a file to it first.", g.name.trim()));
			}
			if g.remove && !g.add && kept > 0 {
				out.push(format!("{}: remove its files first.", g.name.trim()));
			}
		}
		out
	}
}

/// How Shrink File frees space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShrinkFile {
	/// Give unused space at the end back (`TRUNCATEONLY`): no pages move.
	Release,
	/// Move pages to reach this size, in MB.
	Target(u32),
	/// Move everything to the filegroup's other files (`EMPTYFILE`), so the file can be removed.
	Empty,
}

/// A database task from Object Explorer's Tasks menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DatabaseTask {
	TakeOffline {
		close_connections: bool,
	},
	BringOnline,
	Rename {
		to: String,
		close_connections: bool,
	},
	Delete {
		close_connections: bool,
		delete_history: bool,
	},
	/// `reorganize`: move pages and leave this percent free (else only release unused space at the end).
	ShrinkDatabase {
		reorganize: Option<u8>,
	},
	ShrinkFile {
		file: String,
		how: ShrinkFile,
	},
	Detach {
		close_connections: bool,
		update_statistics: bool,
	},
}

/// Which page a task opens (the Tasks menu's entries).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskKind {
	/// Take Offline or Bring Online, whichever applies.
	OfflineOnline,
	Rename,
	Delete,
	Shrink,
	Detach,
}

impl DatabaseFile {
	/// Whether Shrink can empty it: a data file other than the primary one, with another data file in its filegroup.
	pub fn can_empty(&self, files: &[Self]) -> bool {
		self.kind == "ROWS"
			&& self.file_id != 1
			&& files
				.iter()
				.any(|f| f.kind == "ROWS" && f.name != self.name && f.filegroup == self.filegroup)
	}
}

impl DatabaseProperties {
	/// Why SQL Server (or SSMW, to keep it safe) won't do `task` on this database; `None`: it may.
	pub fn blocked(&self, task: TaskKind) -> Option<&'static str> {
		let destructive = matches!(task, TaskKind::Delete | TaskKind::Detach);
		let moves = matches!(task, TaskKind::OfflineOnline | TaskKind::Rename) || destructive;
		if self.system && moves {
			return Some("SQL Server's own databases can't be taken offline, renamed, deleted or detached.");
		}
		if self.snapshot_of.is_some() && task != TaskKind::Delete {
			return Some("A database snapshot can only be deleted.");
		}
		if (self.replica || self.mirrored) && moves {
			return Some("Remove it from its availability group or mirroring first.");
		}
		if self.published && (destructive || task == TaskKind::Rename) {
			return Some("It is published for replication: remove the publication first.");
		}
		if task == TaskKind::Rename && !self.online() {
			return Some("Bring it online before renaming it.");
		}
		if task == TaskKind::Rename && self.cdc {
			return Some("Change data capture's jobs name it: turn change data capture off before renaming it.");
		}
		if self.has_snapshots && destructive {
			return Some("Delete its database snapshots first.");
		}
		if task == TaskKind::Shrink && (!self.online() || self.options.read_only) {
			return Some("Only an online, read-write database can be shrunk.");
		}
		None
	}
}

impl DatabaseTask {
	/// What has to be fixed before it can be scripted.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		match self {
			Self::Rename { to, .. } => {
				let to = to.trim();
				if to.is_empty() {
					out.push("Give the new name.".to_owned());
				} else if to.chars().count() > 128 {
					out.push("A database name has at most 128 characters.".to_owned());
				}
			}
			Self::ShrinkDatabase { reorganize: Some(p) } if *p > 99 => {
				out.push("Leave between 0 and 99 percent free.".to_owned());
			}
			Self::ShrinkFile { file, how } => {
				if file.is_empty() {
					out.push("Pick the file to shrink.".to_owned());
				}
				if *how == ShrinkFile::Target(0) {
					out.push("Shrink to at least 1 MB.".to_owned());
				}
			}
			_ => {}
		}
		out
	}
}

/// A database to attach from its files.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AttachDatabase {
	pub name: String,
	/// Every data file (the primary first) and, unless `rebuild_log`, the log files: full paths on the server.
	pub files: Vec<String>,
	/// The log files are lost: SQL Server makes a new one (`FOR ATTACH_REBUILD_LOG`; only for a database that was
	/// shut down cleanly).
	pub rebuild_log: bool,
	pub owner: Option<String>,
}

impl AttachDatabase {
	/// What has to be fixed before it can be scripted.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let name = self.name.trim();
		if name.is_empty() {
			out.push("Give the database a name.".to_owned());
		} else if name.chars().count() > 128 {
			out.push("A database name has at most 128 characters.".to_owned());
		}
		if self.files.iter().all(|f| f.trim().is_empty()) {
			out.push("Pick the primary data file (.mdf).".to_owned());
		}
		if self.rebuild_log && self.files.iter().any(|f| f.trim().to_lowercase().ends_with(".ldf")) {
			out.push("A new log file is made: leave the old log files out.".to_owned());
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn file(name: &str, log: bool, path: &str) -> NewFile {
		NewFile {
			logical_name: name.into(),
			log,
			path: path.into(),
			size_mb: 8,
			growth: Growth::Megabytes(64),
			max_size_mb: None,
		}
	}

	#[test]
	fn problems_are_found() {
		let mut db = NewDatabase {
			name: "Shop".into(),
			..NewDatabase::default()
		};
		assert!(db.problems().is_empty(), "defaults are fine");
		db.files = vec![file("Shop", false, "/d/Shop.mdf")];
		assert_eq!(
			db.problems(),
			["A database needs at least one data file and one log file."]
		);
		db.files.push(file("shop", true, "/d/Shop.mdf"));
		assert_eq!(
			db.problems(),
			["Logical file names must differ.", "Two files can't share a path."]
		);
		db.collation = Some("Latin1; DROP".into());
		assert_eq!(db.problems().len(), 3);
	}
}
