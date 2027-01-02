//! Import Data: rows from a file go into a temporary table first, a batch at a time, where SQL Server converts them;
//! then one statement moves them all into the real one, or none.

use std::fmt::Write as _;

use ssmw_domain::metadata::TableColumn;
use ssmw_tsql::{QuoteError, quote_string, quote_text};

use crate::rows::written;
use crate::table::{q, two_part, type_sql};

/// The temporary table, which only the importing connection sees.
const STAGE: &str = "[#ssmw_import]";
/// Rows in one `VALUES` list, where the database has no `OPENJSON`: longer ones take SQL Server long to read.
pub const SHORT: usize = 250;

/// A column that gets values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
	pub name: String,
	/// `int`, `nvarchar`: decides how a text becomes one.
	pub type_name: String,
	/// The whole type, for a table that is made now.
	pub new_type: Option<String>,
	pub nullable: bool,
	pub identity: bool,
}

impl Target {
	/// A column of a table that is there; `None`: SQL Server fills it itself.
	pub fn of(column: &TableColumn) -> Option<Self> {
		(written(column) && column.encryption.is_none()).then(|| Self {
			name: column.name.clone(),
			type_name: column.type_name.clone(),
			new_type: None,
			nullable: column.nullable || column.default.is_some(),
			identity: column.identity.is_some(),
		})
	}

	/// A column of a table that is made for the file; `type_text` as people write it.
	///
	/// # Errors
	/// What is wrong with the type.
	pub fn made(name: &str, type_text: &str, nullable: bool) -> Result<Self, String> {
		let mut column = TableColumn::plain(name, "int");
		column.set_type(type_text, &[])?;
		if !written(&column) {
			return Err("SQL Server gives the values of this type itself.".to_owned());
		}
		Ok(Self {
			name: name.to_owned(),
			new_type: Some(type_sql(&column).map_err(|e| e.to_string())?),
			type_name: column.type_name,
			nullable,
			identity: false,
		})
	}
}

/// One import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
	pub schema: String,
	pub table: String,
	/// The table is made by the import.
	pub create: bool,
	/// The rows that are there go first.
	pub replace: bool,
	/// In the order of a row's values.
	pub columns: Vec<Target>,
	/// The database reads JSON (level 130 and later).
	pub json: bool,
}

/// `N'…'` of a JSON text: `["a",null]`.
fn json_text(out: &mut String, value: &str) {
	out.push('"');
	for c in value.chars() {
		match c {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			c if c < ' ' => {
				let _ = write!(out, "\\u{:04x}", u32::from(c));
			}
			c => out.push(c),
		}
	}
	out.push('"');
}

impl Import {
	/// What to look at before: `level` of the database.
	pub const LEVEL: &str =
		"SELECT CAST(compatibility_level AS int) AS level FROM sys.databases WHERE database_id = DB_ID();";

	/// Makes the temporary table. Its columns are those of the real one, so that a value that doesn't fit is refused
	/// before anything changes.
	///
	/// # Errors
	/// A name that can't be quoted.
	pub fn begin(&self) -> Result<String, QuoteError> {
		let mut out = format!("SET NOCOUNT ON;\nSET DATEFORMAT ymd;\nDROP TABLE IF EXISTS {STAGE};\n");
		if self.create {
			let _ = write!(out, "CREATE TABLE {STAGE} (\n\t[ssmw line] bigint NOT NULL");
			for c in &self.columns {
				// Else it would be that of tempdb, and `varchar` could lose letters on the way.
				let collation = match c.type_name.as_str() {
					"char" | "varchar" | "text" | "nchar" | "nvarchar" | "ntext" => " COLLATE DATABASE_DEFAULT",
					_ => "",
				};
				let _ = write!(
					out,
					",\n\t{} {}{collation} NULL",
					q(&c.name)?,
					c.new_type.as_deref().unwrap_or("nvarchar(max)")
				);
			}
			out.push_str("\n);\n");
			return Ok(out);
		}
		let from = two_part(&self.schema, &self.table)?;
		let mut columns = String::new();
		for c in &self.columns {
			let name = q(&c.name)?;
			// A temporary table can't have the real one's XML schemas.
			if c.type_name == "xml" {
				let _ = write!(columns, ", CAST(NULL AS xml) AS {name}");
			} else {
				let _ = write!(columns, ", {name}");
			}
		}
		// Of two selects together, the columns come without their identity.
		let _ = write!(
			out,
			"SELECT CAST(0 AS bigint) AS [ssmw line]{columns}\nINTO {STAGE}\nFROM {from}\nWHERE 1 = 0\nUNION ALL\nSELECT \
			 CAST(0 AS bigint){columns}\nFROM {from}\nWHERE 1 = 0;\n"
		);
		Ok(out)
	}

	/// A text in column `at` of the source as the type of `column`.
	fn converted(column: &Target, at: usize) -> String {
		let from = format!("s.c{at}");
		match column.type_name.to_ascii_lowercase().as_str() {
			"binary" | "varbinary" | "image" => {
				format!("CONVERT(varbinary(max), {from}, CASE WHEN {from} LIKE N'0x%' THEN 1 ELSE 2 END)")
			}
			"sql_variant" => format!("CONVERT(nvarchar(4000), {from})"),
			"hierarchyid" => format!("CONVERT(hierarchyid, CONVERT(nvarchar(4000), {from}))"),
			"geography" | "geometry" => format!("CONVERT({}, {from})", column.type_name.to_ascii_lowercase()),
			_ => from,
		}
	}

	/// Puts rows into the temporary table: all of them, or none.
	///
	/// # Errors
	/// A name that can't be quoted.
	pub fn batch(&self, rows: &[(u64, Vec<Option<String>>)]) -> Result<String, QuoteError> {
		let mut out = format!("INSERT {STAGE} ([ssmw line]");
		for c in &self.columns {
			let _ = write!(out, ", {}", q(&c.name)?);
		}
		out.push_str(")\nSELECT s.n");
		for (i, c) in self.columns.iter().enumerate() {
			let _ = write!(out, ", {}", Self::converted(c, i));
		}
		if self.json {
			let mut json = String::from("[");
			for (r, (line, values)) in rows.iter().enumerate() {
				if r > 0 {
					json.push(',');
				}
				let _ = write!(json, "[{line}");
				for i in 0..self.columns.len() {
					json.push(',');
					match values.get(i).and_then(Option::as_deref) {
						Some(value) => json_text(&mut json, value),
						None => json.push_str("null"),
					}
				}
				json.push(']');
			}
			json.push(']');
			let _ = write!(
				out,
				"\nFROM OPENJSON({}) WITH (\n\tn bigint '$[0]'",
				quote_string(&json)
			);
			for i in 0..self.columns.len() {
				let _ = write!(out, ",\n\tc{i} nvarchar(max) '$[{}]'", i + 1);
			}
			out.push_str("\n) AS s;\n");
			return Ok(out);
		}
		out.push_str("\nFROM (VALUES");
		for (r, (line, values)) in rows.iter().enumerate() {
			let _ = write!(out, "{}\n\t({line}", if r > 0 { "," } else { "" });
			for i in 0..self.columns.len() {
				match values.get(i).and_then(Option::as_deref) {
					Some(value) => {
						let _ = write!(out, ", {}", quote_text(value));
					}
					None => out.push_str(", CAST(NULL AS nvarchar(max))"),
				}
			}
			out.push(')');
		}
		out.push_str("\n) AS s (n");
		for i in 0..self.columns.len() {
			let _ = write!(out, ", c{i}");
		}
		out.push_str(");\n");
		Ok(out)
	}

	/// Moves everything into the real table, as one transaction, and says how many rows that were.
	///
	/// # Errors
	/// A name that can't be quoted.
	pub fn finish(&self) -> Result<String, QuoteError> {
		let table = two_part(&self.schema, &self.table)?;
		let mut out = String::from("SET NOCOUNT ON;\nSET XACT_ABORT ON;\nDECLARE @rows bigint;\nBEGIN TRANSACTION;\n");
		if self.create {
			let _ = write!(out, "CREATE TABLE {table} (");
			for (i, c) in self.columns.iter().enumerate() {
				let _ = write!(
					out,
					"{}\n\t{} {} {}",
					if i > 0 { "," } else { "" },
					q(&c.name)?,
					c.new_type.as_deref().unwrap_or("nvarchar(max)"),
					if c.nullable { "NULL" } else { "NOT NULL" }
				);
			}
			out.push_str("\n);\n");
		} else if self.replace {
			let _ = writeln!(out, "DELETE FROM {table};");
		}
		let identity = !self.create && self.columns.iter().any(|c| c.identity);
		if identity {
			let _ = writeln!(out, "SET IDENTITY_INSERT {table} ON;");
		}
		let names = self
			.columns
			.iter()
			.map(|c| q(&c.name))
			.collect::<Result<Vec<_>, _>>()?
			.join(", ");
		let _ = writeln!(
			out,
			"INSERT {table} ({names})\nSELECT {names}\nFROM {STAGE}\nORDER BY [ssmw line];\nSET @rows = ROWCOUNT_BIG();"
		);
		if identity {
			let _ = writeln!(out, "SET IDENTITY_INSERT {table} OFF;");
		}
		let _ = write!(
			out,
			"COMMIT TRANSACTION;\nDROP TABLE {STAGE};\nSELECT @rows AS imported;\n"
		);
		Ok(out)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn target(name: &str, type_name: &str) -> Target {
		Target {
			name: name.into(),
			type_name: type_name.into(),
			new_type: None,
			nullable: true,
			identity: false,
		}
	}

	fn import() -> Import {
		Import {
			schema: "dbo".into(),
			table: "It's]".into(),
			create: false,
			replace: true,
			columns: vec![
				Target {
					identity: true,
					..target("Id", "int")
				},
				target("Note", "nvarchar"),
				target("Bytes", "varbinary"),
			],
			json: true,
		}
	}

	#[test]
	fn into_a_table_that_is_there() {
		let i = import();
		let rows = [
			(2, vec![Some("1".into()), Some("O'Brien \"x\"\n\\".into()), None]),
			(3, vec![Some("2".into())]),
		];
		insta::assert_snapshot!(format!(
			"{}\n{}\n{}\n{}",
			i.begin().expect("names"),
			i.batch(&rows).expect("names"),
			Import {
				json: false,
				..i.clone()
			}
			.batch(&rows)
			.expect("names"),
			i.finish().expect("names")
		));
	}

	#[test]
	fn types_of_new_columns() {
		let new_type = |text: &str| Target::made("a", text, true).map(|t| t.new_type.expect("a type"));
		assert_eq!(new_type(" NVARCHAR( max ) "), Ok("nvarchar(max)".into()));
		assert_eq!(new_type("[datetime2](3)"), Ok("datetime2(3)".into()));
		for wrong in ["int); DROP TABLE x; --", "rowversion", "", "numbers"] {
			assert!(new_type(wrong).is_err(), "{wrong}");
		}
	}

	#[test]
	fn into_a_new_one() {
		let i = Import {
			create: true,
			replace: false,
			columns: vec![
				Target::made("Price", "decimal(18,2)", false).expect("a type"),
				Target::made("Note", "nvarchar(50)", true).expect("a type"),
			],
			..import()
		};
		insta::assert_snapshot!(format!("{}\n{}", i.begin().expect("names"), i.finish().expect("names")));
	}
}
