//! A [`TableDefinition`] from the seven result sets of `sql/script/table_definition.sql`.

use ssmw_application::ports::{Rows, Value};
use ssmw_domain::design::{AliasType, Reference, TableForm, TableTrigger};
use ssmw_domain::metadata::{
	CheckConstraint, ColumnEncryption, Durability, ForeignKey, HistoryTable, IndexKind, RowTime, Storage, TableColumn,
	TableDefinition, TableIndex, TableType, XmlSchema,
};

pub(super) fn text(rows: &Rows, row: &[Value], name: &str) -> String {
	rows
		.column(name)
		.and_then(|i| row[i].as_str())
		.unwrap_or_default()
		.to_owned()
}

pub(super) fn opt(rows: &Rows, row: &[Value], name: &str) -> Option<String> {
	rows.column(name).and_then(|i| row[i].as_str()).map(str::to_owned)
}

pub(super) fn int(rows: &Rows, row: &[Value], name: &str) -> i64 {
	rows.column(name).and_then(|i| row[i].as_i64()).unwrap_or_default()
}

pub(super) fn flag(rows: &Rows, row: &[Value], name: &str) -> bool {
	rows.column(name).and_then(|i| row[i].as_bool()).unwrap_or_default()
}

fn rows_u32(rows: &Rows, row: &[Value], name: &str) -> Option<u32> {
	rows
		.column(name)
		.and_then(|i| row[i].as_i64())
		.and_then(|n| u32::try_from(n).ok())
}

fn storage(rows: &Rows, row: &[Value], name: &str, partition: &str) -> Storage {
	Storage {
		name: text(rows, row, name),
		partition_column: opt(rows, row, partition),
	}
}

fn column(rows: &Rows, row: &[Value]) -> TableColumn {
	let seed = opt(rows, row, "identity_seed");
	let increment = opt(rows, row, "identity_increment");
	TableColumn {
		name: text(rows, row, "name"),
		type_schema: text(rows, row, "type_schema"),
		type_name: text(rows, row, "type_name"),
		user_type: flag(rows, row, "user_type"),
		max_length: i16::try_from(int(rows, row, "max_length")).unwrap_or(-1),
		precision: u8::try_from(int(rows, row, "precision")).unwrap_or(0),
		scale: u8::try_from(int(rows, row, "scale")).unwrap_or(0),
		nullable: flag(rows, row, "is_nullable"),
		identity: seed.zip(increment),
		identity_not_for_replication: flag(rows, row, "identity_not_for_replication"),
		computed: opt(rows, row, "computed"),
		persisted: flag(rows, row, "is_persisted"),
		collation: opt(rows, row, "collation"),
		default: opt(rows, row, "default_name").zip(opt(rows, row, "default_definition")),
		rowguidcol: flag(rows, row, "is_rowguidcol"),
		sparse: flag(rows, row, "is_sparse"),
		mask: opt(rows, row, "mask"),
		generated: match int(rows, row, "generated") {
			1 => Some(RowTime::Start),
			2 => Some(RowTime::End),
			_ => None,
		},
		hidden: flag(rows, row, "is_hidden"),
		xml_schema: opt(rows, row, "xml_schema").map(|schema| XmlSchema {
			schema,
			name: text(rows, row, "xml_collection"),
			document: flag(rows, row, "is_xml_document"),
		}),
		column_set: flag(rows, row, "is_column_set"),
		encryption: opt(rows, row, "encryption_key").map(|key| ColumnEncryption {
			key,
			deterministic: flag(rows, row, "encryption_deterministic"),
			algorithm: text(rows, row, "encryption_algorithm"),
		}),
		description: opt(rows, row, "description"),
	}
}

/// The columns, in order.
fn columns(rows: Option<&Rows>) -> Vec<TableColumn> {
	rows.map_or_else(Vec::new, |c| c.rows.iter().map(|r| column(c, r)).collect())
}

fn indexes(list: Option<&Rows>, cols: Option<&Rows>) -> Vec<TableIndex> {
	let (Some(list), Some(cols)) = (list, cols) else {
		return Vec::new();
	};
	list
		.rows
		.iter()
		.map(|row| {
			let id = int(list, row, "index_id");
			let mine = cols.rows.iter().filter(|c| int(cols, c, "index_id") == id);
			let (mut keys, mut included) = (Vec::new(), Vec::new());
			for c in mine {
				let name = text(cols, c, "name");
				if int(cols, c, "key_ordinal") > 0 {
					keys.push((name, flag(cols, c, "is_descending_key")));
				} else {
					included.push(name);
				}
			}
			TableIndex {
				name: text(list, row, "name"),
				kind: match int(list, row, "type") {
					1 => IndexKind::Clustered,
					2 => IndexKind::Nonclustered,
					5 => IndexKind::ClusteredColumnstore,
					6 => IndexKind::NonclusteredColumnstore,
					7 => IndexKind::Hash,
					_ => IndexKind::Other,
				},
				unique: flag(list, row, "is_unique"),
				primary_key: flag(list, row, "is_primary_key"),
				unique_constraint: flag(list, row, "is_unique_constraint"),
				fill_factor: u8::try_from(int(list, row, "fill_factor")).unwrap_or(0),
				padded: flag(list, row, "is_padded"),
				ignore_dup_key: flag(list, row, "ignore_dup_key"),
				allow_row_locks: flag(list, row, "allow_row_locks"),
				allow_page_locks: flag(list, row, "allow_page_locks"),
				filter: opt(list, row, "filter"),
				storage: storage(list, row, "data_space", "partition_column"),
				compression: opt(list, row, "compression"),
				keys,
				included,
				disabled: flag(list, row, "is_disabled"),
				statistics_norecompute: flag(list, row, "no_recompute"),
				compression_delay: rows_u32(list, row, "compression_delay").filter(|d| *d > 0),
				optimize_for_sequential_key: flag(list, row, "sequential_key"),
				buckets: Some(int(list, row, "bucket_count")).filter(|n| *n > 0),
			}
		})
		.collect()
}

/// Foreign keys and their columns. `whole`: the row of each key as it is in the first of the two.
fn foreign_keys<T>(
	list: Option<&Rows>,
	cols: Option<&Rows>,
	whole: impl Fn(&Rows, &[Value], ForeignKey) -> T,
) -> Vec<T> {
	let (Some(list), Some(cols)) = (list, cols) else {
		return Vec::new();
	};
	list
		.rows
		.iter()
		.map(|row| {
			let id = int(list, row, "object_id");
			let (columns, referenced_columns) = cols
				.rows
				.iter()
				.filter(|c| int(cols, c, "object_id") == id)
				.map(|c| (text(cols, c, "column_name"), text(cols, c, "referenced_column")))
				.unzip();
			let key = ForeignKey {
				name: text(list, row, "name"),
				columns,
				referenced_schema: text(list, row, "referenced_schema"),
				referenced_table: text(list, row, "referenced_table"),
				referenced_columns,
				on_delete: text(list, row, "on_delete"),
				on_update: text(list, row, "on_update"),
				disabled: flag(list, row, "is_disabled"),
				not_trusted: flag(list, row, "is_not_trusted"),
				not_for_replication: flag(list, row, "is_not_for_replication"),
			};
			whole(list, row, key)
		})
		.collect()
}

/// The table designer's data, from the result sets of `sql/script/table_design.sql`.
pub(super) fn form(table: Option<TableDefinition>, sets: &[Rows]) -> TableForm {
	fn each<T>(rows: Option<&Rows>, make: impl Fn(&Rows, &[Value]) -> T) -> Vec<T> {
		rows.map_or_else(Vec::new, |rows| rows.rows.iter().map(|row| make(rows, row)).collect())
	}
	let head = sets.first().and_then(|rows| Some((rows, rows.rows.first()?)));
	let mut references = foreign_keys(sets.get(4), sets.get(5), |rows, row, key| Reference {
		schema: text(rows, row, "schema"),
		table: text(rows, row, "table"),
		key,
	});
	// They point at this table.
	for r in &mut references {
		if let Some(t) = &table {
			r.key.referenced_schema.clone_from(&t.schema);
			r.key.referenced_table.clone_from(&t.name);
		}
	}
	TableForm {
		references,
		collation: head.map(|(rows, row)| text(rows, row, "collation")).unwrap_or_default(),
		can_change: head.is_some_and(|(rows, row)| flag(rows, row, "can_change")),
		schemas: each(sets.get(1), |rows, row| text(rows, row, "name")),
		types: each(sets.get(2), |rows, row| AliasType {
			schema: text(rows, row, "schema"),
			name: text(rows, row, "name"),
			max_length: i16::try_from(int(rows, row, "max_length")).unwrap_or(-1),
			precision: u8::try_from(int(rows, row, "precision")).unwrap_or(0),
			scale: u8::try_from(int(rows, row, "scale")).unwrap_or(0),
			nullable: flag(rows, row, "is_nullable"),
		}),
		triggers: each(sets.get(3), |rows, row| TableTrigger {
			name: text(rows, row, "name"),
			events: text(rows, row, "events"),
			instead_of: flag(rows, row, "instead_of"),
			disabled: flag(rows, row, "is_disabled"),
		}),
		tables: each(sets.get(6), |rows, row| {
			(text(rows, row, "schema"), text(rows, row, "name"))
		}),
		table,
	}
}

/// `None` when the table doesn't exist (or isn't visible).
pub(super) fn assemble(schema: String, name: String, sets: &[Rows]) -> Option<TableDefinition> {
	let table = sets.first()?;
	let row = table.rows.first()?;
	let checks = sets.get(6).map_or_else(Vec::new, |c| {
		c.rows
			.iter()
			.map(|r| CheckConstraint {
				name: text(c, r, "name"),
				definition: text(c, r, "definition"),
				disabled: flag(c, r, "is_disabled"),
				not_trusted: flag(c, r, "is_not_trusted"),
				not_for_replication: flag(c, r, "is_not_for_replication"),
			})
			.collect()
	});
	Some(TableDefinition {
		schema,
		name,
		ansi_nulls: flag(table, row, "uses_ansi_nulls"),
		storage: storage(table, row, "data_space", "partition_column"),
		text_image_space: opt(table, row, "text_image_space"),
		compression: opt(table, row, "compression"),
		// A result set at the row cap may be cut: refuse rather than script part of the table.
		unsupported: opt(table, row, "unsupported").or_else(|| {
			sets
				.iter()
				.any(|s| s.rows.len() >= super::TABLE_ROW_CAP)
				.then(|| "tables this large".to_owned())
		}),
		lock_escalation: opt(table, row, "lock_escalation"),
		system_versioned: flag(table, row, "system_versioned"),
		history: opt(table, row, "history_schema").map(|schema| HistoryTable {
			schema,
			name: text(table, row, "history_table"),
			retention: opt(table, row, "history_retention"),
		}),
		memory: flag(table, row, "is_memory_optimized").then(|| {
			if text(table, row, "durability") == "SCHEMA_ONLY" {
				Durability::SchemaOnly
			} else {
				Durability::SchemaAndData
			}
		}),
		columns: columns(sets.get(1)),
		indexes: indexes(sets.get(2), sets.get(3)),
		foreign_keys: foreign_keys(sets.get(4), sets.get(5), |_, _, key| key),
		checks,
		description: opt(table, row, "description"),
	})
}

/// A user-defined table type from the result sets of `sql/script/type.sql` after its first.
pub(super) fn assemble_type(memory_optimized: bool, sets: &[Rows]) -> TableType {
	TableType {
		memory_optimized,
		columns: columns(sets.first()),
		indexes: indexes(sets.get(1), sets.get(2)),
		checks: sets
			.get(3)
			.map_or_else(Vec::new, |c| c.rows.iter().map(|r| text(c, r, "definition")).collect()),
	}
}
