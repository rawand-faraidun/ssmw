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
		Format::Csv => csv(grid),
		Format::Tsv => tsv(grid),
		Format::Json => json(grid),
		Format::Insert => inserts(grid),
	}
}

/// What a CSV file starts with, so that spreadsheet programs read it as UTF-8.
pub(crate) const BYTE_ORDER_MARK: char = '\u{feff}';

/// Text a spreadsheet would run as a formula (`=HYPERLINK(…)`, but also a query that starts with `--`) is kept as
/// text by a leading `'`. Tab-separated text and JSON have the values as they are.
fn harmless(text: String) -> String {
	if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
		format!("'{text}")
	} else {
		text
	}
}

/// A column's name in a CSV file.
pub(crate) fn csv_name(name: &str) -> String {
	field(&harmless(name.to_owned()), ',')
}

/// A text in a CSV file as it is, for programs that read data and not for spreadsheets.
pub(crate) fn csv_exact(text: &str) -> String {
	field(text, ',')
}

/// A value in a CSV file; numbers are left alone.
pub(crate) fn csv_cell(cell: Cell<'_>) -> String {
	let text = cell_text(cell);
	match cell {
		Cell::Text(kind, _) if kind != TextKind::Decimal => field(&harmless(text), ','),
		_ => field(&text, ','),
	}
}

/// One field (RFC 4180 quoting).
fn field(text: &str, sep: char) -> String {
	if text.contains([sep, '"', '\r', '\n']) {
		format!("\"{}\"", text.replace('"', "\"\""))
	} else {
		text.to_owned()
	}
}

fn csv(grid: &Grid) -> String {
	let mut out = String::from(BYTE_ORDER_MARK);
	out.push_str(&delimited(grid, ",", csv_name, csv_cell));
	out
}

fn tsv(grid: &Grid) -> String {
	delimited(
		grid,
		"\t",
		|name| field(name, '\t'),
		|cell| field(&cell_text(cell), '\t'),
	)
}

/// NULL is written as `NULL`, as SSMS does.
fn delimited(grid: &Grid, sep: &str, name: impl Fn(&str) -> String, value: impl Fn(Cell<'_>) -> String) -> String {
	let mut out = String::new();
	let header: Vec<String> = grid.columns.iter().map(|c| name(&c.name)).collect();
	out.push_str(&header.join(sep));
	out.push_str("\r\n");
	for r in 0..grid.loaded {
		let row: Vec<String> = (0..grid.columns.len()).map(|c| value(grid.cell(r, c))).collect();
		out.push_str(&row.join(sep));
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

/// A row as an object keyed by column name; exact numerics stay strings so no precision is lost.
pub(crate) fn json_row<'a>(out: &mut String, names: impl Iterator<Item = &'a str>, cell: impl Fn(usize) -> Cell<'a>) {
	out.push('{');
	for (c, name) in names.enumerate() {
		if c > 0 {
			out.push_str(", ");
		}
		json_string(out, name);
		out.push_str(": ");
		match cell(c) {
			Cell::Null => out.push_str("null"),
			Cell::Bool(b) => out.push_str(if b { "true" } else { "false" }),
			Cell::Int(n) => {
				let _ = write!(out, "{n}");
			}
			Cell::Float(f) if f.is_finite() => {
				let _ = write!(out, "{f}");
			}
			other => json_string(out, &cell_text(other)),
		}
	}
	out.push('}');
}

/// An array of objects.
fn json(grid: &Grid) -> String {
	let mut out = String::from("[");
	for r in 0..grid.loaded {
		out.push_str(if r == 0 { "\n  " } else { ",\n  " });
		json_row(&mut out, grid.columns.iter().map(|c| c.name.as_str()), |c| {
			grid.cell(r, c)
		});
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
		Cell::Text(_, s) => ssmw_tsql::quote_text(s),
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
			"\u{feff}id,note,price\r\n1,\"say \"\"hi\"\", it's\",12.50\r\n2,NULL,NULL\r\n"
		);
	}

	#[test]
	fn csv_has_no_formulas() {
		let mut grid = Grid::new(vec![Column::untyped("=1+1", false), Column::untyped("n", true)]);
		let mut batch = RowBatch::new(2);
		batch.push(&[Value::Text("=HYPERLINK(\"x\")".into()), Value::Int(-1)]);
		batch.push(&[Value::Text("-- a, b".into()), Value::Decimal("-2.5".into())]);
		grid.push(batch);
		assert_eq!(
			export(&grid, Format::Csv),
			"\u{feff}'=1+1,n\r\n\"'=HYPERLINK(\"\"x\"\")\",-1\r\n\"'-- a, b\",-2.5\r\n"
		);
		assert_eq!(
			export(&grid, Format::Tsv),
			"=1+1\tn\r\n\"=HYPERLINK(\"\"x\"\")\"\t-1\r\n-- a, b\t-2.5\r\n"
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
