//! The rows of a table in two databases: which only one has, which differ, and the statements that make the right table's
//! rows like the left one's. Rows belong together by a key both tables have.
//!
//! The rows of the left table are kept as short numbers and thrown away when the right one has them too; what differs is
//! read once more for the script.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};

use ssmw_domain::design::same_name;
use ssmw_domain::metadata::{TableColumn, TableDefinition, TableIndex};
use ssmw_domain::query::RowBatch;
use ssmw_tsql::QuoteError;

use crate::compare::Found;
use crate::maintenance::use_database;
use crate::rows::{Inserts, no_rows, select_rows, value, written};
use crate::table::{q, two_part};

/// Rows of one table that a page can compare.
pub const MOST_ROWS: usize = 1_000_000;
/// Between the values of a key; one inside a literal is part of the value.
const BETWEEN: char = '\u{1f}';
/// Rows in one statement.
const TOGETHER: usize = 500;

/// Two tables whose rows can be compared: both with the same columns in the same order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
	pub left: TableDefinition,
	pub right: TableDefinition,
	/// Places of the key's columns.
	pub key: Vec<usize>,
	/// Columns that aren't looked at: only one table has them, or SQL Server fills them.
	pub skipped: Vec<String>,
}

/// The columns of a key whose every row is another one.
fn keys(t: &TableDefinition) -> impl Iterator<Item = BTreeSet<String>> {
	let column = |name: &str| t.columns.iter().find(|c| same_name(&c.name, name));
	let good = move |i: &&TableIndex| {
		(i.primary_key || i.unique)
			&& i.filter.is_none()
			&& !i.disabled
			&& !i.keys.is_empty()
			&& i
				.keys
				.iter()
				.all(|(n, _)| column(n).is_some_and(|c| !c.nullable && written(c)))
	};
	let mut found: Vec<&TableIndex> = t.indexes.iter().filter(good).collect();
	found.sort_by_key(|i| !i.primary_key);
	found
		.into_iter()
		.map(|i| i.keys.iter().map(|(n, _)| n.to_lowercase()).collect())
}

/// The values of a key: each is a number or a literal, in which a quote stands twice.
fn values(key: &str) -> impl Iterator<Item = &str> {
	let mut inside = false;
	key.split(move |c: char| {
		inside ^= c == '\'';
		c == BETWEEN && !inside
	})
}

impl Pair {
	/// # Errors
	/// Why their rows can't be compared.
	pub fn new(left: &TableDefinition, right: &TableDefinition) -> Result<Self, &'static str> {
		if let Some(why) = no_rows(left).or_else(|| no_rows(right)) {
			return Err(why);
		}
		let on_right: Vec<BTreeSet<String>> = keys(right).collect();
		let Some(key) = keys(left).find(|k| on_right.contains(k)) else {
			return Err("the two tables have no primary key or unique index of the same columns");
		};
		let in_key = |name: &str| key.contains(&name.to_lowercase());
		// The number a row got in one database says nothing about the other.
		let counts = |c: &TableColumn| written(c) && (in_key(&c.name) || c.identity.is_none());
		let mut both = (Vec::new(), Vec::new());
		for c in right.columns.iter().filter(|c| counts(c)) {
			if let Some(l) = left.columns.iter().find(|l| same_name(&l.name, &c.name) && counts(l)) {
				both.0.push(l.clone());
				both.1.push(c.clone());
			}
		}
		let mut skipped: Vec<String> = Vec::new();
		for c in left.columns.iter().chain(&right.columns) {
			let used = both.1.iter().any(|b| same_name(&b.name, &c.name));
			if !used && !skipped.iter().any(|s| same_name(s, &c.name)) {
				skipped.push(c.name.clone());
			}
		}
		let key = (0..both.1.len()).filter(|i| in_key(&both.1[*i].name)).collect();
		let with = |t: &TableDefinition, columns| TableDefinition { columns, ..t.clone() };
		Ok(Self {
			left: with(left, both.0),
			right: with(right, both.1),
			key,
			skipped,
		})
	}

	/// A row's key as T-SQL has it.
	fn key_of(&self, batch: &RowBatch, row: usize) -> Box<str> {
		let mut out = String::new();
		for (n, at) in self.key.iter().enumerate() {
			if n > 0 {
				out.push(BETWEEN);
			}
			value(batch.cell(row, *at), &self.right.columns[*at].type_name, &mut out);
		}
		out.into_boxed_str()
	}

	/// `[A] = 1 AND [B] = N'x'`.
	fn is_row(&self, table: &TableDefinition, key: &str, out: &mut String) -> Result<(), QuoteError> {
		for (n, (at, value)) in self.key.iter().zip(values(key)).enumerate() {
			if n > 0 {
				out.push_str(" AND ");
			}
			let column = &table.columns[*at];
			// A column of one-byte text beside an N'…' can't be looked up in its index.
			let plain = matches!(column.type_name.as_str(), "char" | "varchar") && value.is_ascii();
			let value = value.strip_prefix('N').filter(|_| plain).unwrap_or(value);
			let _ = write!(out, "{} = {value}", q(&column.name)?);
		}
		Ok(())
	}

	fn hash(&self, batch: &RowBatch, row: usize) -> u64 {
		let mut hasher = DefaultHasher::new();
		let mut text = String::new();
		for (at, c) in self.right.columns.iter().enumerate() {
			text.clear();
			value(batch.cell(row, at), &c.type_name, &mut text);
			text.hash(&mut hasher);
		}
		hasher.finish()
	}
}

/// The rows of two tables, compared while they are read: first all of the left one, then those of the right one.
#[derive(Debug, Clone)]
pub struct Rows {
	pub pair: Pair,
	left: HashMap<Box<str>, u64>,
	different: HashSet<Box<str>>,
	only_right: HashSet<Box<str>>,
	pub same: u64,
}

impl Rows {
	pub fn new(pair: Pair) -> Self {
		Self {
			pair,
			left: HashMap::new(),
			different: HashSet::new(),
			only_right: HashSet::new(),
			same: 0,
		}
	}

	/// `false`: the table has more rows than a page can compare.
	pub fn add_left(&mut self, batch: &RowBatch) -> bool {
		for row in 0..batch.len() {
			let key = self.pair.key_of(batch, row);
			let hash = self.pair.hash(batch, row);
			self.left.insert(key, hash);
		}
		self.left.len() <= MOST_ROWS
	}

	/// `false`: the same.
	pub fn add_right(&mut self, batch: &RowBatch) -> bool {
		for row in 0..batch.len() {
			let key = self.pair.key_of(batch, row);
			match self.left.remove(&key) {
				Some(hash) if hash == self.pair.hash(batch, row) => self.same += 1,
				Some(_) => {
					self.different.insert(key);
				}
				None => {
					self.only_right.insert(key);
				}
			}
		}
		self.only_right.len() <= MOST_ROWS
	}

	/// Different, only left, only right.
	pub fn counts(&self) -> (usize, usize, usize) {
		(self.different.len(), self.left.len(), self.only_right.len())
	}

	pub fn are_same(&self) -> bool {
		self.counts() == (0, 0, 0)
	}

	/// What a row that is read again is.
	pub fn found(&self, batch: &RowBatch, row: usize) -> Found {
		let key = self.pair.key_of(batch, row);
		if self.different.contains(&key) {
			Found::Different
		} else if self.left.contains_key(&key) {
			Found::OnlyLeft
		} else if self.only_right.contains(&key) {
			Found::OnlyRight
		} else {
			Found::Same
		}
	}

	/// Its key, to find the row of the other table that belongs to it.
	pub fn key(&self, batch: &RowBatch, row: usize) -> String {
		self.pair.key_of(batch, row).into()
	}

	/// The first differences: what each is, with its key.
	pub fn first(&self, most: usize) -> Vec<(Found, String)> {
		let some = |found: Found, keys: &mut dyn Iterator<Item = &Box<str>>| {
			let mut keys: Vec<&str> = keys.map(AsRef::as_ref).collect();
			keys.sort_unstable();
			keys.truncate(most);
			keys.into_iter().map(|k| (found, k.to_owned())).collect::<Vec<_>>()
		};
		let mut out = some(Found::Different, &mut self.different.iter());
		out.extend(some(Found::OnlyLeft, &mut self.left.keys()));
		out.extend(some(Found::OnlyRight, &mut self.only_right.iter()));
		out.truncate(most);
		out
	}

	/// Reads the rows with these keys, of the left table or of the right one.
	///
	/// # Errors
	/// A name that can't be quoted.
	pub fn select(&self, left: bool, keys: &[&str]) -> Result<String, QuoteError> {
		let table = if left { &self.pair.left } else { &self.pair.right };
		let mut out = select_rows(table)?;
		out.truncate(out.trim_end_matches(';').len());
		for (n, key) in keys.iter().enumerate() {
			out.push_str(if n == 0 { "\nWHERE (" } else { "\n\tOR (" });
			self.pair.is_row(table, key, &mut out)?;
			out.push(')');
		}
		out.push(';');
		Ok(out)
	}
}

/// The statements for one table, written while its left rows are read again.
#[derive(Debug, Clone)]
pub struct Changes {
	table: String,
	inserts: Inserts,
	pub insert: String,
	pub update: String,
	/// In the update's batch.
	open: usize,
}

impl Changes {
	/// # Errors
	/// A name that can't be quoted.
	pub fn new(rows: &Rows) -> Result<Self, QuoteError> {
		let right = &rows.pair.right;
		Ok(Self {
			table: two_part(&right.schema, &right.name)?,
			inserts: Inserts::new(right, false)?.ending(NEXT),
			insert: String::new(),
			update: String::new(),
			open: 0,
		})
	}

	/// The rows that only the right table has go away.
	///
	/// # Errors
	/// A name that can't be quoted.
	pub fn deletes(&self, rows: &Rows) -> Result<String, QuoteError> {
		let mut keys: Vec<&str> = rows.only_right.iter().map(AsRef::as_ref).collect();
		keys.sort_unstable();
		let mut out = String::new();
		for some in keys.chunks(TOGETHER) {
			for key in some {
				let _ = write!(out, "DELETE {} WHERE ", self.table);
				rows.pair.is_row(&rows.pair.right, key, &mut out)?;
				out.push_str(";\n");
			}
			out.push_str(NEXT);
		}
		Ok(out)
	}

	/// Rows of the left table; those that are the same are passed over.
	///
	/// # Errors
	/// A name that can't be quoted.
	pub fn add(&mut self, rows: &Rows, batch: &RowBatch) -> Result<(), QuoteError> {
		for row in 0..batch.len() {
			match rows.found(batch, row) {
				Found::OnlyLeft => self.inserts.row(batch, row, &mut self.insert),
				Found::Different => {
					let _ = write!(self.update, "UPDATE {} SET ", self.table);
					let mut first = true;
					for (at, c) in rows.pair.right.columns.iter().enumerate() {
						if rows.pair.key.contains(&at) {
							continue;
						}
						let _ = write!(self.update, "{}{} = ", if first { "" } else { ", " }, q(&c.name)?);
						value(batch.cell(row, at), &c.type_name, &mut self.update);
						first = false;
					}
					self.update.push_str(" WHERE ");
					rows
						.pair
						.is_row(&rows.pair.right, &rows.pair.key_of(batch, row), &mut self.update)?;
					self.update.push_str(";\n");
					self.open += 1;
					if self.open == TOGETHER {
						self.update.push_str(NEXT);
						self.open = 0;
					}
				}
				_ => {}
			}
		}
		Ok(())
	}

	pub fn end(&mut self) {
		self.inserts.end(&mut self.insert);
		if self.open > 0 {
			self.update.push_str(NEXT);
			self.open = 0;
		}
	}
}

/// Ends a batch. When something failed, everything was undone: then the rest mustn't run.
const NEXT: &str = "GO\nIF @@TRANCOUNT = 0 SET NOEXEC ON;\nGO\n";

/// How a script of rows begins: all of it happens, or nothing.
pub fn begin(database: &str) -> String {
	let mut out = use_database(database).unwrap_or_default();
	out.push_str("SET XACT_ABORT ON;\nGO\nBEGIN TRANSACTION;\nGO\n");
	out
}

pub fn end() -> &'static str {
	"IF @@TRANCOUNT > 0 COMMIT TRANSACTION;\nGO\nSET NOEXEC OFF;\nGO\n"
}

/// The order in which the tables get rows: what others point at first. Rows go away the other way round.
pub fn in_order(tables: &[TableDefinition]) -> Vec<usize> {
	let ordered = crate::whole::by_keys(tables);
	let place = |t: &TableDefinition| tables.iter().position(|o| (&o.schema, &o.name) == (&t.schema, &t.name));
	ordered.iter().filter_map(place).collect()
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::{IndexKind, Storage};
	use ssmw_domain::query::Value;

	use super::*;

	fn table(columns: &[(&str, &str)], key: &[&str]) -> TableDefinition {
		let mut t = TableDefinition::new_in("dbo");
		t.name = "T".into();
		t.columns = columns.iter().map(|(n, ty)| TableColumn::plain(n, ty)).collect();
		for c in &mut t.columns {
			c.nullable = !key.contains(&c.name.as_str());
		}
		let mut index = TableIndex::new("PK_T", IndexKind::Clustered, key, Storage::default());
		(index.primary_key, index.unique) = (true, true);
		t.indexes = vec![index];
		t
	}

	fn batch(rows: &[(i64, &str, Option<&str>)]) -> RowBatch {
		let mut out = RowBatch::new(3);
		for (id, part, name) in rows {
			let name = name.map_or(Value::Null, |n| Value::Text(n.into()));
			out.push(&[Value::Int(*id), Value::Text((*part).into()), name]);
		}
		out
	}

	#[test]
	fn rows_of_two_tables() {
		let left = table(
			&[
				("Id", "int"),
				("Part", "nvarchar(5)"),
				("Name", "nvarchar(50)"),
				("New", "int"),
			],
			&["Id", "Part"],
		);
		let mut right = table(
			&[
				("id", "int"),
				("part", "nvarchar(5)"),
				("name", "nvarchar(50)"),
				("Ver", "rowversion"),
			],
			&["part", "id"],
		);
		right.columns[3].nullable = false;
		let pair = Pair::new(&left, &right).expect("a key");
		assert_eq!(
			(pair.key.as_slice(), pair.skipped.join(" ")),
			(&[0, 1][..], "New Ver".to_owned())
		);
		let one = batch(&[
			(1, "a", Some("same")),
			(1, "b", Some("O'Brien")),
			(2, "a", None),
			(3, "'", Some("new")),
		]);
		let two = batch(&[
			(1, "a", Some("same")),
			(1, "b", Some("old")),
			(2, "a", Some("")),
			(9, "x'y", Some("gone")),
		]);
		let mut rows = Rows::new(pair);
		assert!(rows.add_left(&one) && rows.add_right(&two));
		assert_eq!((rows.same, rows.counts()), (1, (2, 1, 1)));
		assert_eq!(rows.found(&one, 1), Found::Different);
		assert_eq!(rows.found(&two, 3), Found::OnlyRight);
		assert_eq!(
			rows.first(3).iter().map(|(f, _)| *f).collect::<Vec<_>>(),
			[Found::Different, Found::Different, Found::OnlyLeft]
		);
		let keys = rows.first(9);
		assert_eq!(
			rows.select(false, &[&keys[0].1, &keys[3].1]).expect("names"),
			"SELECT [id], [part], [name] FROM [dbo].[T]\nWHERE ([id] = 1 AND [part] = N'b')\n\tOR ([id] = 9 AND [part] = \
			 N'x''y');"
		);
		let mut changes = Changes::new(&rows).expect("names");
		changes.add(&rows, &one).expect("names");
		changes.end();
		insta::assert_snapshot!(format!(
			"{}{}{}{}{}",
			begin("Live"),
			changes.deletes(&rows).expect("names"),
			changes.update,
			changes.insert,
			end()
		));
	}

	#[test]
	fn tables_without_a_common_key_are_named() {
		let left = table(&[("Id", "int"), ("Code", "int")], &["Id"]);
		let mut right = table(&[("Id", "int"), ("Code", "int")], &["Code"]);
		assert!(Pair::new(&left, &right).is_err());
		// A unique index does, too; one with a filter doesn't.
		right.columns[0].nullable = false;
		let mut index = TableIndex::new("UX", IndexKind::Nonclustered, &["Id"], Storage::default());
		index.unique = true;
		right.indexes.push(index);
		assert!(Pair::new(&left, &right).is_ok());
		right.indexes[1].filter = Some("([Id]>(5))".into());
		assert!(Pair::new(&left, &right).is_err());
	}

	#[test]
	fn a_key_can_have_every_sign() {
		assert_eq!(
			values("1\u{1f}N'it''s \u{1f} 2'\u{1f}N''").collect::<Vec<_>>(),
			["1", "N'it''s \u{1f} 2'", "N''"]
		);
	}

	#[test]
	fn an_identity_outside_the_key_is_passed_over() {
		let mut left = table(&[("Id", "int"), ("Code", "int"), ("Name", "nvarchar(9)")], &["Code"]);
		left.columns[0].identity = Some(("1".into(), "1".into()));
		let pair = Pair::new(&left, &left.clone()).expect("a key");
		assert_eq!((pair.skipped, pair.key), (vec!["Id".to_owned()], vec![0]));
	}
}
