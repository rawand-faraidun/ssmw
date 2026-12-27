//! Standard reports: disk usage, index usage / fragmentation, the plan cache's top queries, and the server's dashboard,
//! memory use and schema changes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatabaseFile {
	pub name: String,
	/// `ROWS`, `LOG`, `FILESTREAM`, …
	pub kind: String,
	pub size_mb: f64,
	pub used_mb: Option<f64>,
	/// `None` = unlimited.
	pub max_size_mb: Option<i64>,
	pub growth: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSpace {
	pub schema: String,
	pub table: String,
	pub rows: i64,
	pub reserved_kb: i64,
	pub data_kb: i64,
	pub index_kb: i64,
	pub unused_kb: i64,
}

/// Disk Usage (by table).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DiskUsage {
	pub files: Vec<DatabaseFile>,
	pub tables: Vec<TableSpace>,
	/// `false`: the login lacks VIEW DATABASE STATE, so `tables` is empty.
	pub tables_visible: bool,
}

/// Index usage / fragmentation of a database, and what the login could see.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexReport {
	pub indexes: Vec<IndexStat>,
	/// `false`: no VIEW DATABASE STATE — page counts are 0.
	pub sizes_visible: bool,
	/// `false`: no VIEW SERVER STATE — seeks / scans / lookups / updates are 0.
	pub usage_visible: bool,
}

/// One index's size, use and fragmentation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent sys.indexes flags")]
pub struct IndexStat {
	pub schema: String,
	pub table: String,
	pub index: String,
	/// `CLUSTERED` / `NONCLUSTERED`.
	pub kind: String,
	pub primary_key: bool,
	pub unique: bool,
	pub disabled: bool,
	/// `ALLOW_PAGE_LOCKS`: REORGANIZE needs it.
	pub page_locks: bool,
	pub pages: i64,
	/// Percent, when measured.
	pub fragmentation: Option<f64>,
	pub seeks: i64,
	pub scans: i64,
	pub lookups: i64,
	pub updates: i64,
	pub last_used: Option<String>,
}

impl IndexStat {
	/// What maintenance the usual thresholds suggest: reorganize at 5–30 % fragmentation, rebuild above, nothing for
	/// small indexes (under 1000 pages), disabled ones (a rebuild would enable them) or when not measured. Without page
	/// locks REORGANIZE fails, so nothing is suggested below 30 %.
	pub fn suggestion(&self) -> Option<IndexAction> {
		let f = self.fragmentation?;
		if self.pages < 1000 || self.disabled {
			return None;
		}
		if f > 30.0 {
			Some(IndexAction::Rebuild)
		} else if f >= 5.0 && self.page_locks {
			Some(IndexAction::Reorganize)
		} else {
			None
		}
	}

	/// Written to and never read since the last restart: a candidate for removal (not for keys).
	pub fn unused(&self) -> bool {
		!self.primary_key && !self.unique && self.seeks + self.scans + self.lookups == 0 && self.updates > 0
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexAction {
	Rebuild,
	Reorganize,
	UpdateStatistics,
}

#[cfg(test)]
mod tests {
	use super::*;

	fn stat(pages: i64, fragmentation: Option<f64>) -> IndexStat {
		IndexStat {
			schema: "dbo".into(),
			table: "T".into(),
			index: "IX".into(),
			kind: "NONCLUSTERED".into(),
			primary_key: false,
			unique: false,
			disabled: false,
			page_locks: true,
			pages,
			fragmentation,
			seeks: 0,
			scans: 0,
			lookups: 0,
			updates: 3,
			last_used: None,
		}
	}

	#[test]
	fn suggestions_follow_the_usual_thresholds() {
		assert_eq!(stat(5000, Some(40.0)).suggestion(), Some(IndexAction::Rebuild));
		assert_eq!(stat(5000, Some(10.0)).suggestion(), Some(IndexAction::Reorganize));
		assert_eq!(stat(5000, Some(2.0)).suggestion(), None);
		assert_eq!(stat(100, Some(90.0)).suggestion(), None, "small");
		assert_eq!(stat(5000, None).suggestion(), None, "not measured");
		let disabled = IndexStat {
			disabled: true,
			..stat(5000, Some(40.0))
		};
		assert_eq!(disabled.suggestion(), None, "a rebuild would enable it");
		let no_page_locks = IndexStat {
			page_locks: false,
			..stat(5000, Some(10.0))
		};
		assert_eq!(no_page_locks.suggestion(), None, "REORGANIZE needs page locks");
		assert!(stat(5000, None).unused());
	}
}

/// What the plan cache's top queries are ranked by (SSMS's Performance - Top Queries by Average / Total CPU Time and
/// IO, and by duration).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CacheRank {
	#[default]
	AverageCpu,
	TotalCpu,
	/// Logical reads + writes per execution.
	AverageIo,
	TotalIo,
	AverageDuration,
	TotalDuration,
}

impl CacheRank {
	pub const ALL: [Self; 6] = [
		Self::AverageCpu,
		Self::TotalCpu,
		Self::AverageIo,
		Self::TotalIo,
		Self::AverageDuration,
		Self::TotalDuration,
	];

	pub const fn code(self) -> &'static str {
		match self {
			Self::AverageCpu => "avg_cpu",
			Self::TotalCpu => "total_cpu",
			Self::AverageIo => "avg_io",
			Self::TotalIo => "total_io",
			Self::AverageDuration => "avg_duration",
			Self::TotalDuration => "total_duration",
		}
	}
}

/// A statement in the plan cache, with what it cost since it was cached (all its plans together).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedQuery {
	pub text: String,
	pub database: Option<String>,
	/// `schema.module` for statements in procedures, functions and triggers.
	pub object: Option<String>,
	pub executions: i64,
	pub cpu_ms: f64,
	pub duration_ms: f64,
	/// Logical reads (pages).
	pub reads: i64,
	/// Logical writes (pages).
	pub writes: i64,
	pub plans: i64,
	/// Server time, `yyyy-mm-dd hh:mm:ss`.
	pub cached_since: String,
	pub last_execution: String,
}

impl CachedQuery {
	#[allow(clippy::cast_precision_loss, reason = "statistics")]
	fn per_run(&self, total: f64) -> f64 {
		if self.executions > 0 {
			total / self.executions as f64
		} else {
			0.0
		}
	}

	pub fn avg_cpu_ms(&self) -> f64 {
		self.per_run(self.cpu_ms)
	}

	pub fn avg_duration_ms(&self) -> f64 {
		self.per_run(self.duration_ms)
	}

	/// Logical reads + writes.
	pub const fn io(&self) -> i64 {
		self.reads.saturating_add(self.writes)
	}

	/// Logical reads + writes per execution.
	#[allow(clippy::cast_precision_loss, reason = "statistics")]
	pub fn avg_io(&self) -> f64 {
		self.per_run(self.io() as f64)
	}
}

/// The plan cache's top queries, and whether the login could see them (VIEW SERVER STATE).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CachedQueries {
	pub visible: bool,
	pub queries: Vec<CachedQuery>,
}

/// A server-wide report of the Server reports page (one call, the report chosen by this).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerReport {
	Dashboard,
	/// `buffers`: also count the buffer pool's pages per database (reads one row per page in memory).
	Memory {
		buffers: bool,
	},
	SchemaChanges,
}

/// What a [`ServerReport`] found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerReportData {
	Dashboard(Dashboard),
	Memory(MemoryUse),
	SchemaChanges(SchemaChanges),
}

/// The server at a glance (SSMS's Server Dashboard), and whether the login could see it (VIEW SERVER STATE).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Dashboard {
	pub visible: bool,
	/// Server time, `yyyy-mm-dd hh:mm:ss`.
	pub started: String,
	pub up_minutes: i64,
	pub cpus: i64,
	pub physical_memory_kb: i64,
	/// Memory the server holds now, and what it aims for.
	pub committed_kb: i64,
	pub target_kb: i64,
	pub sessions: i64,
	/// User requests running now, and how many of them wait on another session.
	pub requests: i64,
	pub blocked: i64,
	pub databases_online: i64,
	pub databases: i64,
	pub by_database: Vec<DatabaseLoad>,
}

/// One database's share of the work: CPU and logical reads of its cached statements, I/O on its files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatabaseLoad {
	pub database: String,
	pub cpu_ms: f64,
	pub logical_reads: i64,
	pub read_bytes: i64,
	pub written_bytes: i64,
	pub io_stall_ms: i64,
}

/// Uptime as days, hours and minutes.
pub const fn uptime(minutes: i64) -> (i64, i64, i64) {
	let m = if minutes < 0 { 0 } else { minutes };
	(m / 1440, m % 1440 / 60, m % 60)
}

/// Where the server's memory is (SSMS's Memory Consumption), and whether the login could see it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryUse {
	pub visible: bool,
	/// Memory Manager counters (KB); `None` where the server has no such counter.
	pub total_kb: Option<i64>,
	pub target_kb: Option<i64>,
	pub stolen_kb: Option<i64>,
	pub database_cache_kb: Option<i64>,
	/// Seconds a page stays in the buffer pool.
	pub page_life_expectancy: Option<i64>,
	pub grants_pending: Option<i64>,
	pub grants_outstanding: Option<i64>,
	/// The memory clerk types holding most memory, most first.
	pub clerks: Vec<MemoryClerk>,
	/// Buffer pool pages per database, when asked for.
	pub buffers: Option<Vec<BufferUse>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryClerk {
	/// `MEMORYCLERK_SQLBUFFERPOOL`, `CACHESTORE_SQLCP`, …
	pub clerk: String,
	pub kb: i64,
}

/// A database's 8 KB pages in the buffer pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferUse {
	pub database: String,
	pub pages: i64,
	/// Changed in memory, not yet written.
	pub dirty_pages: i64,
}

/// What the default trace kept of created, dropped and altered objects (SSMS's Schema Changes History).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "four answers of the server, each on its own"
)]
pub struct SchemaChanges {
	/// False on Azure SQL Database (it has no default trace).
	pub supported: bool,
	/// The default trace is on.
	pub enabled: bool,
	/// The login may read it (ALTER TRACE).
	pub visible: bool,
	/// The trace's older files couldn't be read (one was cut short by a crash): only the current one, which starts when
	/// SQL Server starts.
	pub current_only: bool,
	/// Newest first.
	pub changes: Vec<SchemaChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchemaAction {
	Created,
	Dropped,
	Altered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaChange {
	/// Server time, `yyyy-mm-dd hh:mm:ss.mmm`.
	pub changed: String,
	pub action: SchemaAction,
	pub database: String,
	/// `None` when the database itself changed.
	pub object: Option<String>,
	/// `sys.objects`-style type code (`U`, `P`, `IX`, `DB`, …); empty when the trace has none.
	pub kind: String,
	pub login: String,
	pub host: String,
	pub application: String,
}

#[cfg(test)]
mod cache_tests {
	use super::*;

	#[test]
	fn averages_per_execution() {
		let q = CachedQuery {
			text: String::new(),
			database: None,
			object: None,
			executions: 4,
			cpu_ms: 10.0,
			duration_ms: 20.0,
			reads: 6,
			writes: 2,
			plans: 1,
			cached_since: String::new(),
			last_execution: String::new(),
		};
		assert!((q.avg_cpu_ms() - 2.5).abs() < f64::EPSILON);
		assert!((q.avg_duration_ms() - 5.0).abs() < f64::EPSILON);
		assert!((q.avg_io() - 2.0).abs() < f64::EPSILON);
		assert!(CachedQuery { executions: 0, ..q }.avg_cpu_ms().abs() < f64::EPSILON);
		assert_eq!(CacheRank::ALL.map(CacheRank::code).len(), 6);
	}

	#[test]
	fn uptime_in_days_hours_minutes() {
		assert_eq!(uptime(0), (0, 0, 0));
		assert_eq!(uptime(61), (0, 1, 1));
		assert_eq!(uptime(3 * 1440 + 125), (3, 2, 5));
		assert_eq!(uptime(-5), (0, 0, 0));
	}
}
