//! The table designer: a table as it is on the server and as it should become. Every part of the new table knows which
//! part of the old one it was, so a new name isn't mistaken for a part dropped and another added.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::metadata::{ForeignKey, IndexKind, Storage, TableColumn, TableDefinition, TableIndex};

/// A foreign key of another table that points at this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
	pub schema: String,
	pub table: String,
	pub key: ForeignKey,
}

/// What the designer page needs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableForm {
	/// `None`: a new table, or there is none of that name.
	pub table: Option<TableDefinition>,
	pub references: Vec<Reference>,
	pub triggers: Vec<TableTrigger>,
	/// Schemas a table can be made in.
	pub schemas: Vec<String>,
	/// Alias types, as columns can have them.
	pub types: Vec<AliasType>,
	/// Schema and name of the tables a foreign key can point at.
	pub tables: Vec<(String, String)>,
	pub collation: String,
	/// `ALTER` on the table, or `CREATE TABLE` in the database.
	pub can_change: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableTrigger {
	pub name: String,
	/// `INSERT, UPDATE`.
	pub events: String,
	pub instead_of: bool,
	pub disabled: bool,
}

/// An alias type: a name for a system type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliasType {
	pub schema: String,
	pub name: String,
	pub max_length: i16,
	pub precision: u8,
	pub scale: u8,
	pub nullable: bool,
}

/// What the parts of the new table are called in the old one, in the order of the new one; `None`: new.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origins {
	pub columns: Vec<Option<String>>,
	pub indexes: Vec<Option<String>>,
	pub foreign_keys: Vec<Option<String>>,
	pub checks: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableDesign {
	/// `None`: a new table.
	pub was: Option<TableDefinition>,
	pub now: TableDefinition,
	pub from: Origins,
	pub references: Vec<Reference>,
}

/// The same name to SQL Server. (With a case-sensitive collation two names could differ in case only; then SSMW is
/// stricter than the server.)
pub fn same_name(a: &str, b: &str) -> bool {
	a.to_lowercase() == b.to_lowercase()
}

impl TableDesign {
	/// An existing table, unchanged.
	pub fn of(was: TableDefinition, references: Vec<Reference>) -> Self {
		let named = |names: Vec<&String>| names.into_iter().cloned().map(Some).collect();
		Self {
			from: Origins {
				columns: named(was.columns.iter().map(|c| &c.name).collect()),
				indexes: named(was.indexes.iter().map(|i| &i.name).collect()),
				foreign_keys: named(was.foreign_keys.iter().map(|f| &f.name).collect()),
				checks: named(was.checks.iter().map(|c| &c.name).collect()),
			},
			now: was.clone(),
			was: Some(was),
			references,
		}
	}

	pub fn new_in(schema: &str) -> Self {
		Self {
			was: None,
			now: TableDefinition::new_in(schema),
			from: Origins::default(),
			references: Vec::new(),
		}
	}

	/// Two tables that aren't told apart by who made them: their parts belong together by name.
	pub fn between(was: TableDefinition, now: TableDefinition, references: Vec<Reference>) -> Self {
		fn origins<'a>(now: impl Iterator<Item = &'a String>, was: &[&String]) -> Vec<Option<String>> {
			now
				.map(|n| was.iter().find(|w| same_name(w, n)).map(|w| (*w).clone()))
				.collect()
		}
		let from = Origins {
			columns: origins(
				now.columns.iter().map(|c| &c.name),
				&was.columns.iter().map(|c| &c.name).collect::<Vec<_>>(),
			),
			indexes: origins(
				now.indexes.iter().map(|c| &c.name),
				&was.indexes.iter().map(|c| &c.name).collect::<Vec<_>>(),
			),
			foreign_keys: origins(
				now.foreign_keys.iter().map(|c| &c.name),
				&was.foreign_keys.iter().map(|c| &c.name).collect::<Vec<_>>(),
			),
			checks: origins(
				now.checks.iter().map(|c| &c.name),
				&was.checks.iter().map(|c| &c.name).collect::<Vec<_>>(),
			),
		};
		Self {
			was: Some(was),
			now,
			from,
			references,
		}
	}

	/// The column of the old table that became this one.
	pub fn column_was(&self, at: usize) -> Option<&TableColumn> {
		let name = self.from.columns.get(at)?.as_deref()?;
		self.was.as_ref()?.columns.iter().find(|c| c.name == name)
	}

	pub fn add_column(&mut self, column: TableColumn) {
		self.now.columns.push(column);
		self.from.columns.push(None);
	}

	/// Gives a column another name, wherever the table speaks of it.
	pub fn rename_column(&mut self, at: usize, name: &str) {
		let Some(column) = self.now.columns.get_mut(at) else {
			return;
		};
		let old = std::mem::replace(&mut column.name, name.to_owned());
		if old.is_empty() || old == name {
			return;
		}
		let table = (self.now.schema.clone(), self.now.name.clone());
		let swap = |n: &mut String| {
			if *n == old {
				name.clone_into(n);
			}
		};
		for i in &mut self.now.indexes {
			i.keys.iter_mut().for_each(|(n, _)| swap(n));
			i.included.iter_mut().for_each(swap);
			i.storage.partition_column.iter_mut().for_each(swap);
			if let Some(filter) = &mut i.filter {
				*filter = rename_in(filter, &old, name);
			}
		}
		self.now.storage.partition_column.iter_mut().for_each(swap);
		for f in &mut self.now.foreign_keys {
			f.columns.iter_mut().for_each(swap);
			if (f.referenced_schema.as_str(), f.referenced_table.as_str()) == (&*table.0, &*table.1) {
				f.referenced_columns.iter_mut().for_each(swap);
			}
		}
		for c in &mut self.now.checks {
			c.definition = rename_in(&c.definition, &old, name);
		}
		for c in &mut self.now.columns {
			if let Some(expression) = &mut c.computed {
				*expression = rename_in(expression, &old, name);
			}
		}
	}

	/// Takes a column away, with the indexes, keys and checks that can't be without it. Returns their names.
	pub fn remove_column(&mut self, at: usize) -> Vec<String> {
		if at >= self.now.columns.len() {
			return Vec::new();
		}
		let gone = self.now.columns.remove(at).name;
		self.from.columns.remove(at);
		let mut went = Vec::new();
		for i in &mut self.now.indexes {
			// Without its last column a columnstore index has nothing to keep.
			let last = i.keys.is_empty() && i.included.len() == 1;
			if !last {
				i.included.retain(|n| *n != gone);
			}
		}
		let needs = |i: &TableIndex| {
			i.keys.iter().any(|(n, _)| *n == gone)
				|| i.included.contains(&gone)
				|| i.filter.as_ref().is_some_and(|f| mentions(f, &gone))
		};
		keep(
			&mut self.now.indexes,
			&mut self.from.indexes,
			|i| !needs(i),
			|i| went.push(i.name.clone()),
		);
		keep(
			&mut self.now.foreign_keys,
			&mut self.from.foreign_keys,
			|f| !f.columns.contains(&gone),
			|f| went.push(f.name.clone()),
		);
		keep(
			&mut self.now.checks,
			&mut self.from.checks,
			|c| !mentions(&c.definition, &gone),
			|c| went.push(c.name.clone()),
		);
		went
	}

	/// Moves a column of a new table; those of an existing one stay in their order.
	pub fn move_column(&mut self, at: usize, to: usize) {
		if self.was.is_none() && at < self.now.columns.len() && to < self.now.columns.len() {
			let column = self.now.columns.remove(at);
			self.now.columns.insert(to, column);
		}
	}

	/// Puts a column into the primary key (a new key when there is none) or takes it out.
	pub fn set_in_key(&mut self, at: usize, on: bool) {
		let Some(column) = self.now.columns.get_mut(at) else {
			return;
		};
		let name = column.name.clone();
		if on {
			column.nullable = false;
		}
		let key = self.now.indexes.iter().position(|i| i.primary_key);
		match (key, on) {
			(Some(key), true) => {
				let keys = &mut self.now.indexes[key].keys;
				if !keys.iter().any(|(n, _)| *n == name) {
					keys.push((name, false));
				}
			}
			(None, true) => {
				let taken = self
					.now
					.indexes
					.iter()
					.any(|i| matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
				let kind = if taken {
					IndexKind::Nonclustered
				} else {
					IndexKind::Clustered
				};
				let mut key = TableIndex::new("", kind, &[&name], Storage::default());
				(key.unique, key.primary_key) = (true, true);
				self.now.indexes.insert(0, key);
				self.from.indexes.insert(0, None);
			}
			(Some(key), false) => {
				self.now.indexes[key].keys.retain(|(n, _)| *n != name);
				if self.now.indexes[key].keys.is_empty() {
					self.now.indexes.remove(key);
					self.from.indexes.remove(key);
				}
			}
			(None, false) => {}
		}
	}

	pub fn in_key(&self, at: usize) -> bool {
		self.now.columns.get(at).is_some_and(|c| {
			let mut keys = self.now.indexes.iter().filter(|i| i.primary_key).flat_map(|i| &i.keys);
			keys.any(|(n, _)| *n == c.name)
		})
	}

	/// The unique constraint on this column alone.
	fn unique_at(&self, at: usize) -> Option<usize> {
		let name = &self.now.columns.get(at)?.name;
		self
			.now
			.indexes
			.iter()
			.position(|i| i.unique_constraint && matches!(i.keys.as_slice(), [(n, _)] if n == name))
	}

	pub fn is_unique(&self, at: usize) -> bool {
		self.unique_at(at).is_some()
	}

	/// A unique constraint on one column, or none.
	pub fn set_unique(&mut self, at: usize, on: bool) {
		match (self.unique_at(at), on) {
			(Some(i), false) => {
				self.now.indexes.remove(i);
				self.from.indexes.remove(i);
			}
			(None, true) if at < self.now.columns.len() => {
				let name = self.now.columns[at].name.clone();
				let mut key = TableIndex::new("", IndexKind::Nonclustered, &[&name], Storage::default());
				(key.unique, key.unique_constraint) = (true, true);
				self.now.indexes.push(key);
				self.from.indexes.push(None);
			}
			_ => {}
		}
	}

	/// The name an index, key or constraint without one gets, e.g. `IX_Order_CustomerId`.
	fn suggested(kind: &str, table: &str, parts: &[&str], taken: &mut BTreeSet<String>) -> String {
		let mut base = format!("{kind}_{table}");
		for part in parts {
			base.push('_');
			base.push_str(part);
		}
		let short: String = base.chars().take(120).collect();
		let mut name = short.clone();
		let mut n = 2;
		while !taken.insert(name.to_lowercase()) {
			name = format!("{short}_{n}");
			n += 1;
		}
		name
	}

	/// The design with a name for every part that was left without one.
	#[must_use]
	pub fn named(&self) -> Self {
		let mut out = self.clone();
		let table = out.now.name.trim().to_owned();
		let t = &mut out.now;
		t.name.clone_from(&table);
		let mut taken: BTreeSet<String> = t
			.indexes
			.iter()
			.map(|i| &i.name)
			.chain(t.foreign_keys.iter().map(|f| &f.name))
			.chain(t.checks.iter().map(|c| &c.name))
			.chain(t.columns.iter().filter_map(|c| c.default.as_ref().map(|(n, _)| n)))
			.map(|n| n.to_lowercase())
			.collect();
		for i in t.indexes.iter_mut().filter(|i| i.name.trim().is_empty()) {
			let columns: Vec<&str> = i.keys.iter().map(|(n, _)| n.as_str()).collect();
			i.name = if i.primary_key {
				Self::suggested("PK", &table, &[], &mut taken)
			} else if i.unique_constraint {
				Self::suggested("UQ", &table, &columns, &mut taken)
			} else {
				Self::suggested("IX", &table, &columns, &mut taken)
			};
		}
		for f in t.foreign_keys.iter_mut().filter(|f| f.name.trim().is_empty()) {
			f.name = Self::suggested("FK", &table, &[&f.referenced_table], &mut taken);
		}
		for c in t.checks.iter_mut().filter(|c| c.name.trim().is_empty()) {
			c.name = Self::suggested("CK", &table, &[], &mut taken);
		}
		for c in &mut t.columns {
			if let Some((name, _)) = &mut c.default
				&& name.trim().is_empty()
			{
				*name = Self::suggested("DF", &table, &[&c.name], &mut taken);
			}
		}
		out
	}

	/// How many parts are new, gone or different; a column's new name counts once, not for each part that uses it.
	pub fn changes(&self) -> usize {
		fn count<T: PartialEq>(was: &[T], now: &[T], from: &[Option<String>], name: impl Fn(&T) -> &str) -> usize {
			let same = |now: &T, from: &Option<String>| was.iter().any(|w| Some(name(w)) == from.as_deref() && w == now);
			let kept = from.iter().flatten().count();
			now.iter().zip(from).filter(|(n, f)| !same(n, f)).count() + was.len().saturating_sub(kept)
		}
		let Some(was) = &self.was else {
			let n = &self.now;
			return n.columns.len() + n.indexes.len() + n.foreign_keys.len() + n.checks.len();
		};
		// The old table with the new names of its columns; in two steps, as two could change places.
		let mut then = Self::of(was.clone(), Vec::new());
		let place = |from: &Option<String>| was.columns.iter().position(|c| Some(&c.name) == from.as_ref());
		let renamed: Vec<(usize, &str)> = self
			.now
			.columns
			.iter()
			.zip(&self.from.columns)
			.filter_map(|(c, from)| Some((place(from)?, c.name.as_str())))
			.filter(|(at, name)| was.columns[*at].name != *name)
			.collect();
		for (at, _) in &renamed {
			then.rename_column(*at, &format!("\u{1f}{at}"));
		}
		for (at, name) in &renamed {
			then.rename_column(*at, name);
		}
		let then = then.now;
		// A column itself counts when only its name is new.
		let columns = self
			.now
			.columns
			.iter()
			.zip(&self.from.columns)
			.filter(|(c, from)| place(from).is_none_or(|at| then.columns[at] != **c || was.columns[at].name != c.name))
			.count()
			+ was.columns.len()
			- self.from.columns.iter().flatten().count();
		let n = &self.now;
		columns
			+ count(&then.indexes, &n.indexes, &self.from.indexes, |i| &i.name)
			+ count(&then.foreign_keys, &n.foreign_keys, &self.from.foreign_keys, |f| {
				&f.name
			}) + count(&then.checks, &n.checks, &self.from.checks, |c| &c.name)
			+ usize::from(was.name != n.name.trim())
			+ usize::from(was.description != n.description)
			+ usize::from(was.lock_escalation != n.lock_escalation)
	}

	/// What has to be put right before there can be a script.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let t = &self.now;
		if t.name.trim().is_empty() {
			out.push("The table needs a name.".to_owned());
		}
		if t.columns.is_empty() {
			out.push("The table needs at least one column.".to_owned());
		}
		let mut names = BTreeSet::new();
		for c in &t.columns {
			if c.name.trim().is_empty() {
				out.push("Every column needs a name.".to_owned());
			} else if !names.insert(c.name.to_lowercase()) {
				out.push(format!("There are two columns {}.", c.name));
			}
			if c.computed.as_ref().is_some_and(|e| e.trim().is_empty()) {
				out.push(format!("The formula of {} is empty.", c.name));
			}
			if c.computed.is_none() && c.type_name.is_empty() {
				out.push(format!("The column {} needs a data type.", c.name));
			}
			if c.identity.is_some() && c.nullable {
				out.push(format!("{} is an identity, so it can't allow nulls.", c.name));
			}
		}
		if t.columns.iter().filter(|c| c.identity.is_some()).count() > 1 {
			out.push("Only one column can be an identity.".to_owned());
		}
		self.parts_problems(&mut out);
		self.change_problems(&mut out);
		out
	}

	fn parts_problems(&self, out: &mut Vec<String>) {
		let t = &self.now;
		let column = |name: &str| t.columns.iter().find(|c| same_name(&c.name, name));
		let mut constraints = BTreeSet::new();
		let mut indexes = BTreeSet::new();
		let mut clustered = 0;
		for i in &t.indexes {
			if i.name.trim().is_empty() {
				out.push("Every index and key needs a name.".to_owned());
				continue;
			}
			let mut fresh = indexes.insert(i.name.to_lowercase());
			if i.primary_key || i.unique_constraint {
				fresh &= constraints.insert(i.name.to_lowercase());
			}
			if !fresh {
				out.push(format!("There are two keys or indexes {}.", i.name));
			}
			clustered += usize::from(matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
			let columnstore = matches!(
				i.kind,
				IndexKind::ClusteredColumnstore | IndexKind::NonclusteredColumnstore
			);
			if i.kind != IndexKind::Other && !columnstore && i.keys.is_empty() {
				out.push(format!("{} needs at least one column.", i.name));
			}
			if i.primary_key {
				for (name, _) in &i.keys {
					if column(name).is_some_and(|c| c.nullable) {
						out.push(format!("{name} is in the primary key, so it can't allow nulls."));
					}
				}
			}
		}
		if t.indexes.iter().filter(|i| i.primary_key).count() > 1 {
			out.push("A table has only one primary key.".to_owned());
		}
		if clustered > 1 {
			out.push("Only one index or key of a table can be clustered.".to_owned());
		}
		for f in &t.foreign_keys {
			if f.name.trim().is_empty() {
				out.push("Every foreign key needs a name.".to_owned());
				continue;
			}
			if !constraints.insert(f.name.to_lowercase()) {
				out.push(format!("There are two constraints {}.", f.name));
			}
			if f.columns.is_empty()
				|| f.columns.len() != f.referenced_columns.len()
				|| f.columns.iter().chain(&f.referenced_columns).any(String::is_empty)
			{
				out.push(format!(
					"{} needs a table and a column there for each of its columns.",
					f.name
				));
			}
		}
		for c in &t.checks {
			if c.name.trim().is_empty() {
				out.push("Every check needs a name.".to_owned());
			} else if !constraints.insert(c.name.to_lowercase()) {
				out.push(format!("There are two constraints {}.", c.name));
			} else if c.definition.trim().is_empty() {
				out.push(format!("The check {} needs a condition.", c.name));
			}
		}
	}

	/// What SQL Server can't do to a table that is there. It could be made again and filled from the old one; SSMW
	/// doesn't do that behind a save.
	fn change_problems(&self, out: &mut Vec<String>) {
		let Some(was) = &self.was else {
			return;
		};
		for (at, now) in self.now.columns.iter().enumerate() {
			let Some(old) = self.column_was(at) else {
				if now.generated.is_some() || now.column_set || now.encryption.is_some() {
					out.push(format!("SSMW can't add {} here.", now.name));
				}
				continue;
			};
			if old.identity != now.identity || old.identity_not_for_replication != now.identity_not_for_replication {
				out.push(format!(
					"{} is a column already: identity can't be switched on, off or changed for it.",
					old.name
				));
			}
			if (old.generated, old.hidden, old.column_set) != (now.generated, now.hidden, now.column_set)
				|| old.encryption != now.encryption
			{
				out.push(format!(
					"SSMW doesn't change how {} is generated, encrypted or hidden.",
					old.name
				));
			}
		}
		for old in &was.columns {
			if self.from.columns.iter().flatten().any(|n| *n == old.name) {
				continue;
			}
			for r in &self.references {
				if r.key.referenced_columns.contains(&old.name) {
					out.push(format!(
						"The foreign key {} of {}.{} points at {}: drop that key first.",
						r.key.name, r.schema, r.table, old.name
					));
				}
			}
		}
	}

	/// What the user should know before it runs.
	pub fn warnings(&self) -> Vec<String> {
		let Some(was) = &self.was else {
			return Vec::new();
		};
		let mut out = Vec::new();
		let renamed = (0..self.now.columns.len())
			.filter_map(|at| Some((self.column_was(at)?, &self.now.columns[at])))
			.filter(|(old, now)| old.name != now.name)
			.map(|(old, _)| &old.name);
		for old in renamed.chain((was.name != self.now.name.trim()).then_some(&was.name)) {
			out.push(format!(
				"Views, procedures and other code go on using the old name {old}."
			));
		}
		for old in &was.columns {
			if !self.from.columns.iter().flatten().any(|n| *n == old.name) && old.computed.is_none() {
				out.push(format!("The values in {} are lost.", old.name));
			}
		}
		for (at, now) in self.now.columns.iter().enumerate() {
			match self.column_was(at) {
				None => {
					let filled = now.nullable
						|| now.default.is_some()
						|| now.computed.is_some()
						|| now.identity.is_some()
						|| matches!(now.type_name.as_str(), "timestamp" | "rowversion");
					if !filled {
						out.push(format!(
							"{} allows no nulls and has no default: a table with rows doesn't take it.",
							now.name
						));
					}
				}
				Some(old) if old.computed.is_none() && now.computed.is_some() => {
					out.push(format!("The values in {} are lost.", old.name));
				}
				Some(old) if old.computed.is_some() && now.computed.is_none() => {
					out.push(format!("{} starts without the values that were computed.", now.name));
				}
				Some(old) if old.computed.is_none() && shrinks(old, now) => {
					out.push(format!(
						"Values that don't fit the new type of {} stop the change.",
						now.name
					));
				}
				Some(_) => {}
			}
		}
		out
	}
}

fn keep<T>(parts: &mut Vec<T>, from: &mut Vec<Option<String>>, stays: impl Fn(&T) -> bool, mut gone: impl FnMut(&T)) {
	let mut at = 0;
	while at < parts.len() {
		if stays(&parts[at]) {
			at += 1;
		} else {
			gone(&parts[at]);
			parts.remove(at);
			from.remove(at);
		}
	}
}

/// Whether some values of the old type may not fit the new one.
fn shrinks(old: &TableColumn, now: &TableColumn) -> bool {
	if old.nullable && !now.nullable {
		return true;
	}
	if old.type_name != now.type_name || old.type_schema != now.type_schema {
		return true;
	}
	let length = |l: i16| if l == -1 { i32::MAX } else { i32::from(l) };
	length(now.max_length) < length(old.max_length)
		|| now.scale < old.scale
		|| (now.precision - now.scale.min(now.precision)) < (old.precision - old.scale.min(old.precision))
}

/// The names in a piece of T-SQL: where each stands, what it says, and whether brackets are around it.
fn names(text: &str) -> Vec<(std::ops::Range<usize>, String, bool)> {
	let mut out = Vec::new();
	let mut chars = text.char_indices().peekable();
	let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '@' | '#' | '$');
	while let Some((start, c)) = chars.next() {
		let close = match c {
			'\'' => '\'',
			'[' => ']',
			'"' => '"',
			c if word(c) => {
				let mut end = start + c.len_utf8();
				while let Some((at, next)) = chars.next_if(|(_, n)| word(*n)) {
					end = at + next.len_utf8();
				}
				out.push((start..end, text[start..end].to_owned(), false));
				continue;
			}
			_ => continue,
		};
		let mut name = String::new();
		let mut end = text.len();
		while let Some((at, next)) = chars.next() {
			// Twice stands for the character itself.
			if next == close && chars.next_if(|(_, n)| *n == close).is_none() {
				end = at + next.len_utf8();
				break;
			}
			name.push(next);
		}
		if c != '\'' {
			out.push((start..end, name, true));
		}
	}
	out
}

/// Whether an expression speaks of a column.
pub fn mentions(text: &str, column: &str) -> bool {
	names(text).iter().any(|(_, name, _)| same_name(name, column))
}

/// The expression with a column's new name. A function of the same name stays.
pub fn rename_in(text: &str, old: &str, new: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut done = 0;
	for (at, name, quoted) in names(text) {
		let called = !quoted && text[at.end..].trim_start().starts_with('(');
		if same_name(&name, old) && !called {
			out.push_str(&text[done..at.start]);
			out.push('[');
			out.push_str(&new.replace(']', "]]"));
			out.push(']');
			done = at.end;
		}
	}
	out.push_str(&text[done..]);
	out
}

/// An expression with brackets around it, as SQL Server keeps it.
pub fn in_brackets(text: &str) -> String {
	let text = text.trim();
	let mut depth = 0;
	let mut quoted = None;
	let mut ends = None;
	for (at, c) in text.char_indices() {
		match (quoted, c) {
			(Some(q), c) if c == q => quoted = None,
			(None, '\'' | '"') => quoted = Some(c),
			(None, '[') => quoted = Some(']'),
			(None, '(') => depth += 1,
			(None, ')') => {
				depth -= 1;
				if depth == 0 && ends.is_none() {
					ends = Some(at);
				}
			}
			_ => {}
		}
	}
	if text.starts_with('(') && ends == Some(text.len() - 1) {
		text.to_owned()
	} else {
		format!("({text})")
	}
}

/// What a system type is written with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeSize {
	None,
	/// Characters or bytes; the most, and whether `max` can stand there.
	Length(u16, bool),
	/// Precision and scale.
	Decimal,
	/// Digits after the second.
	Fraction,
	/// `float(24)`.
	Float,
	/// `vector(3)`.
	Dimensions,
}

/// The system types a column can have, the common ones first, with what SQL Server takes when nothing is said.
pub const TYPES: &[(&str, TypeSize)] = &[
	("int", TypeSize::None),
	("bigint", TypeSize::None),
	("smallint", TypeSize::None),
	("tinyint", TypeSize::None),
	("bit", TypeSize::None),
	("decimal", TypeSize::Decimal),
	("numeric", TypeSize::Decimal),
	("money", TypeSize::None),
	("smallmoney", TypeSize::None),
	("float", TypeSize::Float),
	("real", TypeSize::None),
	("nvarchar", TypeSize::Length(4000, true)),
	("varchar", TypeSize::Length(8000, true)),
	("nchar", TypeSize::Length(4000, false)),
	("char", TypeSize::Length(8000, false)),
	("date", TypeSize::None),
	("time", TypeSize::Fraction),
	("datetime2", TypeSize::Fraction),
	("datetimeoffset", TypeSize::Fraction),
	("datetime", TypeSize::None),
	("smalldatetime", TypeSize::None),
	("uniqueidentifier", TypeSize::None),
	("varbinary", TypeSize::Length(8000, true)),
	("binary", TypeSize::Length(8000, false)),
	("rowversion", TypeSize::None),
	("xml", TypeSize::None),
	("json", TypeSize::None),
	("vector", TypeSize::Dimensions),
	("sql_variant", TypeSize::None),
	("hierarchyid", TypeSize::None),
	("geography", TypeSize::None),
	("geometry", TypeSize::None),
	("sysname", TypeSize::None),
	("text", TypeSize::None),
	("ntext", TypeSize::None),
	("image", TypeSize::None),
];

pub fn type_size(name: &str) -> Option<TypeSize> {
	let name = if name == "timestamp" { "rowversion" } else { name };
	TYPES.iter().find(|(n, _)| *n == name).map(|(_, size)| *size)
}

impl TableColumn {
	/// A column of a type, with nothing said about it.
	pub fn plain(name: &str, type_name: &str) -> Self {
		let mut column = Self {
			name: name.to_owned(),
			type_schema: "sys".to_owned(),
			type_name: String::new(),
			user_type: false,
			max_length: 0,
			precision: 0,
			scale: 0,
			nullable: true,
			identity: None,
			identity_not_for_replication: false,
			computed: None,
			persisted: false,
			collation: None,
			default: None,
			rowguidcol: false,
			sparse: false,
			mask: None,
			generated: None,
			hidden: false,
			xml_schema: None,
			column_set: false,
			encryption: None,
			description: None,
		};
		let _ = column.set_type(type_name, &[]);
		column
	}

	/// The type as people write it: `nvarchar(50)`, `decimal(10, 2)`, `dbo.Email`.
	pub fn type_text(&self) -> String {
		if self.user_type {
			return format!("{}.{}", self.type_schema, self.type_name);
		}
		let name = if self.type_name == "timestamp" {
			"rowversion"
		} else {
			&self.type_name
		};
		match type_size(name) {
			Some(TypeSize::Length(..)) if self.max_length == -1 => format!("{name}(max)"),
			Some(TypeSize::Length(..)) => format!("{name}({})", self.length()),
			Some(TypeSize::Decimal) => format!("{name}({}, {})", self.precision, self.scale),
			Some(TypeSize::Fraction) => format!("{name}({})", self.scale),
			Some(TypeSize::Float) if self.precision != 53 => format!("{name}({})", self.precision),
			Some(TypeSize::Dimensions) => format!("{name}({})", (self.max_length - 8) / 4),
			_ => name.to_owned(),
		}
	}

	/// Characters or bytes, as the type counts them.
	pub fn length(&self) -> i16 {
		if self.max_length > 0 && matches!(self.type_name.as_str(), "nvarchar" | "nchar") {
			self.max_length / 2
		} else {
			self.max_length
		}
	}

	/// Reads a type as people write it, brackets or not.
	///
	/// # Errors
	/// What is wrong with it. The column stays as it was.
	pub fn set_type(&mut self, text: &str, types: &[AliasType]) -> Result<(), String> {
		let text = text.trim();
		let (name, size) = match text.split_once('(') {
			Some((name, rest)) => {
				let inside = rest.strip_suffix(')').ok_or("The type lacks its closing bracket.")?;
				(name.trim(), Some(inside.trim()))
			}
			None => (text, None),
		};
		let found = names(name);
		let between = found.iter().rev().fold(name.to_owned(), |mut rest, (at, ..)| {
			rest.replace_range(at.clone(), "");
			rest
		});
		let parts: Vec<String> = match between.trim() {
			"" | "." => found.into_iter().map(|(_, n, _)| n).collect(),
			_ => Vec::new(),
		};
		let alias = match parts.as_slice() {
			[schema, name] => types
				.iter()
				.find(|t| same_name(&t.schema, schema) && same_name(&t.name, name)),
			[name] => types
				.iter()
				.find(|t| same_name(&t.name, name) && type_size(&name.to_lowercase()).is_none()),
			_ => None,
		};
		if let Some(alias) = alias.filter(|_| size.is_none()) {
			self.type_schema.clone_from(&alias.schema);
			self.type_name.clone_from(&alias.name);
			self.user_type = true;
			(self.max_length, self.precision, self.scale) = (alias.max_length, alias.precision, alias.scale);
			self.collation = None;
			self.xml_schema = None;
			return Ok(());
		}
		let known = match parts.as_slice() {
			[name] => Some(name.to_lowercase()),
			[schema, name] if same_name(schema, "sys") => Some(name.to_lowercase()),
			_ => None,
		};
		let name = known.map(|n| match n.as_str() {
			"integer" => "int".to_owned(),
			"dec" => "decimal".to_owned(),
			"timestamp" => "rowversion".to_owned(),
			_ => n,
		});
		let Some((name, kind)) = name.and_then(|n| type_size(&n).map(|k| (n, k))) else {
			return Err(format!("There is no type {text}."));
		};
		let sizes = Sizes::read(&name, kind, size)?;
		(self.max_length, self.precision, self.scale) = (sizes.length, sizes.precision, sizes.scale);
		if self.type_name != name {
			self.xml_schema = None;
			if !matches!(
				name.as_str(),
				"varchar" | "nvarchar" | "char" | "nchar" | "text" | "ntext"
			) {
				self.collation = None;
			}
		}
		"sys".clone_into(&mut self.type_schema);
		self.user_type = false;
		// What the catalog calls it.
		self.type_name = if name == "rowversion" {
			"timestamp".to_owned()
		} else {
			name
		};
		Ok(())
	}
}

struct Sizes {
	length: i16,
	precision: u8,
	scale: u8,
}

impl Sizes {
	/// As the catalog has them, so an unchanged type is the same as the one read.
	fn read(name: &str, kind: TypeSize, size: Option<&str>) -> Result<Self, String> {
		let number = |text: &str, least: u16, most: u16| {
			text
				.trim()
				.parse::<u16>()
				.ok()
				.filter(|n| (least..=most).contains(n))
				.ok_or_else(|| format!("{name} takes a number from {least} to {most}."))
		};
		let small = |n: u16| u8::try_from(n).unwrap_or(u8::MAX);
		let sizes = |length, precision, scale| Self {
			length,
			precision,
			scale,
		};
		let fixed = match name {
			"int" => sizes(4, 10, 0),
			"bigint" => sizes(8, 19, 0),
			"smallint" => sizes(2, 5, 0),
			"tinyint" => sizes(1, 3, 0),
			"bit" => sizes(1, 1, 0),
			"money" => sizes(8, 19, 4),
			"smallmoney" => sizes(4, 10, 4),
			"real" => sizes(4, 24, 0),
			"date" => sizes(3, 10, 0),
			"datetime" => sizes(8, 23, 3),
			"smalldatetime" => sizes(4, 16, 0),
			"uniqueidentifier" | "text" | "ntext" | "image" => sizes(16, 0, 0),
			"rowversion" => sizes(8, 0, 0),
			"sql_variant" => sizes(8016, 0, 0),
			"hierarchyid" => sizes(892, 0, 0),
			"sysname" => sizes(256, 0, 0),
			_ => sizes(-1, 0, 0),
		};
		Ok(match (kind, size) {
			(TypeSize::None, None) => fixed,
			(TypeSize::None, Some(_)) => return Err(format!("{name} takes no length.")),
			(TypeSize::Length(_, true), Some(max)) if max.eq_ignore_ascii_case("max") => sizes(-1, 0, 0),
			(TypeSize::Length(most, _), size) => {
				let n = number(size.unwrap_or("50"), 1, most)?;
				let wide = if name.starts_with('n') { 2 } else { 1 };
				sizes(i16::try_from(n * wide).unwrap_or(i16::MAX), 0, 0)
			}
			(TypeSize::Decimal, size) => {
				let (p, s) = size.map_or(("18", "0"), |s| s.split_once(',').unwrap_or((s, "0")));
				let p = number(p, 1, 38)?;
				let s = number(s, 0, p)?;
				let length = match p {
					..=9 => 5,
					10..=19 => 9,
					20..=28 => 13,
					_ => 17,
				};
				sizes(length, small(p), small(s))
			}
			(TypeSize::Fraction, size) => {
				let s = number(size.unwrap_or("7"), 0, 7)?;
				let more = match s {
					..=2 => 0,
					3 | 4 => 1,
					_ => 2,
				};
				let point = u8::from(s > 0) + small(s);
				match name {
					"time" => sizes(3 + more, 8 + point, small(s)),
					"datetime2" => sizes(6 + more, 19 + point, small(s)),
					_ => sizes(8 + more, 26 + point, small(s)),
				}
			}
			(TypeSize::Float, size) => {
				// SQL Server knows two: 24 and 53.
				if number(size.unwrap_or("53"), 1, 53)? <= 24 {
					return Err("Write real for float(24) or less.".to_owned());
				}
				sizes(8, 53, 0)
			}
			(TypeSize::Dimensions, size) => {
				let n = number(size.ok_or("A vector needs the number of its dimensions.")?, 1, 1998)?;
				sizes(i16::try_from(8 + 4 * n).unwrap_or(i16::MAX), 0, 0)
			}
		})
	}
}

impl TableDefinition {
	/// An empty table, on the database's default filegroup.
	pub fn new_in(schema: &str) -> Self {
		Self {
			schema: schema.to_owned(),
			name: String::new(),
			description: None,
			ansi_nulls: true,
			storage: crate::metadata::Storage::default(),
			text_image_space: None,
			compression: None,
			unsupported: None,
			lock_escalation: None,
			system_versioned: false,
			history: None,
			memory: None,
			columns: Vec::new(),
			indexes: Vec::new(),
			foreign_keys: Vec::new(),
			checks: Vec::new(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::metadata::CheckConstraint;

	fn index(name: &str, keys: &[&str]) -> TableIndex {
		TableIndex::new(name, IndexKind::Nonclustered, keys, Storage::default())
	}

	fn table() -> TableDefinition {
		let mut t = TableDefinition::new_in("sales");
		"Customer".clone_into(&mut t.name);
		t.columns = vec![
			TableColumn::plain("Id", "int"),
			TableColumn::plain("Country", "char(2)"),
			TableColumn::plain("Name", "nvarchar(50)"),
		];
		t.indexes = vec![index("IX_Country", &["Country"]), index("IX_Name", &["Name"])];
		t.indexes[1].included = vec!["Country".into()];
		t.checks = vec![CheckConstraint {
			name: "CK_Country".into(),
			definition: "([country]<>'Country' AND len([Name])>(0))".into(),
			disabled: false,
			not_trusted: false,
			not_for_replication: false,
		}];
		t
	}

	#[test]
	fn a_new_name_goes_everywhere() {
		let mut d = TableDesign::of(table(), Vec::new());
		d.rename_column(1, "Land]");
		assert_eq!(d.now.indexes[0].keys, [("Land]".to_owned(), false)]);
		assert_eq!(d.now.indexes[1].included, ["Land]"]);
		assert_eq!(d.now.checks[0].definition, "([Land]]]<>'Country' AND len([Name])>(0))");
		assert_eq!(d.column_was(1).map(|c| c.name.as_str()), Some("Country"));
	}

	#[test]
	fn what_needs_a_column_goes_with_it() {
		let mut d = TableDesign::of(table(), Vec::new());
		assert_eq!(d.remove_column(1), ["IX_Country", "CK_Country"]);
		assert_eq!(d.now.indexes.len(), 1);
		assert_eq!(d.now.indexes[0].included.len(), 0);
		assert_eq!(d.from.indexes, [Some("IX_Name".to_owned())]);
		assert_eq!(d.warnings(), ["The values in Country are lost."]);
	}

	#[test]
	fn keys_and_names_that_nobody_typed() {
		let mut d = TableDesign::of(table(), Vec::new());
		assert_eq!(d.changes(), 0);
		d.set_in_key(0, true);
		d.set_unique(2, true);
		d.now.columns[1].default = Some((String::new(), "('IQ')".into()));
		assert!(d.in_key(0) && d.is_unique(2) && !d.now.columns[0].nullable);
		let named = d.named();
		let names: Vec<&str> = named.now.indexes.iter().map(|i| i.name.as_str()).collect();
		assert_eq!(names, ["PK_Customer", "IX_Country", "IX_Name", "UQ_Customer_Name"]);
		assert_eq!(
			named.now.columns[1].default.as_ref().map(|d| d.0.as_str()),
			Some("DF_Customer_Country")
		);
		assert_eq!(named.problems(), Vec::<String>::new());
		// The key, the constraint, the column that allows no nulls now, the default.
		assert_eq!(d.changes(), 4);
		d.set_in_key(0, false);
		d.set_unique(2, false);
		assert_eq!(d.now.indexes, table().indexes);
	}

	#[test]
	fn a_new_name_is_one_change() {
		let mut d = TableDesign::of(table(), Vec::new());
		d.rename_column(1, "Land");
		assert_eq!(d.changes(), 1);
		// Two change places.
		d.rename_column(1, "x");
		d.rename_column(2, "Country");
		d.rename_column(1, "Name");
		assert_eq!(d.changes(), 2);
		d.remove_column(0);
		assert_eq!(d.changes(), 3);
	}

	#[test]
	fn types_as_people_write_them() {
		let types = [AliasType {
			schema: "dbo".into(),
			name: "Email".into(),
			max_length: 200,
			precision: 0,
			scale: 0,
			nullable: true,
		}];
		let read = |text: &str| {
			let mut c = TableColumn::plain("c", "int");
			c.set_type(text, &types).map(|()| c.type_text())
		};
		for (text, is) in [
			("INT", "int"),
			("nvarchar", "nvarchar(50)"),
			("nvarchar( MAX )", "nvarchar(max)"),
			("[varchar](20)", "varchar(20)"),
			("decimal(10,2)", "decimal(10, 2)"),
			("numeric(5)", "numeric(5, 0)"),
			("datetime2(3)", "datetime2(3)"),
			("time", "time(7)"),
			("timestamp", "rowversion"),
			("Email", "dbo.Email"),
			("[dbo].[email]", "dbo.Email"),
			("vector(3)", "vector(3)"),
			("float(30)", "float"),
		] {
			assert_eq!(read(text).as_deref(), Ok(is), "{text}");
		}
		for text in [
			"",
			"nvarchar(0)",
			"nvarchar(4001)",
			"int(4)",
			"decimal(5,6)",
			"dbo.Nothing",
			"char(max)",
			"int)",
		] {
			assert!(read(text).is_err(), "{text}");
		}
	}

	#[test]
	fn brackets_only_where_there_are_none() {
		assert_eq!(in_brackets(" 1 "), "(1)");
		assert_eq!(in_brackets("((1))"), "((1))");
		assert_eq!(in_brackets("(a)+(b)"), "((a)+(b))");
		assert_eq!(in_brackets("(')(' + [x)])"), "(')(' + [x)])");
	}

	#[test]
	fn names_in_expressions() {
		assert!(mentions("([Order Date]>'x')", "order date"));
		assert!(!mentions("('Country' = N'[Country]')", "Country"));
		assert!(mentions("Country = 'IQ'", "Country"));
		assert_eq!(rename_in("year(Year) + [YEAR]", "year", "Y"), "year([Y]) + [Y]");
	}

	#[test]
	fn what_a_table_that_is_there_does_not_take() {
		let mut d = TableDesign::of(table(), Vec::new());
		assert_eq!(d.problems(), Vec::<String>::new());
		d.now.columns[0].nullable = false;
		d.now.columns[0].identity = Some(("1".into(), "1".into()));
		assert_eq!(d.problems().len(), 1);
		d.now.columns[0].identity = None;
		d.now.indexes[0].primary_key = true;
		assert_eq!(
			d.problems(),
			["Country is in the primary key, so it can't allow nulls."]
		);
	}
}
