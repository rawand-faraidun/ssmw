//! Standard report results into domain types.

use ssmw_application::ports::{Rows, Value};
use ssmw_domain::reports::{
	BufferUse, CachedQueries, CachedQuery, Dashboard, DatabaseFile, DatabaseLoad, DiskUsage, IndexReport, IndexStat,
	MemoryClerk, MemoryUse, SchemaAction, SchemaChange, SchemaChanges, TableSpace,
};

fn text(rows: &Rows, row: &[Value], name: &str) -> String {
	rows
		.column(name)
		.and_then(|i| row[i].as_str())
		.unwrap_or_default()
		.to_owned()
}

fn int(rows: &Rows, row: &[Value], name: &str) -> Option<i64> {
	match rows.column(name).map(|i| &row[i]) {
		Some(Value::Int(n)) => Some(*n),
		Some(Value::Decimal(d)) => d.split('.').next().and_then(|n| n.parse().ok()),
		_ => None,
	}
}

fn float(rows: &Rows, row: &[Value], name: &str) -> Option<f64> {
	match rows.column(name).map(|i| &row[i]) {
		Some(Value::Float(f)) => Some(*f),
		Some(Value::Decimal(d)) => d.parse().ok(),
		#[allow(clippy::cast_precision_loss, reason = "sizes")]
		Some(Value::Int(n)) => Some(*n as f64),
		_ => None,
	}
}

fn flag(rows: &Rows, row: &[Value], name: &str) -> bool {
	rows.column(name).and_then(|i| row[i].as_bool()).unwrap_or(false)
}

fn opt(rows: &Rows, row: &[Value], name: &str) -> Option<String> {
	rows.column(name).and_then(|i| row[i].as_str()).map(str::to_owned)
}

pub(super) fn cached_queries(sets: &[Rows]) -> CachedQueries {
	let visible = sets
		.first()
		.and_then(|s| s.rows.first().map(|r| flag(s, r, "visible")))
		.unwrap_or(false);
	let queries = sets.get(1).map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| CachedQuery {
				text: text(rows, r, "query_text"),
				database: opt(rows, r, "database_name"),
				object: opt(rows, r, "object_name"),
				executions: int(rows, r, "executions").unwrap_or(0),
				cpu_ms: float(rows, r, "cpu_ms").unwrap_or(0.0),
				duration_ms: float(rows, r, "duration_ms").unwrap_or(0.0),
				reads: int(rows, r, "reads").unwrap_or(0),
				writes: int(rows, r, "writes").unwrap_or(0),
				plans: int(rows, r, "plans").unwrap_or(0),
				cached_since: text(rows, r, "cached_since"),
				last_execution: text(rows, r, "last_execution"),
			})
			.collect()
	});
	CachedQueries { visible, queries }
}

/// The first row of a one-row result set.
fn first(sets: &[Rows], index: usize) -> Option<(&Rows, &[Value])> {
	sets.get(index).and_then(|s| s.rows.first().map(|r| (s, r.as_slice())))
}

fn visible(sets: &[Rows]) -> bool {
	first(sets, 0).is_some_and(|(s, r)| flag(s, r, "visible"))
}

pub(super) fn dashboard(sets: &[Rows]) -> Dashboard {
	if !visible(sets) {
		return Dashboard::default();
	}
	let mut d = first(sets, 1).map_or_else(Dashboard::default, |(s, r)| Dashboard {
		visible: false,
		started: text(s, r, "started"),
		up_minutes: int(s, r, "up_minutes").unwrap_or(0),
		cpus: int(s, r, "cpus").unwrap_or(0),
		physical_memory_kb: int(s, r, "physical_memory_kb").unwrap_or(0),
		committed_kb: int(s, r, "committed_kb").unwrap_or(0),
		target_kb: int(s, r, "target_kb").unwrap_or(0),
		sessions: int(s, r, "sessions").unwrap_or(0),
		requests: int(s, r, "requests").unwrap_or(0),
		blocked: int(s, r, "blocked").unwrap_or(0),
		databases_online: int(s, r, "databases_online").unwrap_or(0),
		databases: int(s, r, "databases").unwrap_or(0),
		by_database: Vec::new(),
	});
	d.visible = true;
	d.by_database = sets.get(2).map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| DatabaseLoad {
				database: text(rows, r, "database_name"),
				cpu_ms: float(rows, r, "cpu_ms").unwrap_or(0.0),
				logical_reads: int(rows, r, "logical_reads").unwrap_or(0),
				read_bytes: int(rows, r, "read_bytes").unwrap_or(0),
				written_bytes: int(rows, r, "written_bytes").unwrap_or(0),
				io_stall_ms: int(rows, r, "io_stall_ms").unwrap_or(0),
			})
			.collect()
	});
	d
}

pub(super) fn memory(sets: &[Rows], buffers: bool) -> MemoryUse {
	if !visible(sets) {
		return MemoryUse::default();
	}
	let mut m = first(sets, 1).map_or_else(MemoryUse::default, |(s, r)| MemoryUse {
		total_kb: int(s, r, "total_kb"),
		target_kb: int(s, r, "target_kb"),
		stolen_kb: int(s, r, "stolen_kb"),
		database_cache_kb: int(s, r, "database_cache_kb"),
		page_life_expectancy: int(s, r, "page_life_expectancy"),
		grants_pending: int(s, r, "grants_pending"),
		grants_outstanding: int(s, r, "grants_outstanding"),
		..MemoryUse::default()
	});
	m.visible = true;
	m.clerks = sets.get(2).map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| MemoryClerk {
				clerk: text(rows, r, "clerk"),
				kb: int(rows, r, "kb").unwrap_or(0),
			})
			.collect()
	});
	m.buffers = buffers.then(|| {
		sets.get(3).map_or_else(Vec::new, |rows| {
			rows
				.rows
				.iter()
				.map(|r| BufferUse {
					database: text(rows, r, "database_name"),
					pages: int(rows, r, "pages").unwrap_or(0),
					dirty_pages: int(rows, r, "dirty_pages").unwrap_or(0),
				})
				.collect()
		})
	});
	m
}

pub(super) fn schema_changes(sets: &[Rows]) -> SchemaChanges {
	let Some((s, r)) = first(sets, 0) else {
		return SchemaChanges::default();
	};
	let mut c = SchemaChanges {
		supported: flag(s, r, "supported"),
		enabled: flag(s, r, "enabled"),
		visible: flag(s, r, "visible"),
		current_only: first(sets, 2).is_some_and(|(s, r)| flag(s, r, "current_only")),
		changes: Vec::new(),
	};
	if c.supported && c.enabled && c.visible {
		c.changes = sets.get(1).map_or_else(Vec::new, |rows| {
			rows
				.rows
				.iter()
				.map(|r| SchemaChange {
					changed: text(rows, r, "changed"),
					action: match text(rows, r, "action").as_str() {
						"created" => SchemaAction::Created,
						"dropped" => SchemaAction::Dropped,
						_ => SchemaAction::Altered,
					},
					database: text(rows, r, "database_name"),
					object: opt(rows, r, "object_name"),
					kind: text(rows, r, "object_type"),
					login: text(rows, r, "login_name"),
					host: text(rows, r, "host_name"),
					application: text(rows, r, "application_name"),
				})
				.collect()
		});
	}
	c
}

pub(super) fn disk_usage(sets: &[Rows]) -> DiskUsage {
	let files = sets.first().map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| DatabaseFile {
				name: text(rows, r, "name"),
				kind: text(rows, r, "type"),
				size_mb: float(rows, r, "size_mb").unwrap_or(0.0),
				used_mb: float(rows, r, "used_mb"),
				max_size_mb: int(rows, r, "max_size_mb").filter(|m| *m >= 0),
				growth: text(rows, r, "growth"),
			})
			.collect()
	});
	let tables = sets.get(1).map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| TableSpace {
				schema: text(rows, r, "schema_name"),
				table: text(rows, r, "table_name"),
				rows: int(rows, r, "row_count").unwrap_or(0),
				reserved_kb: int(rows, r, "reserved_kb").unwrap_or(0),
				data_kb: int(rows, r, "data_kb").unwrap_or(0),
				index_kb: int(rows, r, "index_kb").unwrap_or(0),
				unused_kb: int(rows, r, "unused_kb").unwrap_or(0),
			})
			.collect()
	});
	let tables_visible = sets
		.get(2)
		.and_then(|rows| rows.rows.first().map(|r| flag(rows, r, "tables_visible")))
		.unwrap_or(false);
	DiskUsage {
		files,
		tables,
		tables_visible,
	}
}

pub(super) fn index_stats(sets: &[Rows]) -> IndexReport {
	let visible = |name: &str| {
		sets
			.get(1)
			.and_then(|rows| rows.rows.first().map(|r| flag(rows, r, name)))
			.unwrap_or(false)
	};
	IndexReport {
		indexes: indexes(sets),
		sizes_visible: visible("sizes_visible"),
		usage_visible: visible("usage_visible"),
	}
}

fn indexes(sets: &[Rows]) -> Vec<IndexStat> {
	sets.first().map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.map(|r| IndexStat {
				schema: text(rows, r, "schema_name"),
				table: text(rows, r, "table_name"),
				index: text(rows, r, "index_name"),
				kind: text(rows, r, "index_type"),
				primary_key: flag(rows, r, "is_primary_key"),
				unique: flag(rows, r, "is_unique"),
				disabled: flag(rows, r, "is_disabled"),
				page_locks: flag(rows, r, "allow_page_locks"),
				pages: int(rows, r, "page_count").unwrap_or(0),
				fragmentation: float(rows, r, "fragmentation"),
				seeks: int(rows, r, "seeks").unwrap_or(0),
				scans: int(rows, r, "scans").unwrap_or(0),
				lookups: int(rows, r, "lookups").unwrap_or(0),
				updates: int(rows, r, "updates").unwrap_or(0),
				last_used: rows.column("last_used").and_then(|i| r[i].as_str()).map(str::to_owned),
			})
			.collect()
	})
}
