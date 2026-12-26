//! Edit Top N Rows: the pending changes as one script — a transaction where every UPDATE and DELETE must find exactly
//! one row by its key and its values as read (optimistic concurrency, like SSMS: the rowversion when there is one,
//! else every comparable original value it touches), or everything rolls back.

use std::fmt::Write as _;

use ssmw_domain::edit::{EditColumn, EditTable, LiteralKind, RowEdit};
use ssmw_tsql::{QuoteError, comment_text, quote_ident};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
	/// No usable key, or the table is read-only here.
	NoKey,
	ReadOnly(String),
	NotNull(String),
	/// A value that isn't a valid literal for its column.
	Value {
		column: String,
		value: String,
	},
	Name(QuoteError),
}

impl std::fmt::Display for EditError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::NoKey => f.write_str("rows of this table can't be addressed here"),
			Self::ReadOnly(c) => write!(f, "{c} can't be edited here"),
			Self::NotNull(c) => write!(f, "{c} doesn't allow NULL"),
			Self::Value { column, value } => write!(f, "“{value}” isn't a valid value for {column}"),
			Self::Name(e) => write!(f, "{e:?}"),
		}
	}
}

impl From<QuoteError> for EditError {
	fn from(e: QuoteError) -> Self {
		Self::Name(e)
	}
}

fn number(text: &str, decimals: bool, exponent: bool) -> bool {
	let t = text.strip_prefix(['-', '+']).unwrap_or(text);
	let (mantissa, exp) = match t.split_once(['e', 'E']) {
		Some((m, e)) if exponent => (m, Some(e)),
		Some(_) => return false,
		None => (t, None),
	};
	let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
	let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
	!mantissa.is_empty()
		&& mantissa != "."
		&& digits(whole)
		&& digits(fraction)
		&& (decimals || !mantissa.contains('.'))
		&& exp.is_none_or(|e| {
			let e = e.strip_prefix(['-', '+']).unwrap_or(e);
			!e.is_empty() && digits(e)
		})
}

/// `N'…'`, with carriage returns and line feeds outside the literal (`N'a' + NCHAR(13) + NCHAR(10) + N'b'`), so a query
/// window that normalizes line endings can't change the value.
fn unicode(text: &str) -> String {
	let mut parts = Vec::new();
	let mut current = String::new();
	for c in text.chars() {
		match c {
			'\r' | '\n' => {
				if !current.is_empty() {
					parts.push(format!("N'{}'", current.replace('\'', "''")));
					current.clear();
				}
				parts.push(format!("NCHAR({})", u32::from(c)));
			}
			c => current.push(c),
		}
	}
	if !current.is_empty() || parts.is_empty() {
		parts.push(format!("N'{}'", current.replace('\'', "''")));
	}
	parts.join(" + ")
}

/// A collation name as written in `COLLATE …` (letters, digits, underscores only).
fn collation(column: &EditColumn) -> Option<&str> {
	column
		.collation
		.as_deref()
		.filter(|c| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
}

/// Where a literal goes: a value to store, or the original to compare with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
	Store,
	Compare,
}

fn literal_for(column: &EditColumn, value: Option<&str>, purpose: Use) -> Result<String, EditError> {
	let Some(text) = value else {
		return if column.nullable || purpose == Use::Compare {
			Ok("NULL".into())
		} else {
			Err(EditError::NotNull(column.name.clone()))
		};
	};
	let kind = column
		.literal_kind()
		.ok_or_else(|| EditError::ReadOnly(column.name.clone()))?;
	let bad = || EditError::Value {
		column: column.name.clone(),
		value: text.to_owned(),
	};
	let t = text.trim();
	Ok(match kind {
		LiteralKind::Integer if number(t, false, false) => t.to_owned(),
		LiteralKind::Decimal if number(t, true, false) => t.to_owned(),
		LiteralKind::Float if number(t, true, true) => t.to_owned(),
		LiteralKind::Bit => match t.to_ascii_lowercase().as_str() {
			"1" | "true" => "1".to_owned(),
			"0" | "false" => "0".to_owned(),
			_ => return Err(bad()),
		},
		// Stored: the column converts N'…' with its own code page. Compared: in the column's collation, else a value
		// converted through the database's code page could match another row.
		LiteralKind::Ansi => match (purpose, collation(column)) {
			(Use::Compare, Some(coll)) => {
				let target = if column.base_type == "text" || column.max_length == -1 {
					"varchar(max)"
				} else {
					"varchar(8000)"
				};
				format!("CAST({} COLLATE {coll} AS {target})", unicode(text))
			}
			_ => unicode(text),
		},
		LiteralKind::Unicode => unicode(text),
		LiteralKind::DateTime => format!("CAST(CAST({} AS datetime2(7)) AS {})", unicode(t), column.base_type),
		LiteralKind::Guid => {
			let groups: Vec<&str> = t.split('-').collect();
			let ok = groups.len() == 5
				&& groups
					.iter()
					.zip([8, 4, 4, 4, 12])
					.all(|(g, n)| g.len() == n && g.chars().all(|c| c.is_ascii_hexdigit()));
			if !ok {
				return Err(bad());
			}
			format!("'{t}'")
		}
		LiteralKind::Binary => {
			let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).ok_or_else(bad)?;
			if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
				return Err(bad());
			}
			format!("0x{hex}")
		}
		_ => return Err(bad()),
	})
}

/// A value as a T-SQL literal to store in its column (`None`: NULL).
pub fn literal(column: &EditColumn, value: Option<&str>) -> Result<String, EditError> {
	literal_for(column, value, Use::Store)
}

/// `[c] = <original>` or `[c] IS NULL`.
fn equals(column: &EditColumn, original: Option<&str>) -> Result<String, EditError> {
	let name = quote_ident(&column.name)?;
	Ok(match original {
		None => format!("{name} IS NULL"),
		Some(_) => format!("{name} = {}", literal_for(column, original, Use::Compare)?),
	})
}

/// The WHERE of an UPDATE / DELETE: the key, then what proves the row unchanged — the rowversion if the table has one,
/// else the original values of `compared` (comparable, not opaque).
fn predicate(
	table: &EditTable,
	original: &[Option<String>],
	compared: impl Iterator<Item = usize>,
	opaque: &[usize],
) -> Result<String, EditError> {
	if !table.addressable() {
		return Err(EditError::NoKey);
	}
	let value = |i: usize| original.get(i).cloned().flatten();
	let mut keys: Vec<(usize, &EditColumn)> = table.columns.iter().enumerate().filter(|(_, c)| c.in_key()).collect();
	keys.sort_by_key(|(_, c)| c.key_ordinal);
	let mut parts = Vec::new();
	for (i, c) in keys {
		let v = value(i).ok_or_else(|| EditError::NotNull(c.name.clone()))?;
		parts.push(equals(c, Some(&v))?);
	}
	if let Some((i, rv)) = table.columns.iter().enumerate().find(|(_, c)| c.is_rowversion()) {
		parts.push(equals(rv, value(i).as_deref())?);
	} else {
		for i in compared {
			let Some(c) = table.columns.get(i) else { continue };
			if c.in_key() || !c.comparable() || opaque.contains(&i) {
				continue;
			}
			parts.push(equals(c, value(i).as_deref())?);
		}
	}
	Ok(parts.join(" AND "))
}

fn editable(table: &EditTable, index: usize) -> Result<&EditColumn, EditError> {
	let column = table
		.columns
		.get(index)
		.ok_or_else(|| EditError::ReadOnly(format!("column {index}")))?;
	if column.editable() {
		Ok(column)
	} else {
		Err(EditError::ReadOnly(column.name.clone()))
	}
}

/// The script for `edits` on `schema.table` (`database`: `USE` it first; `None` on Azure SQL Database).
pub fn edit_script(
	database: Option<&str>,
	schema: &str,
	table_name: &str,
	table: &EditTable,
	edits: &[RowEdit],
) -> Result<String, EditError> {
	if !table.addressable() {
		return Err(EditError::NoKey);
	}
	let target = format!("{}.{}", quote_ident(schema)?, quote_ident(table_name)?);
	// Memory-optimized tables take DML in an explicit transaction only under snapshot isolation.
	let dml_target = if table.memory_optimized {
		format!("{target} WITH (SNAPSHOT)")
	} else {
		target.clone()
	};
	let mut out = String::new();
	if let Some(db) = database {
		let _ = write!(out, "USE {};\nGO\n", quote_ident(db)?);
	}
	let _ = writeln!(
		out,
		"-- {} change{} to {}: all or nothing.",
		edits.len(),
		if edits.len() == 1 { "" } else { "s" },
		comment_text(&target)
	);
	// The window's settings must not change the meaning: no implicit or open transaction, no silent truncation.
	out.push_str(
		"SET IMPLICIT_TRANSACTIONS OFF;\nSET ANSI_WARNINGS ON;\nSET ARITHABORT ON;\nSET XACT_ABORT ON;\n\
		 IF @@TRANCOUNT > 0\n\tTHROW 50002, N'Commit or roll back the open transaction first.', 1;\nBEGIN TRANSACTION;\n",
	);
	let check = "IF @@ROWCOUNT <> 1\n\tTHROW 50001, N'A row was changed or deleted by someone else since it was read: nothing was \
	             saved. Refresh and edit again.', 1;\n";
	for edit in edits {
		match edit {
			RowEdit::Update {
				original,
				changes,
				opaque,
			} => {
				if changes.is_empty() {
					continue;
				}
				let sets = changes
					.iter()
					.map(|(i, v)| {
						let c = editable(table, *i)?;
						Ok(format!("{} = {}", quote_ident(&c.name)?, literal(c, v.as_deref())?))
					})
					.collect::<Result<Vec<_>, EditError>>()?;
				let compared: Vec<usize> = if table.compare_all {
					(0..table.columns.len()).collect()
				} else {
					changes.iter().map(|(i, _)| *i).collect()
				};
				let predicate = predicate(table, original, compared.into_iter(), opaque)?;
				let _ = writeln!(out, "UPDATE {dml_target} SET {} WHERE {predicate};", sets.join(", "));
				out.push_str(check);
			}
			RowEdit::Insert { values } => {
				if values.is_empty() {
					let _ = writeln!(out, "INSERT INTO {dml_target} DEFAULT VALUES;");
					continue;
				}
				let (mut names, mut literals) = (Vec::new(), Vec::new());
				for (i, v) in values {
					let c = editable(table, *i)?;
					names.push(quote_ident(&c.name)?);
					literals.push(literal(c, v.as_deref())?);
				}
				let _ = writeln!(
					out,
					"INSERT INTO {dml_target} ({}) VALUES ({});",
					names.join(", "),
					literals.join(", ")
				);
			}
			RowEdit::Delete { original, opaque } => {
				let predicate = predicate(table, original, 0..table.columns.len(), opaque)?;
				let _ = writeln!(out, "DELETE FROM {dml_target} WHERE {predicate};");
				out.push_str(check);
			}
		}
	}
	out.push_str("COMMIT TRANSACTION;\nSET XACT_ABORT OFF;\nGO\n");
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn column(name: &str, base: &str, nullable: bool, key: i32) -> EditColumn {
		EditColumn {
			name: name.into(),
			base_type: base.into(),
			type_name: base.into(),
			nullable,
			key_ordinal: key,
			..EditColumn::default()
		}
	}

	fn table() -> EditTable {
		EditTable {
			key: Some("PK_T".into()),
			columns: vec![
				EditColumn {
					identity: true,
					..column("Id", "int", false, 1)
				},
				column("Name", "nvarchar", true, 0),
				column("Created", "datetime", false, 0),
				column("Active", "bit", false, 0),
				column("Price", "decimal", true, 0),
			],
			..EditTable::default()
		}
	}

	#[test]
	fn literals_per_type() {
		let t = table();
		let lit = |c: &EditColumn, v: Option<&str>| literal(c, v).expect("literal");
		assert_eq!(lit(&t.columns[1], Some("O'Neil")), "N'O''Neil'");
		assert_eq!(
			lit(&t.columns[1], Some("a\r\nb")),
			"N'a' + NCHAR(13) + NCHAR(10) + N'b'"
		);
		assert_eq!(lit(&t.columns[1], None), "NULL");
		assert_eq!(
			lit(&t.columns[2], Some("2024-01-31T13:45:00")),
			"CAST(CAST(N'2024-01-31T13:45:00' AS datetime2(7)) AS datetime)"
		);
		assert_eq!(lit(&t.columns[3], Some("True")), "1");
		assert_eq!(lit(&t.columns[4], Some("-12.50")), "-12.50");
		assert!(literal(&t.columns[4], Some("1; DROP TABLE x")).is_err());
		assert!(literal(&t.columns[0], Some("1e5")).is_err());
		assert_eq!(literal(&t.columns[2], None), Err(EditError::NotNull("Created".into())));
		assert_eq!(lit(&column("F", "float", false, 0), Some("1.5E-3")), "1.5E-3");
		let guid = column("G", "uniqueidentifier", false, 0);
		assert!(literal(&guid, Some("6f9619ff-8b86-d011-b42d-00c04fc964ff")).is_ok());
		assert!(literal(&guid, Some("6f9619ff'")).is_err());
		let bin = column("B", "varbinary", false, 0);
		assert_eq!(lit(&bin, Some("0xDEad")), "0xDEad");
		assert!(literal(&bin, Some("0x12'")).is_err());
		assert!(!column("V", "sql_variant", true, 0).editable());
		// A varchar is stored as N'…' (its own code page converts it) and compared in its collation.
		let greek = EditColumn {
			collation: Some("Greek_CI_AS".into()),
			..column("K", "varchar", false, 1)
		};
		assert_eq!(lit(&greek, Some("aΩ")), "N'aΩ'");
		assert_eq!(
			literal_for(&greek, Some("aΩ"), Use::Compare).expect("compare"),
			"CAST(N'aΩ' COLLATE Greek_CI_AS AS varchar(8000))"
		);
	}

	#[test]
	fn a_name_cannot_leave_the_comment() {
		let t = table();
		let edit = RowEdit::Insert {
			values: vec![(1, Some("x".into()))],
		};
		let script = edit_script(None, "dbo", "x\r\nSELECT 'INJECTED';--\nGO\n", &t, &[edit]).expect("script");
		// The comment keeps the whole name on its line; in the statement the line breaks stay inside [ ] (part of the
		// name, which the batch splitter and SQL Server both read as one identifier).
		assert!(
			script
				.lines()
				.next()
				.is_some_and(|l| l.contains("INJECTED") && l.ends_with("all or nothing.")),
			"{script}"
		);
		let batches = ssmw_tsql::split_batches(&script, &ssmw_tsql::SplitOptions::default()).expect("batches");
		assert_eq!(batches.len(), 1, "{script}");
	}

	#[test]
	fn script_is_one_checked_transaction() {
		let t = table();
		let row = vec![
			Some("7".into()),
			Some("a".into()),
			Some("2024-01-01 00:00:00.000".into()),
			Some("True".into()),
			None,
		];
		let edits = vec![
			RowEdit::Update {
				original: row.clone(),
				changes: vec![(1, Some("b".into())), (4, Some("3.5".into()))],
				opaque: vec![],
			},
			RowEdit::Insert {
				values: vec![(1, None), (2, Some("2024-02-01".into())), (3, Some("0".into()))],
			},
			RowEdit::Delete {
				original: row,
				opaque: vec![2],
			},
		];
		let script = edit_script(Some("Shop"), "sales", "Item", &t, &edits).expect("script");
		insta::assert_snapshot!("edit_update_insert_delete", script);
		assert!(
			script.starts_with("USE [Shop];\nGO\n-- 3 changes to [sales].[Item]: all or nothing.\n"),
			"{script}"
		);
		assert!(script.contains("IF @@TRANCOUNT > 0"), "{script}");
		// The update proves the values it changes are still as read.
		assert!(
			script.contains(
				"UPDATE [sales].[Item] SET [Name] = N'b', [Price] = 3.5 WHERE [Id] = 7 AND [Name] = N'a' AND [Price] IS NULL;"
			),
			"{script}"
		);
		// A NULL the user set is inserted as NULL, not left to the default.
		assert!(
			script.contains(
				"INSERT INTO [sales].[Item] ([Name], [Created], [Active]) VALUES (NULL, CAST(CAST(N'2024-02-01' AS datetime2(7)) AS datetime), 0);"
			),
			"{script}"
		);
		// The delete compares every comparable column but the opaque one.
		assert!(
			script
				.contains("DELETE FROM [sales].[Item] WHERE [Id] = 7 AND [Name] = N'a' AND [Active] = 1 AND [Price] IS NULL;"),
			"{script}"
		);
		assert!(script.ends_with("COMMIT TRANSACTION;\nSET XACT_ABORT OFF;\nGO\n"));
		let update = |original| RowEdit::Update {
			original,
			changes: vec![(1, Some("x".into()))],
			opaque: vec![],
		};
		assert_eq!(
			edit_script(None, "s", "t", &t, &[update(vec![])]),
			Err(EditError::NotNull("Id".into())),
			"no key value"
		);
		let mut no_key = t.clone();
		no_key.key = None;
		assert_eq!(
			edit_script(None, "s", "t", &no_key, &[update(vec![])]),
			Err(EditError::NoKey)
		);
	}

	#[test]
	fn rowversion_alone_proves_the_row_unchanged() {
		let mut t = table();
		t.columns.push(column("RV", "timestamp", false, 0));
		t.memory_optimized = true;
		let row = vec![
			Some("7".into()),
			Some("a".into()),
			None,
			None,
			None,
			Some("0x00000000000007D1".into()),
		];
		let script = edit_script(
			None,
			"dbo",
			"T",
			&t,
			&[RowEdit::Delete {
				original: row,
				opaque: vec![],
			}],
		)
		.expect("script");
		assert!(
			script.contains("DELETE FROM [dbo].[T] WITH (SNAPSHOT) WHERE [Id] = 7 AND [RV] = 0x00000000000007D1;"),
			"{script}"
		);
	}
}
