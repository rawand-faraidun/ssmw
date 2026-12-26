//! Saving a report's table (disk usage, index statistics, Query Store) as CSV or an Excel workbook: the rows on show,
//! in their order, built in the browser like "Save Results As".

use leptos::prelude::*;
use ssmw_domain::query::{Column, RowBatch, Value};
use ssmw_ui_kit::icon;

use crate::features::query::export::{Format, export};
use crate::features::query::results::Grid;

/// A table to save: its header and its rows.
pub(crate) struct Table {
	pub(crate) columns: Vec<String>,
	pub(crate) rows: Vec<Vec<Value>>,
}

impl Table {
	/// A table with these (translated) column names and no rows yet.
	pub(crate) fn new(columns: &[&str]) -> Self {
		Self {
			columns: columns.iter().map(|c| (*c).to_owned()).collect(),
			rows: Vec::new(),
		}
	}

	pub(crate) fn grid(&self) -> Grid {
		let mut grid = Grid::new(self.columns.iter().map(|c| Column::untyped(c.clone(), true)).collect());
		let mut batch = RowBatch::new(self.columns.len());
		for row in &self.rows {
			batch.push(row);
		}
		grid.push(batch);
		grid
	}

	/// CSV for spreadsheet programs: a byte order mark (so they read UTF-8), and text that would start a formula
	/// (`=`, `+`, `-`, `@`, tab, carriage return — a table named `=HYPERLINK(…)`, a query starting with `--`) kept as
	/// text by a leading `'`. Numbers are left alone.
	pub(crate) fn csv(mut self) -> Vec<u8> {
		for row in &mut self.rows {
			for value in row {
				if let Value::Text(s) = value
					&& s.starts_with(['=', '+', '-', '@', '\t', '\r'])
				{
					s.insert(0, '\'');
				}
			}
		}
		let mut bytes = "\u{feff}".as_bytes().to_vec();
		bytes.extend_from_slice(export(&self.grid(), Format::Csv).as_bytes());
		bytes
	}
}

/// Text cell.
pub(crate) fn text(value: impl Into<String>) -> Value {
	Value::Text(value.into())
}

/// Text cell, empty when absent (a report's blank, not SQL's NULL).
pub(crate) fn maybe(value: Option<impl Into<String>>) -> Value {
	Value::Text(value.map_or_else(String::new, Into::into))
}

/// A file name from the report and the database, without the characters file systems refuse (nor the trailing dots
/// and spaces Windows drops), at most 120 characters.
fn file_name(stem: &str, extension: &str) -> String {
	let clean: String = stem
		.chars()
		.map(|c| {
			if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
				'_'
			} else {
				c
			}
		})
		.take(120)
		.collect();
	let clean = clean.trim_matches(|c: char| c.is_whitespace() || c == '.');
	let clean = if clean.chars().all(|c| c == '_') {
		"table"
	} else {
		clean
	};
	format!("{clean}.{extension}")
}

/// CSV and Excel buttons for a table; `rows` gives the rows on show when one is pressed, `name` the file's stem.
/// Disabled while there is nothing to save (they stay in place, so the toolbar doesn't shift).
#[component]
pub(crate) fn ExportTable(
	#[prop(into)] name: Signal<String>,
	rows: Callback<(), Table>,
	#[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
	let csv = move |_| {
		let bytes = rows.run(()).csv();
		crate::files::download(&file_name(&name.get_untracked(), "csv"), &bytes);
	};
	let excel = move |_| {
		let grid = rows.run(()).grid();
		leptos::task::spawn_local(async move {
			if let Some(bytes) = crate::lazy::table_xlsx(grid).await {
				crate::files::download(&file_name(&name.get_untracked(), "xlsx"), &bytes);
			}
		});
	};
	view! {
		<span class="export-table" role="group" aria-label=move || t!("Save {0}", 0 = name.get())>
			<button class="ghost" title=t!("Save the table as CSV") disabled=disabled on:click=csv>
				{icon("download")}
				"CSV"
			</button>
			<button class="ghost" title=t!("Save the table as an Excel workbook") disabled=disabled on:click=excel>
				{icon("table")}
				{t!("Excel")}
			</button>
		</span>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn file_names() {
		assert_eq!(file_name("Tables of a/b: x?", "csv"), "Tables of a_b_ x_.csv");
		assert_eq!(file_name(" db. ", "csv"), "db.csv");
		assert_eq!(file_name("///", "xlsx"), "table.xlsx");
		assert_eq!(file_name(&"x".repeat(300), "csv").len(), 124);
	}

	#[test]
	fn csv_keeps_formulas_as_text() {
		let mut table = Table::new(&["Table", "Rows"]);
		table.rows.push(vec![text("dbo.T"), Value::Int(3)]);
		table.rows.push(vec![text("=HYPERLINK(\"x\")"), Value::Int(-4)]);
		table.rows.push(vec![maybe(None::<String>), Value::Float(-1.5)]);
		table.rows.push(vec![text("-- a comment"), Value::Int(0)]);
		let csv = String::from_utf8(table.csv()).expect("utf-8");
		assert_eq!(
			csv,
			"\u{feff}Table,Rows\r\ndbo.T,3\r\n\"'=HYPERLINK(\"\"x\"\")\",-4\r\n,-1.5\r\n'-- a comment,0\r\n"
		);
	}
}
