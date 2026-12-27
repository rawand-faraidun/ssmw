//! Changing a query result's cells in place (double-click or F2 on a cell). SQL Server describes the batch that
//! produced the result, without running it: when every column comes from one table and the result shows that
//! table's key, the cells of that table's columns can be typed over. The changes become the same all-or-nothing
//! script as Edit Top N Rows (each UPDATE must find its row by key and by the values as read), shown (See the script)
//! or run in a new query window (Apply).
//!
//! The batch is described in the database it ran in; batches after a `USE`, `EXECUTE AS` or `SETUSER` (names could
//! resolve elsewhere) and results that don't match the description (names, types) stay view only.

use std::collections::BTreeMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::edit::{NotEditable, ResultEdit, ResultSource, RowEdit};
use ssmw_domain::query::{Cell, Column, Value};
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};

use crate::connection::Api;
use crate::documents::Documents;
use crate::workspace::OpenServers;

/// Values typed over in one result, by (row in the result, column); `None` is NULL.
pub(crate) type Changes = BTreeMap<(usize, usize), Option<String>>;

/// What a query window lends its grids to change their cells.
#[derive(Clone, Copy)]
pub(crate) struct ResultEditing {
	pub(crate) connection: ConnectionId,
	pub(crate) server: StoredValue<String>,
	/// A script runs in the window: its grids are still filling.
	pub(crate) busy: Signal<bool>,
	/// Values typed over, by (grid, row in the result, column): the window's, so they outlive a grid shown as text.
	pub(crate) changes: RwSignal<BTreeMap<(usize, usize, usize), Option<String>>>,
	/// The changes went to a query window with Apply (running the query again needn't ask).
	pub(crate) handed: RwSignal<bool>,
}

impl ResultEditing {
	/// The changes of one result.
	pub(crate) fn of(changes: &BTreeMap<(usize, usize, usize), Option<String>>, grid: usize) -> Changes {
		changes
			.range((grid, 0, 0)..(grid + 1, 0, 0))
			.map(|((_, r, c), v)| ((*r, *c), v.clone()))
			.collect()
	}
}

/// A typed value as its column would hold it, so that it is copied and saved like the values around it.
pub(crate) fn typed(type_name: &str, text: Option<&str>) -> Value {
	let Some(text) = text else {
		return Value::Null;
	};
	let base = type_name
		.split('(')
		.next()
		.unwrap_or_default()
		.trim()
		.to_ascii_lowercase();
	let value = text.trim();
	let other = || Value::Text(text.to_owned());
	match base.as_str() {
		"bit" => match value.to_ascii_lowercase().as_str() {
			"true" | "1" => Value::Bool(true),
			"false" | "0" => Value::Bool(false),
			_ => other(),
		},
		"int" | "bigint" | "smallint" | "tinyint" => value.parse().map_or_else(|_| other(), Value::Int),
		"float" | "real" => match value.parse::<f64>() {
			Ok(f) if f.is_finite() => Value::Float(f),
			_ => other(),
		},
		"decimal" | "numeric" | "money" | "smallmoney"
			if value.parse::<f64>().is_ok() && value.contains(|c: char| c.is_ascii_digit()) =>
		{
			Value::Decimal(value.to_owned())
		}
		"binary" | "varbinary" | "timestamp" | "rowversion" => bytes(value).map_or_else(other, Value::Binary),
		_ => other(),
	}
}

/// `0x…` as bytes.
fn bytes(text: &str) -> Option<Vec<u8>> {
	let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))?;
	(digits.is_ascii() && digits.len().is_multiple_of(2))
		.then(|| {
			(0..digits.len())
				.step_by(2)
				.map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok())
				.collect()
		})
		.flatten()
}

/// A batch that may leave the database, user or settings it started with (what follows can't be described from
/// another session), that reads remote data (describing it would reach the remote side) or history rows
/// (`FOR SYSTEM_TIME`): its result and those after it stay view only.
pub(crate) fn changes_context(text: &str) -> bool {
	let words: Vec<String> = ssmw_tsql::tokenize(text)
		.filter(|t| !t.kind.is_trivia())
		.map(|t| {
			if t.kind == ssmw_tsql::TokenKind::Word {
				t.text(text).to_ascii_uppercase()
			} else {
				String::new()
			}
		})
		.collect();
	words.iter().enumerate().any(|(i, w)| {
		matches!(
			w.as_str(),
			"USE"
				| "SETUSER"
				| "QUOTED_IDENTIFIER"
				| "FMTONLY"
				| "OPENQUERY"
				| "OPENROWSET"
				| "OPENDATASOURCE"
				| "SYSTEM_TIME"
		) || (matches!(w.as_str(), "EXEC" | "EXECUTE") && words.get(i + 1).is_some_and(|n| n == "AS"))
	})
}

/// The description is of the result that arrived: same column names and (when known) types.
fn same_shape(found: &ResultSource, columns: &[Column]) -> bool {
	found.shape.len() == columns.len()
		&& found.columns.len() == columns.len()
		&& found
			.shape
			.iter()
			.zip(columns)
			.all(|((name, kind), c)| *name == c.name && (c.type_name.is_empty() || kind.eq_ignore_ascii_case(&c.type_name)))
}

/// Whether a grid's cells can be changed, once asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
	Unknown,
	Asking,
	Ready(Box<(ResultSource, ResultEdit)>),
	/// Why not, to say so.
	ViewOnly(String),
}

/// A cell as the edit script reads it back (`None`: NULL): `True` / `False`, `0x…`, numbers and text as shown.
pub(crate) fn edit_text(cell: Cell<'_>) -> Option<String> {
	match cell {
		Cell::Null => None,
		Cell::Bool(b) => Some(if b { "True" } else { "False" }.to_owned()),
		Cell::Float(f) => Some(format!("{f:?}")),
		other => Some(crate::features::query::results::cell_text(other)),
	}
}

fn why_not(why: &NotEditable, table: &str) -> String {
	match why {
		NotEditable::NoKey => {
			t!(
				"{table} has no primary key or unique key on NOT NULL columns: its rows can't be changed here.",
				table = table
			)
		}
		NotEditable::ReadOnly(_) => t!("Rows of {table} can't be changed here.", table = table),
		NotEditable::KeyMissing(columns) => t!(
			"Add the key ({columns}) to the query to change these rows here.",
			columns = columns.join(", ")
		),
	}
}

/// Asks once what the grid's batch reads from; `then` runs when the answer is in.
pub(crate) fn describe(
	api: Api,
	editing: ResultEditing,
	statement: Option<(String, String)>,
	columns: Vec<Column>,
	source: RwSignal<Source>,
	then: impl FnOnce() + 'static,
) {
	let Some((database, statement)) = statement else {
		source.set(Source::ViewOnly(
			t!("Only a batch's first result can be changed in place, and not after USE, EXECUTE AS or remote data.")
				.to_owned(),
		));
		then();
		return;
	};
	source.set(Source::Asking);
	let call = ExplorerCall::ResultSource {
		connection: editing.connection,
		database,
		statement,
	};
	spawn_local(async move {
		let answer = match api.call(call).await {
			Ok(Reply::ResultSource(Some(found))) if same_shape(&found, &columns) => {
				let table = format!("{}.{}", found.schema, found.table);
				match found.editing() {
					Ok(edit) => Source::Ready(Box::new((found, edit))),
					Err(why) => Source::ViewOnly(why_not(&why, &table)),
				}
			}
			Ok(Reply::ResultSource(_)) => {
				Source::ViewOnly(t!("Only results that come from one table can be changed in place.").to_owned())
			}
			Ok(_) => Source::ViewOnly(t!("unexpected reply").to_owned()),
			Err(e) => Source::ViewOnly(e.message),
		};
		if source.try_set(answer).is_none() {
			then();
		}
	});
}

/// The changed cells, by (row in the result, column), as rows of the table.
pub(crate) fn row_edits(
	edit: &ResultEdit,
	changes: &Changes,
	row: impl Fn(usize) -> Vec<Option<String>>,
) -> Vec<RowEdit> {
	let mut rows: BTreeMap<usize, Vec<(usize, Option<String>)>> = BTreeMap::new();
	for ((r, c), value) in changes {
		rows.entry(*r).or_default().push((*c, value.clone()));
	}
	rows
		.into_iter()
		.map(|(r, cells)| edit.update(&row(r), &cells))
		.collect()
}

/// Script (a new window with the script) or Save (one that runs it); `done` gets what went wrong, or `None`.
pub(crate) fn hand_over(
	(docs, open): (Documents, OpenServers),
	editing: ResultEditing,
	source: &ResultSource,
	edits: Vec<RowEdit>,
	run: bool,
	done: impl FnOnce(Option<String>) + 'static,
) {
	let azure_db = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == editing.connection)
			.is_some_and(|s| s.info.engine == Engine::AzureSqlDatabase)
	});
	let (database, schema, table) = (source.database.clone(), source.schema.clone(), source.table.clone());
	let info = match source.editing() {
		Ok(edit) => edit.table,
		Err(why) => return done(Some(why_not(&why, &table))),
	};
	spawn_local(async move {
		let script =
			crate::lazy::result_edit_script((!azure_db).then(|| database.clone()), schema, table, info, edits).await;
		match script {
			Ok(text) => {
				let server = editing.server.get_value();
				if run {
					docs.open_query_and_run(editing.connection, server, Some(database), text);
				} else {
					docs.open_query(editing.connection, server, Some(database), Some(text));
				}
				done(None);
			}
			Err(e) => done(Some(e)),
		}
	});
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn typed_values_are_like_their_columns() {
		assert_eq!(typed("bit", Some("True")), Value::Bool(true));
		assert_eq!(typed("int", Some(" 12 ")), Value::Int(12));
		assert_eq!(typed("int", Some("twelve")), Value::Text("twelve".into()));
		assert_eq!(typed("decimal(10,2)", Some("1.50")), Value::Decimal("1.50".into()));
		assert_eq!(typed("money", Some("inf")), Value::Text("inf".into()));
		assert_eq!(typed("float", Some("NaN")), Value::Text("NaN".into()));
		assert_eq!(typed("varbinary(max)", Some("0x01FF")), Value::Binary(vec![1, 255]));
		assert_eq!(typed("varbinary(max)", Some("0x1")), Value::Text("0x1".into()));
		assert_eq!(typed("nvarchar(20)", Some(" x ")), Value::Text(" x ".into()));
		assert_eq!(typed("nvarchar(20)", None), Value::Null);
	}

	#[test]
	fn a_batch_that_moves_elsewhere_is_noticed() {
		assert!(changes_context("USE shop;\nSELECT 1"));
		assert!(changes_context("execute  as user = 'x'; select 1"));
		assert!(changes_context("SETUSER 'x'"));
		assert!(changes_context("SELECT * FROM OPENQUERY(srv, 'SELECT 1')"));
		assert!(changes_context("SELECT * FROM dbo.T FOR SYSTEM_TIME ALL"));
		assert!(!changes_context(
			"SELECT [use], 'USE x' AS t /* USE y */ FROM dbo.T; EXEC dbo.p"
		));
	}
}
