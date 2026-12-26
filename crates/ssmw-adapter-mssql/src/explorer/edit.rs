//! Edit Top N Rows results into domain types; cells as the text the editor shows and the script parses back.

use std::fmt::Write as _;

use ssmw_application::ports::{Rows, Value};
use ssmw_domain::edit::{EditColumn, EditTable, ResultSource};

/// Values longer than this come back NULL (with their length): not editable, never compared.
const LARGE: i64 = 65_536;

fn text(rows: &Rows, row: &[Value], name: &str) -> String {
	rows
		.column(name)
		.and_then(|i| row[i].as_str())
		.unwrap_or_default()
		.to_owned()
}

fn int(rows: &Rows, row: &[Value], name: &str) -> i32 {
	rows
		.column(name)
		.and_then(|i| row[i].as_i64())
		.and_then(|n| i32::try_from(n).ok())
		.unwrap_or(0)
}

fn flag(rows: &Rows, row: &[Value], name: &str) -> bool {
	rows.column(name).and_then(|i| row[i].as_bool()).unwrap_or(false)
}

/// A cell as editable text: `None` for NULL, `True`/`False` for bit, `0x…` for binary, floats with an exponent when
/// needed (`1e-40`, valid T-SQL) and `real` at its own precision — what [`ssmw_scripting::edit`] reads back.
fn cell(value: &Value, column: &EditColumn) -> Option<String> {
	match value {
		Value::Null => None,
		Value::Bool(b) => Some(if *b { "True" } else { "False" }.to_owned()),
		Value::Int(n) => Some(n.to_string()),
		#[allow(clippy::cast_possible_truncation, reason = "real columns hold f32 values")]
		Value::Float(f) if column.base_type == "real" => Some(format!("{:?}", *f as f32)),
		Value::Float(f) => Some(format!("{f:?}")),
		Value::Decimal(s) | Value::Text(s) | Value::Other(s) => Some(s.clone()),
		Value::Binary(bytes) => Some(bytes.iter().fold(String::from("0x"), |mut s, b| {
			let _ = write!(s, "{b:02X}");
			s
		})),
	}
}

fn columns(rows: &Rows) -> Vec<EditColumn> {
	rows
		.rows
		.iter()
		.map(|r| EditColumn {
			name: text(rows, r, "name"),
			base_type: text(rows, r, "base_type").to_ascii_lowercase(),
			type_name: text(rows, r, "type_name"),
			max_length: int(rows, r, "max_length"),
			precision: int(rows, r, "precision"),
			scale: int(rows, r, "scale"),
			nullable: flag(rows, r, "is_nullable"),
			identity: flag(rows, r, "is_identity"),
			computed: flag(rows, r, "is_computed"),
			generated_always: flag(rows, r, "generated_always"),
			key_ordinal: int(rows, r, "key_ordinal"),
			collation: Some(text(rows, r, "collation_name")).filter(|c| !c.is_empty()),
			sparse: flag(rows, r, "is_sparse"),
			column_set: flag(rows, r, "is_column_set"),
			masked: flag(rows, r, "is_masked"),
			encrypted: flag(rows, r, "is_encrypted"),
			large: flag(rows, r, "is_large"),
		})
		.collect()
}

pub(super) fn table(sets: &[Rows]) -> EditTable {
	let mut table = EditTable::default();
	if let Some((rows, r)) = sets.first().and_then(|rows| rows.rows.first().map(|r| (rows, r))) {
		table.key = Some(text(rows, r, "key_name")).filter(|k| !k.is_empty());
		table.memory_optimized = flag(rows, r, "is_memory_optimized");
		table.read_only = if flag(rows, r, "is_filetable") {
			Some("a FileTable".to_owned())
		} else if int(rows, r, "temporal_type") == 1 {
			Some("the history table of a system-versioned table".to_owned())
		} else if int(rows, r, "ledger_type") != 0 {
			Some("a ledger table".to_owned())
		} else {
			None
		};
	}
	table.columns = sets.get(1).map(columns).unwrap_or_default();
	let large: Vec<usize> = table
		.columns
		.iter()
		.enumerate()
		.filter(|(_, c)| c.large)
		.map(|(i, _)| i)
		.collect();
	let width = table.columns.len();
	if let Some(rows) = sets.get(2) {
		for (r, row) in rows.rows.iter().enumerate() {
			table.rows.push(
				row
					.iter()
					.take(width)
					.zip(&table.columns)
					.map(|(v, c)| cell(v, c))
					.collect(),
			);
			// The lengths of the large columns follow the visible ones, in the same order.
			for (n, &c) in large.iter().enumerate() {
				if row
					.get(width + n)
					.and_then(Value::as_i64)
					.is_some_and(|len| len > LARGE)
				{
					table.truncated.push((r, c));
				}
			}
		}
	}
	table
}

/// The one table behind a described result (`edit.result_source`), without its columns' facts yet: `None` when the
/// statement couldn't be described, shows no table column, reads several tables (hidden key columns count: a join
/// duplicates rows), the same table twice (a self-join, an APPLY: browse mode can't tell which one a column is from),
/// a linked server's, or the catalog's.
pub(super) fn described(rows: &Rows, database: &str) -> Option<ResultSource> {
	let opt = |row: &[Value], name: &str| rows.column(name).and_then(|i| row[i].as_str()).map(str::to_owned);
	let mut table: Option<(String, String, String)> = None;
	let mut seen = std::collections::HashSet::new();
	let mut columns = Vec::new();
	let mut shape = Vec::new();
	for row in &rows.rows {
		if rows
			.column("error_number")
			.is_some_and(|i| !matches!(row[i], Value::Null))
			|| opt(row, "source_server").is_some()
		{
			return None;
		}
		let hidden = flag(rows, row, "is_hidden");
		if !hidden {
			shape.push((text(rows, row, "name"), text(rows, row, "system_type_name")));
		}
		let (Some(name), Some(schema), Some(column)) = (
			opt(row, "source_table"),
			opt(row, "source_schema"),
			opt(row, "source_column"),
		) else {
			if !hidden {
				columns.push(None);
			}
			continue;
		};
		let source = (
			opt(row, "source_database").unwrap_or_else(|| database.to_owned()),
			schema,
			name,
		);
		if source.1.eq_ignore_ascii_case("sys") || source.0.eq_ignore_ascii_case("mssqlsystemresource") {
			return None;
		}
		match &table {
			Some(t) if *t != source => return None,
			Some(_) => {}
			None => table = Some(source),
		}
		// The table's column a second time (visible or hidden): the table is read more than once.
		if !seen.insert(column.to_lowercase()) {
			return None;
		}
		if !hidden {
			columns.push(Some(column));
		}
	}
	let (database, schema, table) = table?;
	Some(ResultSource {
		database,
		schema,
		table,
		info: EditTable::default(),
		columns,
		shape,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn floats_keep_exponents() {
		let float = EditColumn {
			base_type: "float".into(),
			..EditColumn::default()
		};
		let real = EditColumn {
			base_type: "real".into(),
			..EditColumn::default()
		};
		assert_eq!(cell(&Value::Float(1e-40), &float).as_deref(), Some("1e-40"));
		assert_eq!(cell(&Value::Float(1e300), &float).as_deref(), Some("1e300"));
		assert_eq!(cell(&Value::Float(f64::from(0.1_f32)), &real).as_deref(), Some("0.1"));
	}

	fn described_rows(rows: &[[Option<&str>; 5]]) -> Rows {
		let text = |v: Option<&str>| v.map_or(Value::Null, |s| Value::Text(s.to_owned()));
		Rows {
			columns: [
				"name",
				"system_type_name",
				"is_hidden",
				"source_server",
				"source_database",
				"source_schema",
				"source_table",
				"source_column",
			]
			.into_iter()
			.chain(["error_number"])
			.map(str::to_owned)
			.collect(),
			rows: rows
				.iter()
				.map(|[hidden, db, schema, table, column]| {
					vec![
						text(*column),
						Value::Text("int".to_owned()),
						Value::Bool(hidden.is_some()),
						Value::Null,
						text(*db),
						text(*schema),
						text(*table),
						text(*column),
						Value::Null,
					]
				})
				.collect(),
		}
	}

	#[test]
	fn a_result_of_one_table_names_it() {
		let rows = described_rows(&[
			[None, Some("shop"), Some("dbo"), Some("Orders"), Some("Qty")],
			[None, None, None, None, None],
			[Some("1"), Some("shop"), Some("dbo"), Some("Orders"), Some("Id")],
		]);
		let source = described(&rows, "master").expect("one table");
		assert_eq!(
			(source.database.as_str(), source.schema.as_str(), source.table.as_str()),
			("shop", "dbo", "Orders")
		);
		// The hidden key column is not one of the result's.
		assert_eq!(source.columns, [Some("Qty".to_owned()), None]);
		let two = described_rows(&[
			[None, Some("shop"), Some("dbo"), Some("Orders"), Some("Qty")],
			[None, Some("shop"), Some("dbo"), Some("Lines"), Some("Qty")],
		]);
		assert_eq!(described(&two, "shop"), None);
		// A self-join: the hidden key of the second instance repeats the first one's.
		let twice = described_rows(&[
			[None, Some("shop"), Some("dbo"), Some("Orders"), Some("Id")],
			[None, Some("shop"), Some("dbo"), Some("Orders"), Some("Qty")],
			[Some("1"), Some("shop"), Some("dbo"), Some("Orders"), Some("Id")],
		]);
		assert_eq!(described(&twice, "shop"), None);
		let catalog = described_rows(&[[None, Some("shop"), Some("sys"), Some("sysschobjs"), Some("name")]]);
		assert_eq!(described(&catalog, "shop"), None);
		assert_eq!(
			described(&described_rows(&[[None, None, None, None, None]]), "shop"),
			None
		);
		let mut failed = described_rows(&[[None, None, None, None, None]]);
		failed.rows[0][8] = Value::Int(208);
		assert_eq!(described(&failed, "shop"), None);
	}
}
