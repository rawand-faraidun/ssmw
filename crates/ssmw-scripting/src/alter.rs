//! From one table to another: the statements that turn a table that is there into the one a [`TableDesign`] describes,
//! in one transaction. What stands in the way of a change (defaults, checks, indexes, foreign keys, also those of
//! other tables) is taken away before and made again after, as it was. The table itself is never made again.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ssmw_domain::design::{Reference, TableDesign, mentions, rename_in};
use ssmw_domain::metadata::{
	CheckConstraint, ForeignKey, IndexKind, Storage, TableColumn, TableDefinition, TableIndex,
};
use ssmw_tsql::{QuoteError, quote_string};

use crate::table::{
	TableScriptError, check_sql, column_sql, constraint_sql, create_table, foreign_key_sql, index_sql, q, two_part,
	type_sql,
};

/// The script of a design: `CREATE TABLE` for a new table, else the changes (empty when there are none).
///
/// # Errors
/// A table SSMW can't script, or an index it can't make again.
pub fn design_script(design: &TableDesign) -> Result<String, TableScriptError> {
	let Some(was) = &design.was else {
		return create_table(&design.now);
	};
	let steps = Alter::new(design, was)?.steps()?;
	if steps.is_empty() {
		return Ok(String::new());
	}
	// `sp_rename` reports a refusal without ending the batch: only CATCH sees it.
	let mut out = String::from(
		"SET ANSI_NULLS, ANSI_PADDING, ANSI_WARNINGS, ARITHABORT, CONCAT_NULL_YIELDS_NULL, QUOTED_IDENTIFIER ON;\nSET \
		 NUMERIC_ROUNDABORT OFF;\nSET XACT_ABORT ON;\nGO\nBEGIN TRY\n\tBEGIN TRANSACTION;\n",
	);
	for step in steps {
		let _ = writeln!(out, "\t{step}");
	}
	out.push_str("\tCOMMIT TRANSACTION;\nEND TRY\nBEGIN CATCH\n\tIF XACT_STATE() <> 0\n\t\tROLLBACK TRANSACTION;\n\tTHROW;\nEND CATCH;\nGO\n");
	Ok(out)
}

/// What happens to a column that stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
	Same,
	/// `ALTER COLUMN`, only to more room for the same type: what uses the column can stay.
	Widens,
	/// Another type, or its rows are kept in another way (`SPARSE`).
	Altered,
	/// Dropped and added: a computed column has no `ALTER`.
	Again,
}

struct Alter<'a> {
	design: &'a TableDesign,
	was: &'a TableDefinition,
	now: &'a TableDefinition,
	/// The table under its old name, which it keeps to the last step.
	table: String,
	/// For each column of the old table: where it is in the new one, and what happens to it.
	columns: Vec<Option<(usize, Fate)>>,
	/// Old name → new name.
	renamed: BTreeMap<&'a str, &'a str>,
	/// Old columns (and new names of columns made again) nothing may use while they change.
	busy: BTreeSet<&'a str>,
}

fn low(name: &str) -> String {
	name.to_lowercase()
}

/// The column's type, collation and nulls as `ALTER COLUMN` takes them.
fn shape(c: &TableColumn) -> Result<String, QuoteError> {
	let mut out = type_sql(c)?;
	if let Some(collation) = &c.collation {
		let _ = write!(out, " COLLATE {collation}");
	}
	out.push_str(if c.nullable { " NULL" } else { " NOT NULL" });
	Ok(out)
}

fn widens(was: &TableColumn, now: &TableColumn) -> bool {
	!was.user_type
		&& !now.user_type
		&& was.type_name == now.type_name
		&& matches!(now.type_name.as_str(), "varchar" | "nvarchar" | "varbinary")
		&& (was.nullable, &was.collation) == (now.nullable, &now.collation)
		&& was.max_length > 0
		&& now.max_length >= was.max_length
}

impl<'a> Alter<'a> {
	fn new(design: &'a TableDesign, was: &'a TableDefinition) -> Result<Self, TableScriptError> {
		let now = &design.now;
		if let Some(why) = was.unsupported.as_ref().or(now.unsupported.as_ref()) {
			return Err(TableScriptError::Unsupported(why.clone()));
		}
		if was.memory.is_some() || now.memory.is_some() {
			return Err(TableScriptError::Unsupported(
				"changes to memory-optimized tables".into(),
			));
		}
		let mut columns = Vec::new();
		let mut renamed = BTreeMap::new();
		for old in &was.columns {
			let at = design
				.from
				.columns
				.iter()
				.position(|n| n.as_deref() == Some(old.name.as_str()));
			let Some(at) = at else {
				columns.push(None);
				continue;
			};
			let new = &now.columns[at];
			if new.name != old.name {
				renamed.insert(old.name.as_str(), new.name.as_str());
			}
			columns.push(Some((at, Fate::Same)));
		}
		let mut alter = Self {
			design,
			was,
			now,
			table: two_part(&was.schema, &was.name)?,
			columns,
			renamed,
			busy: BTreeSet::new(),
		};
		alter.fates()?;
		Ok(alter)
	}

	/// An expression of the old table with the new names.
	fn translated(&self, text: &str) -> String {
		self
			.renamed
			.iter()
			.fold(text.to_owned(), |text, (old, new)| rename_in(&text, old, new))
	}

	fn name(&self, old: &str) -> String {
		self.renamed.get(old).map_or(old, |new| new).to_owned()
	}

	fn fates(&mut self) -> Result<(), QuoteError> {
		for (i, old) in self.was.columns.iter().enumerate() {
			let Some((at, _)) = self.columns[i] else {
				self.busy.insert(&old.name);
				continue;
			};
			let new = &self.now.columns[at];
			let fate = if old.computed.is_some() || new.computed.is_some() {
				let same = old.computed.as_ref().map(|e| self.translated(e)) == new.computed
					&& old.persisted == new.persisted
					&& (!old.persisted || old.nullable == new.nullable);
				if same { Fate::Same } else { Fate::Again }
			} else if shape(old)? == shape(new)? && old.sparse == new.sparse {
				Fate::Same
			} else if widens(old, new) && old.sparse == new.sparse {
				Fate::Widens
			} else {
				Fate::Altered
			};
			self.columns[i] = Some((at, fate));
			if matches!(fate, Fate::Altered | Fate::Again) {
				self.busy.insert(&old.name);
			}
		}
		// A computed column goes with the columns it is computed from, also when one only gets another name.
		loop {
			let next = self.was.columns.iter().enumerate().find(|(i, c)| {
				!self.busy.contains(c.name.as_str())
					&& matches!(self.columns[*i], Some((_, Fate::Same)))
					&& c.computed.as_ref().is_some_and(|e| self.in_the_way(e, true))
			});
			let Some((i, c)) = next else {
				return Ok(());
			};
			if let Some((_, fate)) = &mut self.columns[i] {
				*fate = Fate::Again;
			}
			self.busy.insert(&c.name);
		}
	}

	/// Whether an expression uses a column that changes; `widened`: more room counts too.
	fn in_the_way(&self, text: &str, widened: bool) -> bool {
		self.busy.iter().any(|c| mentions(text, c))
			|| self.renamed.keys().any(|c| mentions(text, c))
			|| (widened && self.widened().any(|c| mentions(text, c)))
	}

	fn widened(&self) -> impl Iterator<Item = &str> {
		self
			.was
			.columns
			.iter()
			.zip(&self.columns)
			.filter(|(_, f)| matches!(f, Some((_, Fate::Widens))))
			.map(|(c, _)| c.name.as_str())
	}

	/// Whether something with these columns has to go while they change. `strict`: also for more room, as keys do.
	fn uses_busy<'n>(&self, mut names: impl Iterator<Item = &'n str>, strict: bool) -> bool {
		names.any(|n| self.busy.contains(n) || (strict && self.widened().any(|w| w == n)))
	}

	fn index_busy(&self, i: &TableIndex) -> bool {
		let columns = i
			.keys
			.iter()
			.map(|(n, _)| n.as_str())
			.chain(i.included.iter().map(String::as_str))
			.chain(i.storage.partition_column.as_deref());
		self.uses_busy(columns, i.primary_key) || i.filter.as_ref().is_some_and(|f| self.in_the_way(f, false))
	}

	/// The old index as it would be with the new names.
	fn index_then(&self, i: &TableIndex) -> TableIndex {
		let mut then = i.clone();
		for (n, _) in &mut then.keys {
			*n = self.name(n);
		}
		for n in &mut then.included {
			*n = self.name(n);
		}
		if let Some(n) = &mut then.storage.partition_column {
			*n = self.name(n);
		}
		if let Some(f) = &mut then.filter {
			*f = self.translated(f);
		}
		then
	}

	/// A statement with an expression, able to speak of columns made or renamed before it: SQL Server looks for the
	/// columns of an expression when the batch starts, so it gets a batch of its own.
	fn late(&self, statement: String) -> String {
		if self.renamed.is_empty() && self.design.from.columns.iter().all(Option::is_some) && self.busy.is_empty() {
			statement
		} else {
			format!("EXEC sys.sp_executesql {};", quote_string(&statement))
		}
	}

	fn own(&self, key: &ForeignKey) -> bool {
		key.referenced_schema == self.was.schema && key.referenced_table == self.was.name
	}

	/// A foreign key with the new names; `mine`: of this table, else of another one that points here.
	fn key_then(&self, key: &ForeignKey, mine: bool) -> ForeignKey {
		let mut then = key.clone();
		if mine {
			for n in &mut then.columns {
				*n = self.name(n);
			}
		}
		if !mine || self.own(key) {
			for n in &mut then.referenced_columns {
				*n = self.name(n);
			}
		}
		then
	}

	fn steps(&self) -> Result<Vec<String>, TableScriptError> {
		let (mut before, mut after) = (Vec::new(), Vec::new());
		let gone = self.indexes(&mut before, &mut after)?;
		// In front of the indexes: a key can't go while a foreign key points at it; and after them: it needs it.
		let (mut keys_off, mut keys_on) = (Vec::new(), Vec::new());
		self.references(&gone, &mut keys_off, &mut keys_on)?;
		self.foreign_keys(&gone, &mut keys_off, &mut keys_on)?;
		let (mut checks_off, mut checks_on) = (Vec::new(), Vec::new());
		self.checks(&mut checks_off, &mut checks_on)?;
		let (mut defaults_off, mut defaults_on) = (Vec::new(), Vec::new());
		self.defaults(&mut defaults_off, &mut defaults_on)?;
		let mut steps = keys_off;
		steps.append(&mut checks_off);
		steps.append(&mut defaults_off);
		steps.append(&mut before);
		self.change_columns(&mut steps)?;
		steps.append(&mut defaults_on);
		steps.append(&mut after);
		steps.append(&mut checks_on);
		steps.append(&mut keys_on);
		self.descriptions(&mut steps);
		self.table_itself(&mut steps);
		Ok(steps)
	}

	/// Returns the key columns of each unique index that goes, even for a moment.
	fn indexes(&self, before: &mut Vec<String>, after: &mut Vec<String>) -> Result<Vec<Vec<String>>, TableScriptError> {
		let clustered = |i: &TableIndex| matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore);
		let (mut drops, mut makes, mut gone) = (Vec::new(), Vec::new(), Vec::new());
		let mut only_names = Vec::new();
		let drop_sql = |i: &TableIndex| -> Result<String, QuoteError> {
			Ok(if i.primary_key || i.unique_constraint {
				format!("ALTER TABLE {} DROP CONSTRAINT {};", self.table, q(&i.name)?)
			} else {
				format!("DROP INDEX {} ON {};", q(&i.name)?, self.table)
			})
		};
		for old in &self.was.indexes {
			let at = self
				.design
				.from
				.indexes
				.iter()
				.position(|n| n.as_deref() == Some(old.name.as_str()));
			let new = at.map(|at| &self.now.indexes[at]);
			if let Some(new) = new {
				let mut then = self.index_then(old);
				then.name.clone_from(&new.name);
				let switched = then.disabled != new.disabled;
				then.disabled = new.disabled;
				if then == *new && !self.index_busy(old) {
					if switched {
						only_names.push(format!(
							"ALTER INDEX {} ON {} {};",
							q(&old.name)?,
							self.table,
							if new.disabled { "DISABLE" } else { "REBUILD" }
						));
					}
					if old.name != new.name {
						only_names.push(rename(&format!("{}.{}", self.table, q(&old.name)?), &new.name, "INDEX"));
					}
					continue;
				}
				makes.push(new);
			}
			if new.is_some() && old.kind == IndexKind::Other {
				return Err(TableScriptError::Unsupported(format!(
					"the index {} again, which would have to go for a moment",
					old.name
				)));
			}
			if old.unique || old.primary_key || old.unique_constraint {
				gone.push(old.keys.iter().map(|(n, _)| n.clone()).collect());
			}
			drops.push(old);
		}
		makes.extend(
			self
				.now
				.indexes
				.iter()
				.zip(&self.design.from.indexes)
				.filter(|(_, from)| from.is_none())
				.map(|(i, _)| i),
		);
		// The clustered one last away and first there: the others are built on it.
		drops.sort_by_key(|i| clustered(i));
		makes.sort_by_key(|i| !clustered(i));
		for i in drops {
			before.push(drop_sql(i)?);
		}
		// `ON` is written for each, whatever the table is on by then; a new index without a place goes to the table's.
		let nowhere = Storage::default();
		for i in makes {
			let text = if i.primary_key || i.unique_constraint {
				format!("ALTER TABLE {} ADD {};", self.table, constraint_sql(i, &nowhere)?)
			} else {
				index_sql(i, &self.table, &nowhere)?
					.ok_or_else(|| TableScriptError::Unsupported("XML and spatial indexes".into()))?
			};
			after.push(if i.filter.is_some() { self.late(text) } else { text });
			if i.disabled {
				after.push(format!("ALTER INDEX {} ON {} DISABLE;", q(&i.name)?, self.table));
			}
		}
		after.append(&mut only_names);
		Ok(gone)
	}

	fn key_goes(&self, key: &ForeignKey, gone: &[Vec<String>]) -> bool {
		self.uses_busy(key.referenced_columns.iter().map(String::as_str), true)
			|| gone
				.iter()
				.any(|g| g.len() == key.referenced_columns.len() && g.iter().all(|c| key.referenced_columns.contains(c)))
	}

	/// Foreign keys of other tables that point here.
	fn references(
		&self,
		gone: &[Vec<String>],
		off: &mut Vec<String>,
		on: &mut Vec<String>,
	) -> Result<(), TableScriptError> {
		for Reference { schema, table, key } in &self.design.references {
			if self.key_goes(key, gone) {
				let table = two_part(schema, table)?;
				off.push(format!("ALTER TABLE {table} DROP CONSTRAINT {};", q(&key.name)?));
				on.push(foreign_key_sql(&self.key_then(key, false), &table)?);
			}
		}
		Ok(())
	}

	fn foreign_keys(
		&self,
		gone: &[Vec<String>],
		off: &mut Vec<String>,
		on: &mut Vec<String>,
	) -> Result<(), TableScriptError> {
		let mut makes = Vec::new();
		for old in &self.was.foreign_keys {
			let at = self
				.design
				.from
				.foreign_keys
				.iter()
				.position(|n| n.as_deref() == Some(old.name.as_str()));
			let new = at.map(|at| &self.now.foreign_keys[at]);
			if let Some(new) = new {
				let mut then = self.key_then(old, true);
				then.name.clone_from(&new.name);
				let busy =
					self.uses_busy(old.columns.iter().map(String::as_str), true) || (self.own(old) && self.key_goes(old, gone));
				let trust = (then.disabled, then.not_trusted) != (new.disabled, new.not_trusted);
				(then.disabled, then.not_trusted) = (new.disabled, new.not_trusted);
				if then == *new && !busy {
					if trust {
						on.push(self.trust(&old.name, new.disabled, new.not_trusted)?);
					}
					if old.name != new.name {
						on.push(rename(&two_part(&self.was.schema, &old.name)?, &new.name, "OBJECT"));
					}
					continue;
				}
				makes.push(new);
			}
			off.push(format!("ALTER TABLE {} DROP CONSTRAINT {};", self.table, q(&old.name)?));
		}
		let new = self.now.foreign_keys.iter().zip(&self.design.from.foreign_keys);
		makes.extend(new.filter(|(_, from)| from.is_none()).map(|(f, _)| f));
		for key in makes {
			on.push(foreign_key_sql(key, &self.table)?.replace('\n', "\n\t"));
		}
		Ok(())
	}

	/// A constraint on or off, its old rows looked at or not.
	fn trust(&self, name: &str, disabled: bool, not_trusted: bool) -> Result<String, QuoteError> {
		Ok(format!(
			"ALTER TABLE {} {}CONSTRAINT {};",
			self.table,
			match (disabled, not_trusted) {
				(true, _) => "NOCHECK ",
				(false, true) => "WITH NOCHECK CHECK ",
				(false, false) => "WITH CHECK CHECK ",
			},
			q(name)?
		))
	}

	fn checks(&self, off: &mut Vec<String>, on: &mut Vec<String>) -> Result<(), TableScriptError> {
		let mut makes: Vec<&CheckConstraint> = Vec::new();
		for old in &self.was.checks {
			let at = self
				.design
				.from
				.checks
				.iter()
				.position(|n| n.as_deref() == Some(old.name.as_str()));
			let new = at.map(|at| &self.now.checks[at]);
			if let Some(new) = new {
				let mut then = old.clone();
				then.definition = self.translated(&then.definition);
				then.name.clone_from(&new.name);
				let trust = (then.disabled, then.not_trusted) != (new.disabled, new.not_trusted);
				(then.disabled, then.not_trusted) = (new.disabled, new.not_trusted);
				if then == *new && !self.in_the_way(&old.definition, false) {
					if trust {
						on.push(self.trust(&old.name, new.disabled, new.not_trusted)?);
					}
					if old.name != new.name {
						on.push(rename(&two_part(&self.was.schema, &old.name)?, &new.name, "OBJECT"));
					}
					continue;
				}
				makes.push(new);
			}
			off.push(format!("ALTER TABLE {} DROP CONSTRAINT {};", self.table, q(&old.name)?));
		}
		let new = self.now.checks.iter().zip(&self.design.from.checks);
		makes.extend(new.filter(|(_, from)| from.is_none()).map(|(c, _)| c));
		for check in makes {
			on.push(self.late(format!(
				"ALTER TABLE {} WITH {} ADD {};",
				self.table,
				if check.not_trusted { "NOCHECK" } else { "CHECK" },
				check_sql(check)?
			)));
			if check.disabled {
				on.push(self.trust(&check.name, true, true)?);
			}
		}
		Ok(())
	}

	fn defaults(&self, off: &mut Vec<String>, on: &mut Vec<String>) -> Result<(), TableScriptError> {
		for (old, fate) in self.was.columns.iter().zip(&self.columns) {
			let new = fate.map(|(at, fate)| (&self.now.columns[at], fate));
			let stays = new.and_then(|(c, _)| c.default.as_ref());
			let moves = !matches!(new, Some((_, Fate::Same | Fate::Widens)));
			if let Some((name, value)) = &old.default {
				match stays {
					Some((new_name, new_value)) if new_value == value && !moves => {
						if !new_name.is_empty() && new_name != name {
							on.push(rename(&two_part(&self.was.schema, name)?, new_name, "OBJECT"));
						}
						continue;
					}
					_ => off.push(format!("ALTER TABLE {} DROP CONSTRAINT {};", self.table, q(name)?)),
				}
			}
			if let (Some((new, fate)), Some((name, value))) = (new, stays)
				&& fate != Fate::Again
			{
				let name = if name.is_empty() {
					String::new()
				} else {
					format!("CONSTRAINT {} ", q(name)?)
				};
				on.push(format!(
					"ALTER TABLE {} ADD {name}DEFAULT {value} FOR {};",
					self.table,
					q(&new.name)?
				));
			}
		}
		Ok(())
	}

	fn change_columns(&self, steps: &mut Vec<String>) -> Result<(), TableScriptError> {
		let old = || self.was.columns.iter().zip(&self.columns);
		// Computed ones first: the others may be needed by them.
		let mut drops: Vec<&TableColumn> = old()
			.filter(|(_, f)| matches!(f, None | Some((_, Fate::Again))))
			.map(|(c, _)| c)
			.collect();
		drops.sort_by_key(|c| c.computed.is_none());
		for c in drops {
			steps.push(format!("ALTER TABLE {} DROP COLUMN {};", self.table, q(&c.name)?));
		}
		self.rename_columns(steps)?;
		for (c, fate) in old() {
			let Some((at, fate)) = *fate else { continue };
			if fate == Fate::Again {
				continue;
			}
			let new = &self.now.columns[at];
			let name = q(&new.name)?;
			let mut change = |what: &str| steps.push(format!("ALTER TABLE {} ALTER COLUMN {name} {what};", self.table));
			let typed = shape(c)? != shape(new)?;
			if typed {
				let sparse = if c.sparse && new.sparse { " SPARSE" } else { "" };
				change(&format!("{}{sparse}", shape(new)?));
			}
			if c.sparse != new.sparse {
				change(if new.sparse { "ADD SPARSE" } else { "DROP SPARSE" });
			}
			if c.rowguidcol != new.rowguidcol {
				change(if new.rowguidcol {
					"ADD ROWGUIDCOL"
				} else {
					"DROP ROWGUIDCOL"
				});
			}
			match &new.mask {
				Some(mask) if c.mask != new.mask || typed => {
					change(&format!("ADD MASKED WITH (FUNCTION = '{}')", mask.replace('\'', "''")));
				}
				None if c.mask.is_some() => change("DROP MASKED"),
				_ => {}
			}
		}
		// New ones in their order, those with a formula after what they are computed from.
		let again: BTreeSet<usize> = self
			.columns
			.iter()
			.flatten()
			.filter(|(_, f)| *f == Fate::Again)
			.map(|(at, _)| *at)
			.collect();
		let mut adds: Vec<&TableColumn> = self
			.now
			.columns
			.iter()
			.enumerate()
			.filter(|(at, _)| self.design.from.columns[*at].is_none() || again.contains(at))
			.map(|(_, c)| c)
			.collect();
		adds.sort_by_key(|c| c.computed.is_some());
		for c in adds {
			let text = format!("ALTER TABLE {} ADD {};", self.table, column_sql(c, true)?);
			steps.push(if c.computed.is_some() { self.late(text) } else { text });
		}
		Ok(())
	}

	/// Two columns can swap their names, so each gets one nobody has first when that could happen.
	fn rename_columns(&self, steps: &mut Vec<String>) -> Result<(), QuoteError> {
		let moving = |old: &str| {
			self
				.was
				.columns
				.iter()
				.zip(&self.columns)
				.any(|(c, f)| c.name == old && matches!(f, Some((_, f)) if *f != Fate::Again))
		};
		let names: Vec<(&str, &str)> = self
			.renamed
			.iter()
			.map(|(o, n)| (*o, *n))
			.filter(|(o, _)| moving(o))
			.collect();
		let taken = names
			.iter()
			.any(|(old, new)| names.iter().any(|(other, _)| other != old && low(other) == low(new)));
		let column = |name: &str| Ok::<_, QuoteError>(format!("{}.{}", self.table, q(name)?));
		if taken {
			for (at, (old, _)) in names.iter().enumerate() {
				steps.push(rename(&column(old)?, &format!("ssmw rename {at}"), "COLUMN"));
			}
			for (at, (_, new)) in names.iter().enumerate() {
				steps.push(rename(&column(&format!("ssmw rename {at}"))?, new, "COLUMN"));
			}
		} else {
			for (old, new) in names {
				steps.push(rename(&column(old)?, new, "COLUMN"));
			}
		}
		Ok(())
	}

	fn descriptions(&self, steps: &mut Vec<String>) {
		let about = Described::new(&self.was.schema, &self.was.name);
		steps.extend(about.change(None, self.was.description.as_deref(), self.now.description.as_deref()));
		for (at, new) in self.now.columns.iter().enumerate() {
			let was = self
				.was
				.columns
				.iter()
				.zip(&self.columns)
				.find(|(_, f)| matches!(f, Some((there, _)) if *there == at))
				.filter(|(_, f)| !matches!(f, Some((_, Fate::Again))))
				.and_then(|(c, _)| c.description.as_deref());
			steps.extend(about.change(Some(&new.name), was, new.description.as_deref()));
		}
	}

	fn table_itself(&self, steps: &mut Vec<String>) {
		let clustered = |t: &TableDefinition| {
			t.indexes
				.iter()
				.any(|i| matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore))
		};
		if self.was.compression != self.now.compression && !clustered(self.now) && !clustered(self.was) {
			steps.push(format!(
				"ALTER TABLE {} REBUILD WITH (DATA_COMPRESSION = {});",
				self.table,
				self.now.compression.as_deref().unwrap_or("NONE")
			));
		}
		if self.was.lock_escalation != self.now.lock_escalation {
			steps.push(format!(
				"ALTER TABLE {} SET (LOCK_ESCALATION = {});",
				self.table,
				self.now.lock_escalation.as_deref().unwrap_or("TABLE")
			));
		}
		if self.was.name != self.now.name {
			steps.push(rename(&self.table, &self.now.name, "OBJECT"));
		}
	}
}

fn rename(old: &str, new: &str, kind: &str) -> String {
	format!(
		"EXEC sys.sp_rename @objname = {}, @newname = {}, @objtype = '{kind}';",
		quote_string(old),
		quote_string(new)
	)
}

/// The descriptions of a table and its columns: the extended property `MS_Description`, as every tool keeps them.
pub(crate) struct Described {
	at: String,
}

impl Described {
	pub(crate) fn new(schema: &str, table: &str) -> Self {
		Self {
			at: format!(
				"@level0type = N'SCHEMA', @level0name = {}, @level1type = N'TABLE', @level1name = {}",
				quote_string(schema),
				quote_string(table)
			),
		}
	}

	pub(crate) fn change(&self, column: Option<&str>, was: Option<&str>, now: Option<&str>) -> Option<String> {
		let was = was.filter(|t| !t.is_empty());
		let now = now.filter(|t| !t.is_empty());
		if was == now {
			return None;
		}
		let mut place = self.at.clone();
		if let Some(column) = column {
			let _ = write!(
				place,
				", @level2type = N'COLUMN', @level2name = {}",
				quote_string(column)
			);
		}
		Some(match now {
			Some(text) => format!(
				"EXEC sys.{} @name = N'MS_Description', @value = {}, {place};",
				if was.is_some() {
					"sp_updateextendedproperty"
				} else {
					"sp_addextendedproperty"
				},
				quote_string(text)
			),
			None => format!("EXEC sys.sp_dropextendedproperty @name = N'MS_Description', {place};"),
		})
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::Storage;

	use super::*;

	fn primary() -> Storage {
		Storage {
			name: "PRIMARY".into(),
			partition_column: None,
		}
	}

	fn index(name: &str, kind: IndexKind, keys: &[&str]) -> TableIndex {
		TableIndex::new(name, kind, keys, primary())
	}

	fn table() -> TableDefinition {
		let mut t = TableDefinition::new_in("sales");
		t.name = "Customer".into();
		t.storage = primary();
		let mut id = TableColumn::plain("Id", "int");
		id.nullable = false;
		let mut name = TableColumn::plain("Name", "nvarchar(50)");
		name.default = Some(("DF_Name".into(), "(N'?')".into()));
		let mut short = TableColumn::plain("Short", "nvarchar(3)");
		short.computed = Some("(left([Name],(3)))".into());
		t.columns = vec![id, name, short, TableColumn::plain("Country", "char(2)")];
		let mut key = index("PK_Customer", IndexKind::Clustered, &["Id"]);
		(key.primary_key, key.unique) = (true, true);
		t.indexes = vec![
			key,
			index("IX_Name", IndexKind::Nonclustered, &["Name"]),
			index("IX_Short", IndexKind::Nonclustered, &["Short"]),
			index("IX_Country", IndexKind::Nonclustered, &["Country"]),
		];
		t.checks = vec![CheckConstraint {
			name: "CK_Name".into(),
			definition: "(len([Name])>(0))".into(),
			disabled: false,
			not_trusted: false,
			not_for_replication: false,
		}];
		t
	}

	fn reference() -> Reference {
		Reference {
			schema: "sales".into(),
			table: "Order".into(),
			key: ForeignKey {
				name: "FK_Order_Customer".into(),
				columns: vec!["CustomerId".into()],
				referenced_schema: "sales".into(),
				referenced_table: "Customer".into(),
				referenced_columns: vec!["Id".into()],
				on_delete: "CASCADE".into(),
				on_update: "NO_ACTION".into(),
				disabled: false,
				not_trusted: false,
				not_for_replication: false,
			},
		}
	}

	/// The statements between BEGIN TRANSACTION and COMMIT.
	fn steps(d: &TableDesign) -> Vec<String> {
		let script = design_script(d).expect("script");
		script
			.lines()
			.skip_while(|l| *l != "\tBEGIN TRANSACTION;")
			.skip(1)
			.take_while(|l| *l != "\tCOMMIT TRANSACTION;")
			.map(|l| l.trim_start().to_owned())
			.collect()
	}

	fn design() -> TableDesign {
		TableDesign::of(table(), vec![reference()])
	}

	#[test]
	fn nothing_to_do() {
		assert_eq!(design_script(&design()).as_deref(), Ok(""));
	}

	#[test]
	fn more_room_leaves_the_indexes_alone_but_not_what_is_computed() {
		let mut d = design();
		d.now.columns[1].set_type("nvarchar(200)", &[]).expect("type");
		assert_eq!(
			steps(&d),
			[
				"DROP INDEX [IX_Short] ON [sales].[Customer];",
				"ALTER TABLE [sales].[Customer] DROP COLUMN [Short];",
				"ALTER TABLE [sales].[Customer] ALTER COLUMN [Name] nvarchar(200) NULL;",
				"EXEC sys.sp_executesql N'ALTER TABLE [sales].[Customer] ADD [Short] AS (left([Name],(3)));';",
				"CREATE NONCLUSTERED INDEX [IX_Short] ON [sales].[Customer] ([Short] ASC) ON [PRIMARY];",
			]
		);
	}

	#[test]
	fn another_type_takes_what_uses_the_column_away_for_a_moment() {
		let mut d = design();
		d.now.columns[1].set_type("varchar(50)", &[]).expect("type");
		d.now.columns[1].nullable = false;
		assert_eq!(
			steps(&d),
			[
				"ALTER TABLE [sales].[Customer] DROP CONSTRAINT [CK_Name];",
				"ALTER TABLE [sales].[Customer] DROP CONSTRAINT [DF_Name];",
				"DROP INDEX [IX_Name] ON [sales].[Customer];",
				"DROP INDEX [IX_Short] ON [sales].[Customer];",
				"ALTER TABLE [sales].[Customer] DROP COLUMN [Short];",
				"ALTER TABLE [sales].[Customer] ALTER COLUMN [Name] varchar(50) NOT NULL;",
				"EXEC sys.sp_executesql N'ALTER TABLE [sales].[Customer] ADD [Short] AS (left([Name],(3)));';",
				"ALTER TABLE [sales].[Customer] ADD CONSTRAINT [DF_Name] DEFAULT (N'?') FOR [Name];",
				"CREATE NONCLUSTERED INDEX [IX_Name] ON [sales].[Customer] ([Name] ASC) ON [PRIMARY];",
				"CREATE NONCLUSTERED INDEX [IX_Short] ON [sales].[Customer] ([Short] ASC) ON [PRIMARY];",
				"EXEC sys.sp_executesql N'ALTER TABLE [sales].[Customer] WITH CHECK ADD CONSTRAINT [CK_Name] CHECK \
				 (len([Name])>(0));';",
			]
		);
	}

	#[test]
	fn a_key_goes_after_the_foreign_keys_that_point_at_it() {
		let mut d = design();
		d.now.columns[0].set_type("bigint", &[]).expect("type");
		assert_eq!(
			steps(&d),
			[
				"ALTER TABLE [sales].[Order] DROP CONSTRAINT [FK_Order_Customer];",
				"ALTER TABLE [sales].[Customer] DROP CONSTRAINT [PK_Customer];",
				"ALTER TABLE [sales].[Customer] ALTER COLUMN [Id] bigint NOT NULL;",
				"ALTER TABLE [sales].[Customer] ADD CONSTRAINT [PK_Customer] PRIMARY KEY CLUSTERED ([Id] ASC) ON [PRIMARY];",
				"ALTER TABLE [sales].[Order] WITH CHECK ADD CONSTRAINT [FK_Order_Customer] FOREIGN KEY ([CustomerId]) \
				 REFERENCES [sales].[Customer] ([Id]) ON DELETE CASCADE;",
			]
		);
	}

	#[test]
	fn names_change_places() {
		let mut d = design();
		d.rename_column(0, "x");
		d.rename_column(3, "Id");
		d.rename_column(0, "Country");
		d.now.name = "Client".into();
		assert_eq!(
			steps(&d),
			[
				"EXEC sys.sp_rename @objname = N'[sales].[Customer].[Country]', @newname = N'ssmw rename 0', @objtype = 'COLUMN';",
				"EXEC sys.sp_rename @objname = N'[sales].[Customer].[Id]', @newname = N'ssmw rename 1', @objtype = 'COLUMN';",
				"EXEC sys.sp_rename @objname = N'[sales].[Customer].[ssmw rename 0]', @newname = N'Id', @objtype = 'COLUMN';",
				"EXEC sys.sp_rename @objname = N'[sales].[Customer].[ssmw rename 1]', @newname = N'Country', @objtype = 'COLUMN';",
				"EXEC sys.sp_rename @objname = N'[sales].[Customer]', @newname = N'Client', @objtype = 'OBJECT';",
			]
		);
	}

	#[test]
	fn new_parts_gone_parts_and_descriptions() {
		let mut d = design();
		let mut phone = TableColumn::plain("Phone", "varchar(20)");
		phone.description = Some("Mobile".into());
		phone.default = Some((String::new(), "('')".into()));
		d.add_column(phone);
		assert_eq!(d.remove_column(3), ["IX_Country"]);
		d.now.indexes[1].name = "IX_New".into();
		d.now.indexes[1].disabled = true;
		d.now.checks[0].disabled = true;
		d.now.checks[0].not_trusted = true;
		d.now.description = Some("People".into());
		assert_eq!(
			steps(&d.named()),
			[
				"DROP INDEX [IX_Country] ON [sales].[Customer];",
				"ALTER TABLE [sales].[Customer] DROP COLUMN [Country];",
				"ALTER TABLE [sales].[Customer] ADD [Phone] varchar(20) NULL CONSTRAINT [DF_Customer_Phone] DEFAULT ('');",
				"ALTER INDEX [IX_Name] ON [sales].[Customer] DISABLE;",
				"EXEC sys.sp_rename @objname = N'[sales].[Customer].[IX_Name]', @newname = N'IX_New', @objtype = 'INDEX';",
				"ALTER TABLE [sales].[Customer] NOCHECK CONSTRAINT [CK_Name];",
				"EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'People', @level0type = N'SCHEMA', \
				 @level0name = N'sales', @level1type = N'TABLE', @level1name = N'Customer';",
				"EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'Mobile', @level0type = N'SCHEMA', \
				 @level0name = N'sales', @level1type = N'TABLE', @level1name = N'Customer', @level2type = N'COLUMN', \
				 @level2name = N'Phone';",
			]
		);
	}

	#[test]
	fn a_new_table() {
		let mut d = TableDesign::new_in("dbo");
		d.now.name = "Note".into();
		let mut id = TableColumn::plain("Id", "int");
		id.identity = Some(("1".into(), "1".into()));
		d.add_column(id);
		d.set_in_key(0, true);
		let script = design_script(&d.named()).expect("script");
		assert!(
			script.contains(
				"CREATE TABLE [dbo].[Note] (\n\t[Id] int IDENTITY(1, 1) NOT NULL,\n\tCONSTRAINT [PK_Note] PRIMARY KEY \
				 CLUSTERED ([Id] ASC)\n);\nGO"
			),
			"{script}"
		);
	}
}
