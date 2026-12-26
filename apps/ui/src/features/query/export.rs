//! "Save Results As": a result set as CSV, tab-separated text, JSON or an `INSERT` script, built in the browser
//! from the rows it holds.

use std::fmt::Write as _;

use ssmw_domain::query::{Cell, TextKind};

use crate::features::query::results::{Grid, cell_text};

/// Export formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
	Csv,
	Tsv,
	Json,
	Insert,
}

impl Format {
	pub(crate) const ALL: [Self; 4] = [Self::Csv, Self::Tsv, Self::Json, Self::Insert];

	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::Csv => "CSV",
			Self::Tsv => t!("Tab-separated"),
			Self::Json => "JSON",
			Self::Insert => t!("INSERT script"),
		}
	}

	pub(crate) const fn extension(self) -> &'static str {
		match self {
			Self::Csv => "csv",
			Self::Tsv => "txt",
			Self::Json => "json",
			Self::Insert => "sql",
		}
	}
}

pub(crate) fn export(grid: &Grid, format: Format) -> String {
	match format {
		Format::Csv => delimited(grid, ','),
		Format::Tsv => delimited(grid, '\t'),
		Format::Json => json(grid),
		Format::Insert => inserts(grid),
	}
}

/// One CSV field (RFC 4180 quoting).
pub(crate) fn field(text: &str, sep: char) -> String {
	if text.contains([sep, '"', '\r', '\n']) {
		format!("\"{}\"", text.replace('"', "\"\""))
	} else {
		text.to_owned()
	}
}

/// RFC 4180 quoting; NULL is written as `NULL`, as SSMS does.
fn delimited(grid: &Grid, sep: char) -> String {
	let field = |text: &str| field(text, sep);
	let mut out = String::new();
	let header: Vec<String> = grid.columns.iter().map(|c| field(&c.name)).collect();
	out.push_str(&header.join(&sep.to_string()));
	out.push_str("\r\n");
	for r in 0..grid.loaded {
		let row: Vec<String> = (0..grid.columns.len())
			.map(|c| field(&cell_text(grid.cell(r, c))))
			.collect();
		out.push_str(&row.join(&sep.to_string()));
		out.push_str("\r\n");
	}
	out
}

fn json_string(out: &mut String, s: &str) {
	out.push('"');
	for c in s.chars() {
		match c {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str("\\n"),
			'\r' => out.push_str("\\r"),
			'\t' => out.push_str("\\t"),
			c if c < ' ' => {
				let _ = write!(out, "\\u{:04x}", u32::from(c));
			}
			c => out.push(c),
		}
	}
	out.push('"');
}

/// An array of objects keyed by column name; exact numerics stay strings so no precision is lost.
fn json(grid: &Grid) -> String {
	let mut out = String::from("[");
	for r in 0..grid.loaded {
		out.push_str(if r == 0 { "\n  {" } else { ",\n  {" });
		for (c, column) in grid.columns.iter().enumerate() {
			if c > 0 {
				out.push_str(", ");
			}
			json_string(&mut out, &column.name);
			out.push_str(": ");
			match grid.cell(r, c) {
				Cell::Null => out.push_str("null"),
				Cell::Bool(b) => out.push_str(if b { "true" } else { "false" }),
				Cell::Int(n) => {
					let _ = write!(out, "{n}");
				}
				Cell::Float(f) if f.is_finite() => {
					let _ = write!(out, "{f}");
				}
				other => json_string(&mut out, &cell_text(other)),
			}
		}
		out.push('}');
	}
	out.push_str(if grid.loaded == 0 { "]\n" } else { "\n]\n" });
	out
}

/// A cell as a T-SQL literal: `N'…'` with quotes doubled, numbers as they are, `0x…`, `NULL`.
pub(crate) fn literal(cell: Cell<'_>) -> String {
	match cell {
		Cell::Null => "NULL".to_owned(),
		Cell::Bool(b) => if b { "1" } else { "0" }.to_owned(),
		Cell::Int(n) => n.to_string(),
		Cell::Float(f) => f.to_string(),
		Cell::Text(TextKind::Decimal, s) => s.to_owned(),
		Cell::Text(_, s) => ssmw_tsql::quote_string(s),
		binary @ Cell::Binary(_) => cell_text(binary),
	}
}

/// One `INSERT` per row into a placeholder table, with T-SQL literals (`N'…'`, `0x…`, `NULL`): the given rows and
/// columns of a result set.
pub(crate) fn insert_script(grid: &Grid, rows: impl Iterator<Item = usize>, columns: &[usize]) -> String {
	let names: Vec<String> = columns
		.iter()
		.map(|&i| {
			let c = &grid.columns[i];
			let name = if c.name.is_empty() {
				format!("Column{}", i + 1)
			} else {
				c.name.clone()
			};
			ssmw_tsql::quote_ident(&name).unwrap_or_else(|_| format!("[Column{}]", i + 1))
		})
		.collect();
	let mut out = String::from("-- Rows from SSMW. Replace [Results] with the target table.\n");
	for r in rows {
		let values: Vec<String> = columns.iter().map(|&c| literal(grid.cell(r, c))).collect();
		let _ = writeln!(
			out,
			"INSERT INTO [Results] ({}) VALUES ({});",
			names.join(", "),
			values.join(", ")
		);
	}
	out
}

fn inserts(grid: &Grid) -> String {
	let columns: Vec<usize> = (0..grid.columns.len()).collect();
	insert_script(grid, 0..grid.loaded, &columns)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::query::{Column, RowBatch, Value};

	use super::*;

	fn sample() -> Grid {
		let mut grid = Grid::new(vec![
			Column::untyped("id", false),
			Column::untyped("note", true),
			Column::untyped("price", true),
		]);
		let mut batch = RowBatch::new(3);
		batch.push(&[
			Value::Int(1),
			Value::Text("say \"hi\", it's".into()),
			Value::Decimal("12.50".into()),
		]);
		batch.push(&[Value::Int(2), Value::Null, Value::Null]);
		grid.push(batch);
		grid
	}

	#[test]
	fn csv_quotes_like_rfc_4180() {
		assert_eq!(
			export(&sample(), Format::Csv),
			"id,note,price\r\n1,\"say \"\"hi\"\", it's\",12.50\r\n2,NULL,NULL\r\n"
		);
	}

	#[test]
	fn json_keeps_types() {
		assert_eq!(
			export(&sample(), Format::Json),
			"[\n  {\"id\": 1, \"note\": \"say \\\"hi\\\", it's\", \"price\": \"12.50\"},\n  {\"id\": 2, \"note\": null, \"price\": null}\n]\n"
		);
	}

	#[test]
	fn inserts_use_tsql_literals() {
		let script = export(&sample(), Format::Insert);
		assert!(script.contains("INSERT INTO [Results] ([id], [note], [price]) VALUES (1, N'say \"hi\", it''s', 12.50);"));
		assert!(script.contains("VALUES (2, NULL, NULL);"));
	}
}
