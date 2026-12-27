//! A table's rows as `INSERT` statements, written while they are read.

use std::fmt::Write as _;

use ssmw_domain::metadata::{TableColumn, TableDefinition};
use ssmw_domain::query::{Cell, RowBatch, TextKind};
use ssmw_tsql::{QuoteError, quote_string, quote_text};

use crate::table::{q, two_part};

/// SQL Server takes no more rows in one `VALUES`.
const ROWS: usize = 1_000;
/// A statement gets no longer than this, except for one long row.
const LONG: usize = 256 * 1024;

/// Types that are read as their bytes and written the same way.
const BYTES: [&str; 3] = ["hierarchyid", "geometry", "geography"];

/// Whether a value can be given for the column.
pub(crate) fn written(c: &TableColumn) -> bool {
	c.computed.is_none()
		&& c.generated.is_none()
		&& !c.column_set
		&& !matches!(c.type_name.as_str(), "timestamp" | "rowversion")
}

/// Why SSMW can't write a table's rows; `None`: it can.
pub fn no_rows(table: &TableDefinition) -> Option<&'static str> {
	if table.unsupported.is_some() {
		Some("its structure isn't scripted either")
	} else if table.columns.iter().any(|c| c.encryption.is_some()) {
		Some("columns that are always encrypted can only be written by a program with their key")
	} else if !table.columns.iter().any(written) {
		Some("no column of it can be written")
	} else {
		None
	}
}

/// Reads what [`Inserts`] writes: the columns that can be written, in the order of the table.
///
/// # Errors
/// A name that can't be quoted.
pub fn select_rows(table: &TableDefinition) -> Result<String, QuoteError> {
	let mut columns = Vec::new();
	for c in table.columns.iter().filter(|c| written(c)) {
		let name = q(&c.name)?;
		columns.push(if BYTES.contains(&c.type_name.as_str()) {
			format!("CAST({name} AS varbinary(max)) AS {name}")
		} else {
			name
		});
	}
	Ok(format!(
		"SELECT {} FROM {};",
		columns.join(", "),
		two_part(&table.schema, &table.name)?
	))
}

/// Writes the rows of one table.
#[derive(Debug, Clone)]
pub struct Inserts {
	name: String,
	start: String,
	kinds: Vec<String>,
	identity: bool,
	if_missing: bool,
	/// Rows in one `VALUES`. One with `sql_variant`, which takes the type of its value: several rows would get the same.
	most: usize,
	open: usize,
	begun: bool,
	length: usize,
	/// What ends a statement's batch.
	ending: &'static str,
	pub rows: u64,
}

impl Inserts {
	/// `if_missing`: nothing is written into a table that has rows already.
	///
	/// # Errors
	/// A name that can't be quoted.
	pub fn new(table: &TableDefinition, if_missing: bool) -> Result<Self, QuoteError> {
		let name = two_part(&table.schema, &table.name)?;
		let columns: Vec<&TableColumn> = table.columns.iter().filter(|c| written(c)).collect();
		let names = columns.iter().map(|c| q(&c.name)).collect::<Result<Vec<_>, _>>()?;
		Ok(Self {
			start: format!("INSERT {name} ({}) VALUES", names.join(", ")),
			name,
			kinds: columns.iter().map(|c| c.type_name.clone()).collect(),
			identity: columns.iter().any(|c| c.identity.is_some()),
			if_missing,
			most: if columns.iter().any(|c| c.type_name == "sql_variant") {
				1
			} else {
				ROWS
			},
			open: 0,
			begun: false,
			length: 0,
			ending: "GO\n",
			rows: 0,
		})
	}

	/// Ends each batch with this instead of `GO`.
	#[must_use]
	pub(crate) fn ending(mut self, ending: &'static str) -> Self {
		self.ending = ending;
		self
	}

	/// Adds rows to `out`.
	pub fn add(&mut self, batch: &RowBatch, out: &mut String) {
		for row in 0..batch.len() {
			self.row(batch, row, out);
		}
	}

	pub(crate) fn row(&mut self, batch: &RowBatch, row: usize, out: &mut String) {
		if !self.begun {
			self.begun = true;
			if self.if_missing {
				let _ = writeln!(out, "IF EXISTS (SELECT 1 FROM {}) SET NOEXEC ON;\nGO", self.name);
			}
			if self.identity {
				let _ = writeln!(out, "SET IDENTITY_INSERT {} ON;\nGO", self.name);
			}
		}
		let before = out.len();
		if self.open == 0 {
			out.push_str(&self.start);
			out.push_str("\n\t(");
		} else {
			out.push_str(",\n\t(");
		}
		for (at, kind) in self.kinds.iter().enumerate() {
			if at > 0 {
				out.push_str(", ");
			}
			value(batch.cell(row, at), kind, out);
		}
		out.push(')');
		self.open += 1;
		self.rows += 1;
		self.length += out.len() - before;
		if self.open == self.most || self.length >= LONG {
			self.close(out);
		}
	}

	fn close(&mut self, out: &mut String) {
		if self.open > 0 {
			out.push_str(";\n");
			out.push_str(self.ending);
		}
		self.open = 0;
		self.length = 0;
	}

	/// Ends the table.
	pub fn end(&mut self, out: &mut String) {
		self.close(out);
		if self.begun {
			if self.identity {
				let _ = writeln!(out, "SET IDENTITY_INSERT {} OFF;\nGO", self.name);
			}
			if self.if_missing {
				out.push_str("SET NOEXEC OFF;\nGO\n");
			}
		}
	}
}

/// A cell as SQL Server reads it back, whatever the language of the login is.
pub fn value(cell: Cell<'_>, type_name: &str, out: &mut String) {
	match cell {
		Cell::Null => out.push_str("NULL"),
		Cell::Bool(b) => out.push(if b { '1' } else { '0' }),
		Cell::Int(n) => {
			let _ = write!(out, "{n}");
		}
		Cell::Float(f) => {
			let _ = write!(out, "{f:e}");
		}
		Cell::Text(TextKind::Decimal, s) => out.push_str(s),
		// `2026-01-31 13:45` means the 1st of the 31st month to some languages; with a T it doesn't.
		Cell::Text(TextKind::Other, s) if matches!(type_name, "datetime" | "smalldatetime") => {
			out.push_str(&quote_string(&s.replacen(' ', "T", 1)));
		}
		Cell::Text(_, s) => out.push_str(&quote_text(s)),
		Cell::Binary(bytes) => {
			out.push_str("0x");
			for byte in bytes {
				let _ = write!(out, "{byte:02X}");
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::query::Value;

	use super::*;
	use crate::table::tests::{column, table};

	fn notes() -> TableDefinition {
		let mut id = column("Id", "int");
		id.identity = Some(("1".into(), "1".into()));
		let mut twice = column("Twice", "int");
		twice.computed = Some("([Id]*(2))".into());
		let mut t = table(vec![
			id,
			column("At", "datetime"),
			twice,
			column("Place", "geography"),
			column("Ver", "timestamp"),
			column("How", "float"),
		]);
		t.schema = "dbo".into();
		t.name = "Note".into();
		t
	}

	#[test]
	fn values_come_back_the_same() {
		let table = notes();
		assert_eq!(
			select_rows(&table).expect("names"),
			"SELECT [Id], [At], CAST([Place] AS varbinary(max)) AS [Place], [How] FROM [dbo].[Note];"
		);
		let mut batch = RowBatch::new(4);
		batch.push(&[
			Value::Int(1),
			Value::Other("2026-01-31 13:45:00.000".into()),
			Value::Binary(vec![0xe6, 0x10]),
			Value::Float(0.1),
		]);
		batch.push(&[Value::Int(2), Value::Null, Value::Null, Value::Float(1e300)]);
		let mut inserts = Inserts::new(&table, false).expect("names");
		let mut out = String::new();
		inserts.add(&batch, &mut out);
		inserts.end(&mut out);
		assert_eq!(
			out,
			"SET IDENTITY_INSERT [dbo].[Note] ON;\nGO\nINSERT [dbo].[Note] ([Id], [At], [Place], [How]) VALUES\n\t(1, \
			 N'2026-01-31T13:45:00.000', 0xE610, 1e-1),\n\t(2, NULL, NULL, 1e300);\nGO\nSET IDENTITY_INSERT [dbo].[Note] \
			 OFF;\nGO\n"
		);
	}

	#[test]
	fn a_thousand_rows_at_a_time() {
		let mut table = table(vec![column("Id", "int")]);
		table.name = "T".into();
		let mut batch = RowBatch::new(1);
		for i in 0..2_500 {
			batch.push(&[Value::Int(i)]);
		}
		let written = |table: &TableDefinition| {
			let mut out = String::new();
			let mut inserts = Inserts::new(table, false).expect("names");
			inserts.add(&batch, &mut out);
			inserts.end(&mut out);
			out.matches("INSERT ").count()
		};
		assert_eq!(written(&table), 3);
		table.columns[0].type_name = "sql_variant".into();
		assert_eq!(written(&table), 2_500);
	}

	#[test]
	fn no_rows_no_statements() {
		let mut out = String::new();
		let mut inserts = Inserts::new(&notes(), true).expect("names");
		inserts.end(&mut out);
		assert_eq!(out, "");
	}
}
