//! Script Table As CREATE / DROP from a [`TableDefinition`]: columns (types, identity, computed, defaults,
//! collation), primary key / unique / check constraints inline, then foreign keys and indexes, each as SQL Server
//! would accept them back. Only options that differ from the defaults are written.

use std::fmt::Write as _;

use ssmw_domain::metadata::{
	CheckConstraint, Durability, ForeignKey, IndexKind, RowTime, Storage, TableColumn, TableDefinition, TableIndex,
	TableType,
};
use ssmw_tsql::{QuoteError, quote_ident, quote_string};

/// Why a table can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TableScriptError {
	#[error("SSMW can't script {0} yet.")]
	Unsupported(String),
	#[error("{0} wasn't found on the table.")]
	NotFound(String),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

pub(crate) fn q(name: &str) -> Result<String, QuoteError> {
	quote_ident(name)
}

/// `[schema].[name]`.
pub(crate) fn two_part(schema: &str, name: &str) -> Result<String, QuoteError> {
	Ok(format!("{}.{}", q(schema)?, q(name)?))
}

/// The column's type as written in `CREATE TABLE`.
pub(crate) fn type_sql(c: &TableColumn) -> Result<String, QuoteError> {
	if c.user_type {
		return two_part(&c.type_schema, &c.type_name);
	}
	let len = |bytes: i16| {
		if bytes == -1 {
			"max".to_owned()
		} else {
			bytes.to_string()
		}
	};
	Ok(match c.type_name.as_str() {
		"varchar" | "char" | "varbinary" | "binary" => format!("{}({})", c.type_name, len(c.max_length)),
		"nvarchar" | "nchar" => format!(
			"{}({})",
			c.type_name,
			if c.max_length == -1 {
				"max".to_owned()
			} else {
				(c.max_length / 2).to_string()
			}
		),
		"decimal" | "numeric" => format!("{}({}, {})", c.type_name, c.precision, c.scale),
		"datetime2" | "time" | "datetimeoffset" => format!("{}({})", c.type_name, c.scale),
		"float" if c.precision != 53 => format!("float({})", c.precision),
		"timestamp" => "rowversion".to_owned(),
		"xml" => match &c.xml_schema {
			Some(x) => format!(
				"xml({} {})",
				if x.document { "DOCUMENT" } else { "CONTENT" },
				two_part(&x.schema, &x.name)?
			),
			None => "xml".to_owned(),
		},
		// Stored as 8 header bytes + 4 per float32 dimension.
		"vector" => format!("vector({})", (c.max_length - 8) / 4),
		other => other.to_owned(),
	})
}

/// A column of a table (`named`: its default is a constraint with a name) or of a table type.
pub(crate) fn column_sql(c: &TableColumn, named: bool) -> Result<String, QuoteError> {
	let mut out = q(&c.name)?;
	if let Some(expr) = &c.computed {
		let _ = write!(out, " AS {expr}");
		if c.persisted {
			out.push_str(" PERSISTED");
			if !c.nullable {
				out.push_str(" NOT NULL");
			}
		}
		return Ok(out);
	}
	let _ = write!(out, " {}", type_sql(c)?);
	if let Some(collation) = &c.collation {
		let _ = write!(out, " COLLATE {collation}");
	}
	if c.column_set {
		out.push_str(" COLUMN_SET FOR ALL_SPARSE_COLUMNS");
		return Ok(out);
	}
	if c.sparse {
		out.push_str(" SPARSE");
	}
	if let Some(mask) = &c.mask {
		let _ = write!(out, " MASKED WITH (FUNCTION = '{}')", mask.replace('\'', "''"));
	}
	if let Some(e) = &c.encryption {
		let _ = write!(
			out,
			" ENCRYPTED WITH (COLUMN_ENCRYPTION_KEY = {}, ENCRYPTION_TYPE = {}, ALGORITHM = {})",
			q(&e.key)?,
			if e.deterministic { "DETERMINISTIC" } else { "RANDOMIZED" },
			quote_string(&e.algorithm).trim_start_matches('N')
		);
	}
	if let Some(time) = c.generated {
		out.push_str(match time {
			RowTime::Start => " GENERATED ALWAYS AS ROW START",
			RowTime::End => " GENERATED ALWAYS AS ROW END",
		});
		if c.hidden {
			out.push_str(" HIDDEN");
		}
	}
	if let Some((seed, increment)) = &c.identity {
		let _ = write!(out, " IDENTITY({seed}, {increment})");
		if c.identity_not_for_replication {
			out.push_str(" NOT FOR REPLICATION");
		}
	}
	if c.rowguidcol {
		out.push_str(" ROWGUIDCOL");
	}
	out.push_str(if c.nullable { " NULL" } else { " NOT NULL" });
	if let Some((name, expr)) = &c.default {
		// Without one SQL Server makes a name up.
		if named && !name.is_empty() {
			let _ = write!(out, " CONSTRAINT {}", q(name)?);
		}
		let _ = write!(out, " DEFAULT {expr}");
	}
	Ok(out)
}

fn storage_sql(s: &Storage) -> Result<String, QuoteError> {
	Ok(match &s.partition_column {
		Some(col) => format!("{}({})", q(&s.name)?, q(col)?),
		None => q(&s.name)?,
	})
}

/// `WITH (…)` with the options that differ from the defaults (empty when none do).
fn index_options(i: &TableIndex) -> String {
	let mut o = Vec::new();
	// Columnstore indexes take none of the rowstore options (fill factor, padding, locks).
	let rowstore = matches!(i.kind, IndexKind::Clustered | IndexKind::Nonclustered);
	if !rowstore {
		if i.compression.as_deref() == Some("COLUMNSTORE_ARCHIVE") {
			o.push("DATA_COMPRESSION = COLUMNSTORE_ARCHIVE".to_owned());
		}
		if let Some(delay) = i.compression_delay {
			o.push(format!("COMPRESSION_DELAY = {delay}"));
		}
	} else if i.padded {
		o.push("PAD_INDEX = ON".to_owned());
	}
	if rowstore && i.fill_factor != 0 {
		o.push(format!("FILLFACTOR = {}", i.fill_factor));
	}
	if rowstore && i.statistics_norecompute {
		o.push("STATISTICS_NORECOMPUTE = ON".to_owned());
	}
	if rowstore && i.ignore_dup_key {
		o.push("IGNORE_DUP_KEY = ON".to_owned());
	}
	if rowstore && !i.allow_row_locks {
		o.push("ALLOW_ROW_LOCKS = OFF".to_owned());
	}
	if rowstore && !i.allow_page_locks {
		o.push("ALLOW_PAGE_LOCKS = OFF".to_owned());
	}
	if rowstore && i.optimize_for_sequential_key {
		o.push("OPTIMIZE_FOR_SEQUENTIAL_KEY = ON".to_owned());
	}
	match i.compression.as_deref() {
		Some(c @ ("ROW" | "PAGE")) if rowstore => o.push(format!("DATA_COMPRESSION = {c}")),
		_ => {}
	}
	if o.is_empty() {
		String::new()
	} else {
		format!(" WITH ({})", o.join(", "))
	}
}

fn key_list(keys: &[(String, bool)]) -> Result<String, QuoteError> {
	keys
		.iter()
		.map(|(name, desc)| Ok(format!("{} {}", q(name)?, if *desc { "DESC" } else { "ASC" })))
		.collect::<Result<Vec<_>, QuoteError>>()
		.map(|v| v.join(", "))
}

fn name_list(names: &[String]) -> Result<String, QuoteError> {
	names
		.iter()
		.map(|n| q(n))
		.collect::<Result<Vec<_>, _>>()
		.map(|v| v.join(", "))
}

/// `ON …` when it differs from the table's own storage, and somebody said where.
fn on_clause(i: &TableIndex, table: &Storage) -> Result<String, QuoteError> {
	if i.storage == *table || i.storage.name.is_empty() {
		Ok(String::new())
	} else {
		Ok(format!(" ON {}", storage_sql(&i.storage)?))
	}
}

pub(crate) fn constraint_sql(i: &TableIndex, table: &Storage) -> Result<String, QuoteError> {
	Ok(format!(
		"CONSTRAINT {} {} {} ({}){}{}",
		q(&i.name)?,
		if i.primary_key { "PRIMARY KEY" } else { "UNIQUE" },
		if i.kind == IndexKind::Clustered {
			"CLUSTERED"
		} else {
			"NONCLUSTERED"
		},
		key_list(&i.keys)?,
		index_options(i),
		on_clause(i, table)?
	))
}

pub(crate) fn index_sql(i: &TableIndex, table: &str, storage: &Storage) -> Result<Option<String>, QuoteError> {
	let name = q(&i.name)?;
	let tail = format!("{}{}", index_options(i), on_clause(i, storage)?);
	Ok(match i.kind {
		IndexKind::ClusteredColumnstore => Some(format!("CREATE CLUSTERED COLUMNSTORE INDEX {name} ON {table}{tail};")),
		IndexKind::NonclusteredColumnstore => {
			let columns: Vec<String> = i
				.keys
				.iter()
				.map(|(n, _)| n.clone())
				.chain(i.included.iter().cloned())
				.collect();
			let filter = i.filter.as_ref().map(|f| format!(" WHERE {f}")).unwrap_or_default();
			Some(format!(
				"CREATE NONCLUSTERED COLUMNSTORE INDEX {name} ON {table} ({}){filter}{tail};",
				name_list(&columns)?
			))
		}
		IndexKind::Clustered | IndexKind::Nonclustered => {
			let include = if i.included.is_empty() {
				String::new()
			} else {
				format!(" INCLUDE ({})", name_list(&i.included)?)
			};
			let filter = i.filter.as_ref().map(|f| format!(" WHERE {f}")).unwrap_or_default();
			Some(format!(
				"CREATE {}{} INDEX {name} ON {table} ({}){include}{filter}{tail};",
				if i.unique { "UNIQUE " } else { "" },
				if i.kind == IndexKind::Clustered {
					"CLUSTERED"
				} else {
					"NONCLUSTERED"
				},
				key_list(&i.keys)?
			))
		}
		// Memory-optimized tables have their indexes inside.
		IndexKind::Hash | IndexKind::Other => None,
	})
}

/// `NONCLUSTERED HASH ([a], [b]) … WITH (…)`: what follows an index's or key's name inside `CREATE TABLE` and
/// `CREATE TYPE … AS TABLE`. Table types and memory-optimized tables take few options.
fn inline_keys(i: &TableIndex) -> Result<String, QuoteError> {
	let mut out = match i.kind {
		IndexKind::ClusteredColumnstore => {
			return Ok(match i.compression_delay {
				Some(delay) => format!("CLUSTERED COLUMNSTORE WITH (COMPRESSION_DELAY = {delay})"),
				None => "CLUSTERED COLUMNSTORE".to_owned(),
			});
		}
		IndexKind::Hash => {
			let columns: Vec<String> = i.keys.iter().map(|(name, _)| name.clone()).collect();
			format!("NONCLUSTERED HASH ({})", name_list(&columns)?)
		}
		IndexKind::Clustered => format!("CLUSTERED ({})", key_list(&i.keys)?),
		_ => format!("NONCLUSTERED ({})", key_list(&i.keys)?),
	};
	if !i.included.is_empty() {
		let _ = write!(out, " INCLUDE ({})", name_list(&i.included)?);
	}
	if let Some(filter) = &i.filter {
		let _ = write!(out, " WHERE {filter}");
	}
	if let Some(buckets) = i.buckets {
		let _ = write!(out, " WITH (BUCKET_COUNT = {buckets})");
	} else if i.ignore_dup_key {
		out.push_str(" WITH (IGNORE_DUP_KEY = ON)");
	}
	Ok(out)
}

/// A key or index inside `CREATE TABLE` (`named`: keys keep their names) or `CREATE TYPE … AS TABLE`.
fn inline_index(i: &TableIndex, named: bool) -> Result<String, QuoteError> {
	let keys = inline_keys(i)?;
	let constraint = if named {
		format!("CONSTRAINT {} ", q(&i.name)?)
	} else {
		String::new()
	};
	Ok(if i.primary_key {
		format!("{constraint}PRIMARY KEY {keys}")
	} else if i.unique_constraint {
		format!("{constraint}UNIQUE {keys}")
	} else {
		format!("INDEX {} {}{keys}", q(&i.name)?, if i.unique { "UNIQUE " } else { "" })
	})
}

/// `CREATE TYPE … AS TABLE`. Its constraints have no names: SQL Server doesn't take any there.
///
/// # Errors
/// Names SQL Server can't have.
pub fn create_table_type(schema: &str, name: &str, t: &TableType) -> Result<String, QuoteError> {
	let mut lines: Vec<String> = t
		.columns
		.iter()
		.map(|c| column_sql(c, false))
		.collect::<Result<_, _>>()?;
	for i in &t.indexes {
		lines.push(inline_index(i, false)?);
	}
	lines.extend(t.checks.iter().map(|check| format!("CHECK {check}")));
	Ok(format!(
		"CREATE TYPE {} AS TABLE (\n\t{}\n){};",
		two_part(schema, name)?,
		lines.join(",\n\t"),
		if t.memory_optimized {
			" WITH (MEMORY_OPTIMIZED = ON)"
		} else {
			""
		}
	))
}

/// `WITH (…)` of `CREATE TABLE` (empty when there is nothing to say).
fn table_options(t: &TableDefinition) -> Result<String, QuoteError> {
	let mut o = Vec::new();
	if let Some(durability) = t.memory {
		o.push("MEMORY_OPTIMIZED = ON".to_owned());
		o.push(format!(
			"DURABILITY = {}",
			match durability {
				Durability::SchemaAndData => "SCHEMA_AND_DATA",
				Durability::SchemaOnly => "SCHEMA_ONLY",
			}
		));
	}
	// A heap's compression; a clustered index carries its own.
	let clustered = t
		.indexes
		.iter()
		.any(|i| matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
	if !clustered && let Some(c) = t.compression.as_deref().filter(|c| matches!(*c, "ROW" | "PAGE")) {
		o.push(format!("DATA_COMPRESSION = {c}"));
	}
	if let Some(h) = &t.history {
		let mut history = format!("HISTORY_TABLE = {}", two_part(&h.schema, &h.name)?);
		if let Some(retention) = &h.retention {
			let _ = write!(history, ", HISTORY_RETENTION_PERIOD = {retention}");
		}
		o.push(format!("SYSTEM_VERSIONING = ON ({history})"));
	}
	Ok(if o.is_empty() {
		String::new()
	} else {
		format!(" WITH ({})", o.join(", "))
	})
}

/// `ON DELETE …` / `ON UPDATE …` words for a referential action.
fn action(desc: &str) -> Option<&'static str> {
	match desc {
		"CASCADE" => Some("CASCADE"),
		"SET_NULL" => Some("SET NULL"),
		"SET_DEFAULT" => Some("SET DEFAULT"),
		_ => None,
	}
}

pub(crate) fn foreign_key_sql(fk: &ForeignKey, table: &str) -> Result<String, QuoteError> {
	let mut out = format!(
		"ALTER TABLE {table} WITH {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({})",
		if fk.not_trusted { "NOCHECK" } else { "CHECK" },
		q(&fk.name)?,
		name_list(&fk.columns)?,
		two_part(&fk.referenced_schema, &fk.referenced_table)?,
		name_list(&fk.referenced_columns)?
	);
	if let Some(a) = action(&fk.on_delete) {
		let _ = write!(out, " ON DELETE {a}");
	}
	if let Some(a) = action(&fk.on_update) {
		let _ = write!(out, " ON UPDATE {a}");
	}
	if fk.not_for_replication {
		out.push_str(" NOT FOR REPLICATION");
	}
	out.push(';');
	if fk.disabled {
		let _ = write!(out, "\nALTER TABLE {table} NOCHECK CONSTRAINT {};", q(&fk.name)?);
	}
	Ok(out)
}

/// A check constraint goes in `CREATE TABLE` unless it was added `WITH NOCHECK` (then it is added that way after).
fn check_inline(ck: &CheckConstraint) -> bool {
	!ck.not_trusted || ck.not_for_replication || ck.disabled
}

pub(crate) fn check_sql(ck: &CheckConstraint) -> Result<String, QuoteError> {
	Ok(format!(
		"CONSTRAINT {} CHECK {}{}",
		q(&ck.name)?,
		if ck.not_for_replication {
			"NOT FOR REPLICATION "
		} else {
			""
		},
		ck.definition
	))
}

/// `CREATE TABLE` and everything that belongs to it, batches separated by `GO`.
pub fn create_table(t: &TableDefinition) -> Result<String, TableScriptError> {
	if let Some(why) = &t.unsupported {
		return Err(TableScriptError::Unsupported(why.clone()));
	}
	let table = two_part(&t.schema, &t.name)?;
	let mut lines: Vec<String> = t
		.columns
		.iter()
		.map(|c| column_sql(c, true))
		.collect::<Result<_, _>>()?;
	for i in &t.indexes {
		if t.memory.is_some() {
			lines.push(inline_index(i, true)?);
		} else if i.primary_key || i.unique_constraint {
			lines.push(constraint_sql(i, &t.storage)?);
		}
	}
	let period = |side| t.columns.iter().find(|c| c.generated == Some(side)).map(|c| q(&c.name));
	if let (Some(start), Some(end)) = (period(RowTime::Start), period(RowTime::End)) {
		lines.push(format!("PERIOD FOR SYSTEM_TIME ({}, {})", start?, end?));
	}
	for ck in t.checks.iter().filter(|c| check_inline(c)) {
		lines.push(check_sql(ck)?);
	}
	let mut out = format!(
		"SET ANSI_NULLS {};\nGO\nSET QUOTED_IDENTIFIER ON;\nGO\nCREATE TABLE {table} (\n\t{}\n)",
		if t.ansi_nulls { "ON" } else { "OFF" },
		lines.join(",\n\t"),
	);
	// A memory-optimized table is in no filegroup one could name.
	if t.memory.is_none() && !t.storage.name.is_empty() {
		let _ = write!(out, " ON {}", storage_sql(&t.storage)?);
	}
	if let Some(lob) = &t.text_image_space {
		let _ = write!(out, " TEXTIMAGE_ON {}", q(lob)?);
	}
	out.push_str(&table_options(t)?);
	out.push_str(";\nGO\n");
	for ck in &t.checks {
		if !check_inline(ck) {
			let _ = writeln!(out, "ALTER TABLE {table} WITH NOCHECK ADD {};\nGO", check_sql(ck)?);
		} else if ck.disabled {
			let _ = writeln!(out, "ALTER TABLE {table} NOCHECK CONSTRAINT {};\nGO", q(&ck.name)?);
		}
	}
	// Indexes first: a foreign key may reference a unique index.
	for i in t
		.indexes
		.iter()
		.filter(|i| t.memory.is_none() && !i.primary_key && !i.unique_constraint)
	{
		match index_sql(i, &table, &t.storage)? {
			Some(sql) => {
				let _ = writeln!(out, "{sql}\nGO");
			}
			None => {
				let _ = writeln!(
					out,
					"-- Index {} (XML or spatial) isn't scripted yet.",
					ssmw_tsql::comment_text(&q(&i.name)?)
				);
			}
		}
	}
	for fk in &t.foreign_keys {
		let _ = writeln!(out, "{}\nGO", foreign_key_sql(fk, &table)?);
	}
	for i in t.indexes.iter().filter(|i| i.disabled) {
		let _ = writeln!(out, "ALTER INDEX {} ON {table} DISABLE;\nGO", q(&i.name)?);
	}
	if let Some(escalation) = &t.lock_escalation {
		let _ = writeln!(out, "ALTER TABLE {table} SET (LOCK_ESCALATION = {escalation});\nGO");
	}
	let about = crate::alter::Described::new(&t.schema, &t.name);
	let columns = t.columns.iter().map(|c| (Some(c.name.as_str()), &c.description));
	for (column, text) in [(None, &t.description)].into_iter().chain(columns) {
		if let Some(sql) = about.change(column, None, text.as_deref()) {
			let _ = writeln!(out, "{sql}\nGO");
		}
	}
	Ok(out)
}

/// Script As for one index, key or constraint of a table (SSMS: Script Index / Key / Constraint as): CREATE as
/// `CREATE INDEX` or `ALTER TABLE … ADD CONSTRAINT`, written like in [`create_table`]; DROP as `DROP INDEX` /
/// `ALTER TABLE … DROP CONSTRAINT`, `IF EXISTS`. Both: the DROP first.
///
/// # Errors
/// [`TableScriptError::NotFound`] when the table has no index or constraint `part`; also as [`create_table`].
pub fn script_part(t: &TableDefinition, part: &str, create: bool, drop: bool) -> Result<String, TableScriptError> {
	if let Some(why) = &t.unsupported {
		return Err(TableScriptError::Unsupported(why.clone()));
	}
	let table = two_part(&t.schema, &t.name)?;
	let name = q(part)?;
	let drop_constraint = format!("ALTER TABLE {table} DROP CONSTRAINT IF EXISTS {name};\nGO\n");
	let (dropped, created) = if let Some(i) = t.indexes.iter().find(|i| i.name == part && t.memory.is_some()) {
		let dropped = if i.primary_key || i.unique_constraint {
			drop_constraint
		} else {
			format!(
				"IF EXISTS (SELECT 1 FROM sys.indexes WHERE object_id = OBJECT_ID({}) AND name = {})\n\tALTER TABLE {table} \
				 DROP INDEX {name};\nGO\n",
				quote_string(&table),
				quote_string(part)
			)
		};
		(
			dropped,
			format!("ALTER TABLE {table} ADD {};\nGO\n", inline_index(i, true)?),
		)
	} else if let Some(i) = t.indexes.iter().find(|i| i.name == part) {
		let created = if i.primary_key || i.unique_constraint {
			format!("ALTER TABLE {table} ADD {};\nGO\n", constraint_sql(i, &t.storage)?)
		} else {
			let Some(sql) = index_sql(i, &table, &t.storage)? else {
				return Err(TableScriptError::Unsupported("XML and spatial indexes".into()));
			};
			format!("{sql}\nGO\n")
		};
		let disabled = if i.disabled {
			format!("ALTER INDEX {name} ON {table} DISABLE;\nGO\n")
		} else {
			String::new()
		};
		let dropped = if i.primary_key || i.unique_constraint {
			drop_constraint
		} else {
			format!("DROP INDEX IF EXISTS {name} ON {table};\nGO\n")
		};
		(dropped, created + &disabled)
	} else if let Some(fk) = t.foreign_keys.iter().find(|f| f.name == part) {
		(drop_constraint, format!("{}\nGO\n", foreign_key_sql(fk, &table)?))
	} else if let Some(ck) = t.checks.iter().find(|c| c.name == part) {
		let mut created = format!(
			"ALTER TABLE {table} WITH {} ADD {};\nGO\n",
			if ck.not_trusted { "NOCHECK" } else { "CHECK" },
			check_sql(ck)?
		);
		if ck.disabled {
			let _ = writeln!(created, "ALTER TABLE {table} NOCHECK CONSTRAINT {name};\nGO");
		}
		(drop_constraint, created)
	} else if let Some((column, expr)) = t
		.columns
		.iter()
		.find_map(|c| c.default.as_ref().filter(|(n, _)| n == part).map(|(_, e)| (&c.name, e)))
	{
		let created = format!(
			"ALTER TABLE {table} ADD CONSTRAINT {name} DEFAULT {expr} FOR {};\nGO\n",
			q(column)?
		);
		(drop_constraint, created)
	} else {
		return Err(TableScriptError::NotFound(part.to_owned()));
	};
	Ok(match (drop, create) {
		(true, true) => dropped + &created,
		(true, false) => dropped,
		_ => created,
	})
}

/// `DROP TABLE IF EXISTS` (a system-versioned table needs versioning off first, then its history table remains).
pub fn drop_table(schema: &str, name: &str, system_versioned: bool) -> Result<String, TableScriptError> {
	let table = two_part(schema, name)?;
	let off = if system_versioned {
		format!("ALTER TABLE {table} SET (SYSTEM_VERSIONING = OFF);\nGO\n")
	} else {
		String::new()
	};
	Ok(format!("{off}DROP TABLE IF EXISTS {table};\nGO\n"))
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	pub(crate) fn table(columns: Vec<TableColumn>) -> TableDefinition {
		TableDefinition {
			columns,
			..TableDefinition::new_in("dbo")
		}
	}

	pub(crate) fn column(name: &str, type_name: &str) -> TableColumn {
		TableColumn {
			name: name.into(),
			type_schema: "sys".into(),
			type_name: type_name.into(),
			user_type: false,
			max_length: 4,
			precision: 10,
			scale: 0,
			nullable: false,
			identity: None,
			computed: None,
			persisted: false,
			collation: None,
			default: None,
			rowguidcol: false,
			sparse: false,
			identity_not_for_replication: false,
			mask: None,
			generated: None,
			hidden: false,
			xml_schema: None,
			column_set: false,
			encryption: None,
			description: None,
		}
	}

	fn index(name: &str, kind: IndexKind, keys: &[&str]) -> TableIndex {
		let primary = Storage {
			name: "PRIMARY".into(),
			partition_column: None,
		};
		TableIndex {
			compression: Some("NONE".into()),
			..TableIndex::new(name, kind, keys, primary)
		}
	}

	fn sample() -> TableDefinition {
		let primary = Storage {
			name: "PRIMARY".into(),
			partition_column: None,
		};
		TableDefinition {
			schema: "sales".into(),
			name: "Or]der".into(),
			ansi_nulls: true,
			storage: primary.clone(),
			text_image_space: Some("PRIMARY".into()),
			compression: Some("NONE".into()),
			unsupported: None,
			lock_escalation: None,
			system_versioned: false,
			history: None,
			memory: None,
			columns: vec![
				TableColumn {
					identity: Some(("1".into(), "1".into())),
					..column("Id", "int")
				},
				TableColumn {
					max_length: 400,
					nullable: true,
					collation: Some("Latin1_General_100_CI_AS".into()),
					..column("Name", "nvarchar")
				},
				TableColumn {
					max_length: -1,
					nullable: true,
					..column("Notes", "varchar")
				},
				TableColumn {
					precision: 19,
					scale: 4,
					default: Some(("DF_Price".into(), "((0))".into())),
					..column("Price", "decimal")
				},
				TableColumn {
					computed: Some("([Price]*(2))".into()),
					persisted: true,
					..column("Double", "decimal")
				},
				TableColumn {
					user_type: true,
					type_schema: "dbo".into(),
					type_name: "Email".into(),
					nullable: true,
					..column("Email", "Email")
				},
				column("Ver", "timestamp"),
				TableColumn {
					scale: 3,
					..column("At", "datetime2")
				},
			],
			indexes: vec![
				TableIndex {
					primary_key: true,
					unique: true,
					..index("PK_Order", IndexKind::Clustered, &["Id"])
				},
				TableIndex {
					unique: true,
					filter: Some("([Email] IS NOT NULL)".into()),
					fill_factor: 90,
					..index("UX_Email", IndexKind::Nonclustered, &["Email"])
				},
				TableIndex {
					included: vec!["Price".into()],
					compression: Some("PAGE".into()),
					keys: vec![("At".into(), true)],
					..index("IX_At", IndexKind::Nonclustered, &[])
				},
			],
			foreign_keys: vec![ForeignKey {
				name: "FK_Self".into(),
				columns: vec!["Id".into()],
				referenced_schema: "sales".into(),
				referenced_table: "Or]der".into(),
				referenced_columns: vec!["Id".into()],
				on_delete: "NO_ACTION".into(),
				on_update: "CASCADE".into(),
				disabled: true,
				not_trusted: true,
				not_for_replication: false,
			}],
			description: None,
			checks: vec![CheckConstraint {
				name: "CK_Price".into(),
				definition: "([Price]>=(0))".into(),
				disabled: false,
				not_trusted: false,
				not_for_replication: false,
			}],
		}
	}

	#[test]
	fn one_index_key_or_constraint() {
		let t = sample();
		let part = |name: &str, create: bool, drop: bool| script_part(&t, name, create, drop).expect(name);
		assert_eq!(
			part("PK_Order", true, true),
			"ALTER TABLE [sales].[Or]]der] DROP CONSTRAINT IF EXISTS [PK_Order];\nGO\n\
			 ALTER TABLE [sales].[Or]]der] ADD CONSTRAINT [PK_Order] PRIMARY KEY CLUSTERED ([Id] ASC);\nGO\n"
		);
		assert_eq!(
			part("UX_Email", true, false),
			"CREATE UNIQUE NONCLUSTERED INDEX [UX_Email] ON [sales].[Or]]der] ([Email] ASC) WHERE ([Email] IS NOT NULL) \
			 WITH (FILLFACTOR = 90);\nGO\n"
		);
		assert_eq!(
			part("IX_At", false, true),
			"DROP INDEX IF EXISTS [IX_At] ON [sales].[Or]]der];\nGO\n"
		);
		assert_eq!(
			part("FK_Self", true, false),
			"ALTER TABLE [sales].[Or]]der] WITH NOCHECK ADD CONSTRAINT [FK_Self] FOREIGN KEY ([Id]) REFERENCES \
			 [sales].[Or]]der] ([Id]) ON UPDATE CASCADE;\nALTER TABLE [sales].[Or]]der] NOCHECK CONSTRAINT [FK_Self];\nGO\n"
		);
		assert_eq!(
			part("CK_Price", true, false),
			"ALTER TABLE [sales].[Or]]der] WITH CHECK ADD CONSTRAINT [CK_Price] CHECK ([Price]>=(0));\nGO\n"
		);
		assert_eq!(
			part("DF_Price", true, true),
			"ALTER TABLE [sales].[Or]]der] DROP CONSTRAINT IF EXISTS [DF_Price];\nGO\n\
			 ALTER TABLE [sales].[Or]]der] ADD CONSTRAINT [DF_Price] DEFAULT ((0)) FOR [Price];\nGO\n"
		);
		assert_eq!(
			script_part(&t, "nope", true, false).map_err(|e| e.to_string()),
			Err("nope wasn't found on the table.".to_owned())
		);
	}

	#[test]
	fn table_with_everything_ssms_scripts_by_default() {
		let t = sample();
		let script = create_table(&t).expect("script");
		assert_eq!(
			script,
			"SET ANSI_NULLS ON;\nGO\nSET QUOTED_IDENTIFIER ON;\nGO\nCREATE TABLE [sales].[Or]]der] (\n\
			 \t[Id] int IDENTITY(1, 1) NOT NULL,\n\
			 \t[Name] nvarchar(200) COLLATE Latin1_General_100_CI_AS NULL,\n\
			 \t[Notes] varchar(max) NULL,\n\
			 \t[Price] decimal(19, 4) NOT NULL CONSTRAINT [DF_Price] DEFAULT ((0)),\n\
			 \t[Double] AS ([Price]*(2)) PERSISTED NOT NULL,\n\
			 \t[Email] [dbo].[Email] NULL,\n\
			 \t[Ver] rowversion NOT NULL,\n\
			 \t[At] datetime2(3) NOT NULL,\n\
			 \tCONSTRAINT [PK_Order] PRIMARY KEY CLUSTERED ([Id] ASC),\n\
			 \tCONSTRAINT [CK_Price] CHECK ([Price]>=(0))\n\
			 ) ON [PRIMARY] TEXTIMAGE_ON [PRIMARY];\nGO\n\
			 CREATE UNIQUE NONCLUSTERED INDEX [UX_Email] ON [sales].[Or]]der] ([Email] ASC) WHERE ([Email] IS NOT NULL) WITH (FILLFACTOR = 90);\nGO\n\
			 CREATE NONCLUSTERED INDEX [IX_At] ON [sales].[Or]]der] ([At] DESC) INCLUDE ([Price]) WITH (DATA_COMPRESSION = PAGE);\nGO\n\
			 ALTER TABLE [sales].[Or]]der] WITH NOCHECK ADD CONSTRAINT [FK_Self] FOREIGN KEY ([Id]) REFERENCES [sales].[Or]]der] ([Id]) ON UPDATE CASCADE;\n\
			 ALTER TABLE [sales].[Or]]der] NOCHECK CONSTRAINT [FK_Self];\nGO\n"
		);
		assert_eq!(
			drop_table("sales", "Or]der", false).expect("drop"),
			"DROP TABLE IF EXISTS [sales].[Or]]der];\nGO\n"
		);
		let ledger = TableDefinition {
			unsupported: Some("ledger tables".into()),
			..t
		};
		assert_eq!(
			create_table(&ledger).map_err(|e| e.to_string()),
			Err("SSMW can't script ledger tables yet.".to_owned())
		);
	}

	#[test]
	fn temporal_tables_with_their_history() {
		let period = |name: &str, side| TableColumn {
			scale: 7,
			generated: Some(side),
			hidden: side == RowTime::Start,
			..column(name, "datetime2")
		};
		let t = TableDefinition {
			name: "Price".into(),
			text_image_space: None,
			system_versioned: true,
			compression: Some("PAGE".into()),
			history: Some(ssmw_domain::metadata::HistoryTable {
				schema: "old".into(),
				name: "Price".into(),
				retention: Some("6 MONTH".into()),
			}),
			columns: vec![
				column("Id", "int"),
				period("From", RowTime::Start),
				period("To", RowTime::End),
			],
			indexes: vec![TableIndex {
				primary_key: true,
				..index("PK_Price", IndexKind::Nonclustered, &["Id"])
			}],
			foreign_keys: Vec::new(),
			checks: Vec::new(),
			description: None,
			..sample()
		};
		assert_eq!(
			create_table(&t).expect("script"),
			"SET ANSI_NULLS ON;\nGO\nSET QUOTED_IDENTIFIER ON;\nGO\nCREATE TABLE [sales].[Price] (\n\t[Id] int NOT NULL,\n\
			 \t[From] datetime2(7) GENERATED ALWAYS AS ROW START HIDDEN NOT NULL,\n\
			 \t[To] datetime2(7) GENERATED ALWAYS AS ROW END NOT NULL,\n\
			 \tCONSTRAINT [PK_Price] PRIMARY KEY NONCLUSTERED ([Id] ASC),\n\
			 \tPERIOD FOR SYSTEM_TIME ([From], [To])\n) ON [PRIMARY] WITH (DATA_COMPRESSION = PAGE, SYSTEM_VERSIONING = ON \
			 (HISTORY_TABLE = [old].[Price], HISTORY_RETENTION_PERIOD = 6 MONTH));\nGO\n"
		);
	}

	#[test]
	fn memory_optimized_tables_and_their_indexes() {
		let hash = |name: &str, keys: &[&str], buckets| TableIndex {
			buckets: Some(buckets),
			allow_row_locks: false,
			..index(name, IndexKind::Hash, keys)
		};
		let t = TableDefinition {
			name: "Cache".into(),
			text_image_space: None,
			storage: Storage::default(),
			memory: Some(Durability::SchemaOnly),
			columns: vec![column("Id", "int"), column("Kind", "int")],
			indexes: vec![
				TableIndex {
					primary_key: true,
					unique: true,
					..hash("PK_Cache", &["Id"], 1024)
				},
				index("IX_Kind", IndexKind::Nonclustered, &["Kind"]),
				hash("IX_Both", &["Kind", "Id"], 64),
			],
			foreign_keys: Vec::new(),
			checks: Vec::new(),
			description: None,
			..sample()
		};
		assert_eq!(
			create_table(&t).expect("script"),
			"SET ANSI_NULLS ON;\nGO\nSET QUOTED_IDENTIFIER ON;\nGO\nCREATE TABLE [sales].[Cache] (\n\t[Id] int NOT NULL,\n\
			 \t[Kind] int NOT NULL,\n\
			 \tCONSTRAINT [PK_Cache] PRIMARY KEY NONCLUSTERED HASH ([Id]) WITH (BUCKET_COUNT = 1024),\n\
			 \tINDEX [IX_Kind] NONCLUSTERED ([Kind] ASC),\n\
			 \tINDEX [IX_Both] NONCLUSTERED HASH ([Kind], [Id]) WITH (BUCKET_COUNT = 64)\n\
			 ) WITH (MEMORY_OPTIMIZED = ON, DURABILITY = SCHEMA_ONLY);\nGO\n"
		);
		assert_eq!(
			script_part(&t, "IX_Kind", true, true).expect("index"),
			"IF EXISTS (SELECT 1 FROM sys.indexes WHERE object_id = OBJECT_ID(N'[sales].[Cache]') AND name = N'IX_Kind')\n\
			 \tALTER TABLE [sales].[Cache] DROP INDEX [IX_Kind];\nGO\n\
			 ALTER TABLE [sales].[Cache] ADD INDEX [IX_Kind] NONCLUSTERED ([Kind] ASC);\nGO\n"
		);
	}

	#[test]
	fn typed_xml_column_sets_and_encrypted_columns() {
		let t = TableDefinition {
			columns: vec![
				TableColumn {
					nullable: true,
					xml_schema: Some(ssmw_domain::metadata::XmlSchema {
						schema: "dbo".into(),
						name: "Orders".into(),
						document: true,
					}),
					..column("Doc", "xml")
				},
				TableColumn {
					nullable: true,
					column_set: true,
					..column("Rest", "xml")
				},
				TableColumn {
					max_length: 11,
					collation: Some("Latin1_General_BIN2".into()),
					encryption: Some(ssmw_domain::metadata::ColumnEncryption {
						key: "CEK1".into(),
						deterministic: true,
						algorithm: "AEAD_AES_256_CBC_HMAC_SHA_256".into(),
					}),
					..column("Ssn", "char")
				},
			],
			..sample()
		};
		let script = create_table(&t).expect("script");
		for part in [
			"[Doc] xml(DOCUMENT [dbo].[Orders]) NULL,",
			"[Rest] xml COLUMN_SET FOR ALL_SPARSE_COLUMNS,",
			"[Ssn] char(11) COLLATE Latin1_General_BIN2 ENCRYPTED WITH (COLUMN_ENCRYPTION_KEY = [CEK1], ENCRYPTION_TYPE = \
			 DETERMINISTIC, ALGORITHM = 'AEAD_AES_256_CBC_HMAC_SHA_256') NOT NULL,",
		] {
			assert!(script.contains(part), "{part}\n---\n{script}");
		}
	}

	#[test]
	fn table_types_without_constraint_names() {
		let t = TableType {
			memory_optimized: false,
			columns: vec![
				TableColumn {
					identity: Some(("5".into(), "2".into())),
					..column("Id", "int")
				},
				TableColumn {
					default: Some(("DF__TT_x".into(), "(newid())".into())),
					rowguidcol: true,
					..column("Row", "uniqueidentifier")
				},
			],
			indexes: vec![
				TableIndex {
					primary_key: true,
					unique: true,
					ignore_dup_key: true,
					..index("PK__TT_x", IndexKind::Clustered, &["Id"])
				},
				TableIndex {
					unique_constraint: true,
					unique: true,
					..index("UQ__TT_x", IndexKind::Nonclustered, &["Row"])
				},
				TableIndex {
					unique: true,
					included: vec!["Id".into()],
					filter: Some("([Id]>(1))".into()),
					..index("IX_Row", IndexKind::Nonclustered, &["Row"])
				},
			],
			checks: vec!["([Id]>(0))".into()],
		};
		assert_eq!(
			create_table_type("sales", "Li]st", &t).expect("script"),
			"CREATE TYPE [sales].[Li]]st] AS TABLE (\n\t[Id] int IDENTITY(5, 2) NOT NULL,\n\
			 \t[Row] uniqueidentifier ROWGUIDCOL NOT NULL DEFAULT (newid()),\n\
			 \tPRIMARY KEY CLUSTERED ([Id] ASC) WITH (IGNORE_DUP_KEY = ON),\n\
			 \tUNIQUE NONCLUSTERED ([Row] ASC),\n\
			 \tINDEX [IX_Row] UNIQUE NONCLUSTERED ([Row] ASC) INCLUDE ([Id]) WHERE ([Id]>(1)),\n\
			 \tCHECK ([Id]>(0))\n);"
		);
		let memory = TableType {
			memory_optimized: true,
			indexes: Vec::new(),
			checks: Vec::new(),
			..t
		};
		assert!(
			create_table_type("sales", "List", &memory)
				.expect("script")
				.ends_with("\n) WITH (MEMORY_OPTIMIZED = ON);")
		);
	}

	#[test]
	fn masks_replication_identity_disabled_indexes_and_escalation() {
		let mut t = sample();
		t.columns = vec![
			TableColumn {
				identity: Some(("-5".into(), "-2".into())),
				identity_not_for_replication: true,
				..column("Id", "int")
			},
			TableColumn {
				max_length: 100,
				mask: Some("partial(1, \"xx\", 0)".into()),
				..column("Card", "varchar")
			},
			TableColumn {
				max_length: 20,
				..column("Embedding", "vector")
			},
		];
		t.indexes = vec![TableIndex {
			disabled: true,
			statistics_norecompute: true,
			optimize_for_sequential_key: true,
			fill_factor: 100,
			..index("IX_Card", IndexKind::Nonclustered, &["Card"])
		}];
		t.foreign_keys.clear();
		t.checks.clear();
		t.lock_escalation = Some("AUTO".into());
		let script = create_table(&t).expect("script");
		for part in [
			"[Id] int IDENTITY(-5, -2) NOT FOR REPLICATION NOT NULL",
			"[Card] varchar(100) MASKED WITH (FUNCTION = 'partial(1, \"xx\", 0)') NOT NULL",
			"[Embedding] vector(3) NOT NULL",
			"WITH (FILLFACTOR = 100, STATISTICS_NORECOMPUTE = ON, OPTIMIZE_FOR_SEQUENTIAL_KEY = ON);",
			"ALTER INDEX [IX_Card] ON [sales].[Or]]der] DISABLE;",
			"ALTER TABLE [sales].[Or]]der] SET (LOCK_ESCALATION = AUTO);",
		] {
			assert!(script.contains(part), "{part}\n---\n{script}");
		}
		assert_eq!(
			drop_table("sales", "T", true).expect("drop"),
			"ALTER TABLE [sales].[T] SET (SYSTEM_VERSIONING = OFF);\nGO\nDROP TABLE IF EXISTS [sales].[T];\nGO\n"
		);
	}
}
