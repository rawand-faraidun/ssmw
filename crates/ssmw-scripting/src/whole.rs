//! Generate Scripts: a database, or some of it, as one script that makes it again. The caller reads one part after the
//! other and hands it over; what comes out is in an order that runs: what others need first, then the rows, then
//! triggers, foreign keys and permissions.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use ssmw_domain::metadata::{ModuleDefinition, Storage, TableDefinition};
use ssmw_domain::outline::{GrantState, Granted, GrantedOn, Outline, Part, PartKind, PartText};
use ssmw_tsql::{QuoteError, comment_text, quote_ident, quote_string};

use crate::maintenance::use_database;
use crate::module::{ModuleKind, ScriptAs, script_module};
use crate::table::{create_table, foreign_key_sql, q, two_part};

/// Structure, rows or both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rows {
	#[default]
	Without,
	With,
	Only,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "the boxes of the page, each on its own")]
pub struct Choices {
	pub rows: Rows,
	/// `USE [database]` at the start.
	pub use_database: bool,
	/// Everything chosen is dropped first.
	pub drop_first: bool,
	/// Leaves alone what is there already.
	pub if_missing: bool,
	pub indexes: bool,
	pub foreign_keys: bool,
	pub permissions: bool,
	pub descriptions: bool,
	/// Filegroups and partitions as they are here; without it everything goes to the default filegroup.
	pub storage: bool,
}

impl Default for Choices {
	fn default() -> Self {
		Self {
			rows: Rows::Without,
			use_database: true,
			drop_first: false,
			if_missing: false,
			indexes: true,
			foreign_keys: true,
			permissions: true,
			descriptions: true,
			storage: false,
		}
	}
}

/// What was read about one part.
#[derive(Debug, Clone)]
pub enum Fetched {
	Table(Box<TableDefinition>),
	Module(ModuleDefinition),
	/// Script As CREATE, as the server wrote it.
	Script(String),
	/// All there is to know is in the outline.
	Known,
	/// It can't be read, and why.
	Failed(String),
}

/// One part's script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Piece {
	index: usize,
	drop: String,
	/// In the order of the parts.
	make: String,
	/// After all rows.
	after: String,
}

/// A database's script, put together part by part.
#[derive(Debug, Clone)]
pub struct Whole {
	outline: Outline,
	choices: Choices,
	order: Vec<usize>,
	circle: bool,
	pieces: Vec<Piece>,
	tables: Vec<TableDefinition>,
	left_out: Vec<(String, String)>,
}

/// `USE …; GO` at the start, which scripts of one object have.
pub(crate) fn without_use(script: &str) -> &str {
	match script.split_once("\nGO\n") {
		Some((first, rest)) if first.starts_with("USE ") && !first.contains('\n') => rest,
		_ => script,
	}
}

/// An expression that is true when the part is there.
fn is_there(part: &Part) -> Result<String, QuoteError> {
	let name = quote_string(&part.name);
	let full = match &part.schema {
		Some(schema) => quote_string(&two_part(schema, &part.name)?),
		None => name.clone(),
	};
	let listed = |view: &str, more: &str| format!("EXISTS (SELECT 1 FROM sys.{view} WHERE name = {name}{more})");
	Ok(match part.kind {
		PartKind::Schema => format!("SCHEMA_ID({name}) IS NOT NULL"),
		PartKind::Role | PartKind::User => format!("DATABASE_PRINCIPAL_ID({name}) IS NOT NULL"),
		PartKind::PartitionFunction => listed("partition_functions", ""),
		PartKind::PartitionScheme => listed("partition_schemes", ""),
		PartKind::XmlSchemas => listed(
			"xml_schema_collections",
			&format!(
				" AND schema_id = SCHEMA_ID({})",
				quote_string(part.schema.as_deref().unwrap_or("dbo"))
			),
		),
		PartKind::Type => format!("TYPE_ID({full}) IS NOT NULL"),
		PartKind::DatabaseTrigger => listed("triggers", " AND parent_class = 0"),
		_ => format!("OBJECT_ID({full}) IS NOT NULL"),
	})
}

/// `script`, unless `there`. A batch can't be inside an IF, so the connection runs nothing until the end of it.
fn unless(there: &str, script: &str) -> String {
	format!("IF {there} SET NOEXEC ON;\nGO\n{script}SET NOEXEC OFF;\nGO\n")
}

/// The statements that take a part away, when it is there.
pub(crate) fn drop_part(part: &Part, table: Option<&TableDefinition>) -> Result<String, QuoteError> {
	let full = match &part.schema {
		Some(schema) => two_part(schema, &part.name)?,
		None => q(&part.name)?,
	};
	let what = match part.kind {
		PartKind::Schema => "SCHEMA",
		PartKind::Role => "ROLE",
		PartKind::User => "USER",
		PartKind::Type => "TYPE",
		PartKind::Sequence => "SEQUENCE",
		PartKind::Synonym => "SYNONYM",
		PartKind::Function => "FUNCTION",
		PartKind::View => "VIEW",
		PartKind::Procedure => "PROCEDURE",
		PartKind::Trigger => "TRIGGER",
		PartKind::DatabaseTrigger => return Ok(format!("DROP TRIGGER IF EXISTS {full} ON DATABASE;\nGO\n")),
		PartKind::PartitionFunction => {
			return Ok(format!("IF {} DROP PARTITION FUNCTION {full};\nGO\n", is_there(part)?));
		}
		PartKind::PartitionScheme => {
			return Ok(format!("IF {} DROP PARTITION SCHEME {full};\nGO\n", is_there(part)?));
		}
		PartKind::XmlSchemas => {
			return Ok(format!(
				"IF {} DROP XML SCHEMA COLLECTION {full};\nGO\n",
				is_there(part)?
			));
		}
		PartKind::Table => {
			let mut out = String::new();
			if table.is_some_and(|t| t.system_versioned) {
				let _ = writeln!(
					out,
					"IF OBJECTPROPERTY(OBJECT_ID({}), 'TableTemporalType') = 2 ALTER TABLE {full} SET (SYSTEM_VERSIONING = \
					 OFF);\nGO",
					quote_string(&full)
				);
			}
			let _ = writeln!(out, "DROP TABLE IF EXISTS {full};\nGO");
			if let Some(history) = table.and_then(|t| t.history.as_ref()) {
				let _ = writeln!(
					out,
					"DROP TABLE IF EXISTS {};\nGO",
					two_part(&history.schema, &history.name)?
				);
			}
			return Ok(out);
		}
	};
	Ok(format!("DROP {what} IF EXISTS {full};\nGO\n"))
}

/// What isn't scripted anywhere else.
pub(crate) fn known(part: &Part) -> Result<String, QuoteError> {
	let name = match &part.schema {
		Some(schema) => two_part(schema, &part.name)?,
		None => q(&part.name)?,
	};
	Ok(match &part.text {
		Some(PartText::Xml(text)) => format!("CREATE XML SCHEMA COLLECTION {name} AS {};\nGO\n", quote_string(text)),
		Some(PartText::Function {
			type_sql,
			right,
			values,
		}) => {
			let values: Vec<String> = values.iter().map(|(value, kind)| boundary(value, kind)).collect();
			format!(
				"CREATE PARTITION FUNCTION {name} ({type_sql}) AS RANGE {} FOR VALUES ({});\nGO\n",
				if *right { "RIGHT" } else { "LEFT" },
				values.join(", ")
			)
		}
		Some(PartText::Scheme { function, filegroups }) => {
			let groups = filegroups.iter().map(|g| q(g)).collect::<Result<Vec<_>, _>>()?;
			format!(
				"CREATE PARTITION SCHEME {name} AS PARTITION {} TO ({});\nGO\n",
				q(function)?,
				groups.join(", ")
			)
		}
		None => String::new(),
	})
}

/// A value between two partitions.
fn boundary(value: &str, kind: &str) -> String {
	let plain = !value.is_empty()
		&& value
			.chars()
			.all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'));
	match kind {
		"binary" | "varbinary" if value.starts_with("0x") && value[2..].chars().all(|c| c.is_ascii_hexdigit()) => {
			value.to_owned()
		}
		"int" | "bigint" | "smallint" | "tinyint" | "bit" | "decimal" | "numeric" | "float" | "real" | "money"
		| "smallmoney"
			if plain =>
		{
			value.to_owned()
		}
		_ => quote_string(value),
	}
}

pub(crate) fn module_kind(kind: PartKind) -> Option<ModuleKind> {
	Some(match kind {
		PartKind::Function => ModuleKind::Function,
		PartKind::View => ModuleKind::View,
		PartKind::Procedure => ModuleKind::Procedure,
		PartKind::Trigger => ModuleKind::Trigger,
		PartKind::DatabaseTrigger => ModuleKind::DatabaseTrigger,
		_ => return None,
	})
}

pub(crate) fn grant(granted: &Granted) -> Result<String, QuoteError> {
	let on = match &granted.on {
		GrantedOn::Database => String::new(),
		GrantedOn::Schema(schema) => format!(" ON SCHEMA::{}", quote_ident(schema)?),
		GrantedOn::Object { schema, name, column } => {
			let column = match column {
				Some(c) => format!(" ({})", quote_ident(c)?),
				None => String::new(),
			};
			format!(" ON OBJECT::{}{column}", two_part(schema, name)?)
		}
	};
	let (verb, tail) = match granted.state {
		GrantState::Grant => ("GRANT", ""),
		GrantState::WithGrantOption => ("GRANT", " WITH GRANT OPTION"),
		GrantState::Deny => ("DENY", ""),
	};
	// Words and spaces: the server's own names.
	let permission: String = granted
		.permission
		.chars()
		.filter(|c| c.is_ascii_alphabetic() || *c == ' ')
		.collect();
	Ok(format!(
		"{verb} {permission}{on} TO {}{tail};",
		quote_ident(&granted.to)?
	))
}

impl Whole {
	/// `chosen`: indexes into the outline's parts.
	pub fn new(outline: Outline, chosen: &BTreeSet<usize>, choices: Choices) -> Self {
		let wanted: BTreeSet<usize> = chosen
			.iter()
			.copied()
			.filter(|i| {
				outline.parts.get(*i).is_some_and(|p| {
					let place = matches!(p.kind, PartKind::PartitionFunction | PartKind::PartitionScheme);
					(choices.storage || !place) && (choices.rows != Rows::Only || p.kind == PartKind::Table)
				})
			})
			.collect();
		let (order, circle) = outline.in_order(&wanted);
		Self {
			outline,
			choices,
			order,
			circle,
			pieces: Vec::new(),
			tables: Vec::new(),
			left_out: Vec::new(),
		}
	}

	/// The parts to read, in this order.
	pub fn order(&self) -> &[usize] {
		&self.order
	}

	pub fn part(&self, index: usize) -> Option<&Part> {
		self.outline.parts.get(index)
	}

	/// What isn't in the script, and why.
	pub fn left_out(&self) -> &[(String, String)] {
		&self.left_out
	}

	/// The tables whose rows belong into the script, those others point at first.
	pub fn tables(&self) -> Vec<TableDefinition> {
		if self.choices.rows == Rows::Without {
			return Vec::new();
		}
		by_keys(&self.tables)
	}

	pub fn add(&mut self, index: usize, fetched: Fetched) {
		let Some(part) = self.outline.parts.get(index).cloned() else {
			return;
		};
		match self.piece(index, &part, fetched) {
			Ok(piece) => self.pieces.push(piece),
			Err(why) => self.left_out.push((part.label(), why)),
		}
	}

	fn piece(&mut self, index: usize, part: &Part, fetched: Fetched) -> Result<Piece, String> {
		let named = |e: QuoteError| e.to_string();
		let mut piece = Piece {
			index,
			..Piece::default()
		};
		let table = match &fetched {
			Fetched::Table(t) => Some(&**t),
			_ => None,
		};
		if self.choices.drop_first {
			piece.drop = drop_part(part, table).map_err(named)?;
		}
		let script = match fetched {
			Fetched::Failed(why) => return Err(why),
			Fetched::Known => known(part).map_err(named)?,
			Fetched::Script(text) => without_use(&text).to_owned(),
			Fetched::Module(module) => {
				let kind = module_kind(part.kind).ok_or("not a module")?;
				let schema = part.schema.as_deref().unwrap_or("dbo");
				let text = script_module(
					ScriptAs::Create,
					kind,
					&self.outline.database,
					schema,
					&part.name,
					Some(&module),
				)
				.map_err(|e| e.to_string())?;
				without_use(&text).to_owned()
			}
			Fetched::Table(table) => {
				let table = self.trimmed(*table);
				let text = create_table(&TableDefinition {
					foreign_keys: Vec::new(),
					..table.clone()
				})
				.map_err(|e| e.to_string())?;
				if self.choices.foreign_keys {
					piece.after = self.foreign_keys(&table).map_err(named)?;
				}
				self.tables.push(table);
				text
			}
		};
		if self.choices.rows == Rows::Only {
			return Ok(Piece {
				index,
				..Piece::default()
			});
		}
		piece.make = if self.choices.if_missing {
			unless(&is_there(part).map_err(named)?, &script)
		} else {
			script
		};
		// They belong to their tables, and would run for the rows.
		if matches!(part.kind, PartKind::Trigger | PartKind::DatabaseTrigger) {
			piece.after = std::mem::take(&mut piece.make);
		}
		Ok(piece)
	}

	/// The table without what wasn't asked for.
	fn trimmed(&self, mut table: TableDefinition) -> TableDefinition {
		let c = &self.choices;
		if !c.storage {
			table.storage = Storage::default();
			table.text_image_space = None;
			for i in &mut table.indexes {
				i.storage = Storage::default();
			}
		}
		if !c.indexes {
			table.indexes.retain(|i| i.primary_key || i.unique_constraint);
		}
		if !c.descriptions {
			table.description = None;
			for column in &mut table.columns {
				column.description = None;
			}
		}
		table
	}

	fn foreign_keys(&self, table: &TableDefinition) -> Result<String, QuoteError> {
		let name = two_part(&table.schema, &table.name)?;
		let mut out = String::new();
		for key in &table.foreign_keys {
			let make = format!("{}\nGO\n", foreign_key_sql(key, &name)?);
			if self.choices.if_missing {
				let there = format!(
					"OBJECT_ID({}, N'F') IS NOT NULL",
					quote_string(&two_part(&table.schema, &key.name)?)
				);
				out.push_str(&unless(&there, &make));
			} else {
				out.push_str(&make);
			}
		}
		Ok(out)
	}

	/// `USE`, when it was asked for: how the script and each of its files begin.
	pub fn use_database(&self) -> String {
		if self.choices.use_database {
			use_database(&self.outline.database).unwrap_or_default()
		} else {
			String::new()
		}
	}

	/// Everything before the rows.
	pub fn head(&self) -> String {
		let mut out = self.use_database();
		if self.choices.rows == Rows::Only {
			// Rows come table by table; keys are checked once all are in.
			for t in &self.tables {
				out.push_str(&keys(t, false));
			}
			return out;
		}
		if self.circle {
			out.push_str(
				"-- Some of these need each other. Where SQL Server says that something is missing, run the script twice.\n",
			);
		}
		if self.choices.drop_first {
			for t in &self.tables {
				let _ = drop_keys(t, &mut out);
			}
			out.push_str(&self.members(false));
			for piece in self.pieces.iter().rev() {
				out.push_str(&piece.drop);
			}
		}
		for piece in &self.pieces {
			out.push_str(&piece.make);
		}
		out
	}

	/// Everything after them.
	pub fn tail(&self) -> String {
		let mut out = String::new();
		if self.choices.rows == Rows::Only {
			for t in &self.tables {
				out.push_str(&keys(t, true));
			}
		} else {
			// Foreign keys before triggers, as the pieces are ordered.
			for piece in &self.pieces {
				out.push_str(&piece.after);
			}
			out.push_str(&self.members(true));
			if self.choices.permissions {
				out.push_str(&self.permissions(None));
			}
		}
		for (name, why) in &self.left_out {
			let _ = writeln!(out, "-- Left out: {}: {}", comment_text(name), comment_text(why));
		}
		out
	}

	/// Puts the script's users and roles into their roles, or takes them out.
	fn members(&self, add: bool) -> String {
		let mut out = String::new();
		let has = |name: &str| {
			self.pieces.iter().any(|p| {
				let part = &self.outline.parts[p.index];
				matches!(part.kind, PartKind::User | PartKind::Role) && part.name == name
			})
		};
		for (role, member) in self.outline.members.iter().filter(|(_, member)| has(member)) {
			let (Ok(r), Ok(m)) = (quote_ident(role), quote_ident(member)) else {
				continue;
			};
			let _ = if add {
				writeln!(out, "ALTER ROLE {r} ADD MEMBER {m};")
			} else {
				writeln!(
					out,
					"IF IS_ROLEMEMBER({}, {}) = 1 ALTER ROLE {r} DROP MEMBER {m};",
					quote_string(role),
					quote_string(member)
				)
			};
		}
		if !out.is_empty() {
			out.push_str("GO\n");
		}
		out
	}

	/// The grants on what is in the script; `only`: on one part.
	fn permissions(&self, only: Option<usize>) -> String {
		let mut out = String::new();
		let has = |fits: &dyn Fn(&Part) -> bool| {
			self
				.pieces
				.iter()
				.filter(|p| only.is_none_or(|i| i == p.index))
				.any(|p| fits(&self.outline.parts[p.index]))
		};
		for g in &self.outline.granted {
			let wanted = match &g.on {
				GrantedOn::Database => {
					has(&|p| matches!(p.kind, PartKind::User | PartKind::Role) && only.is_none() && p.name == g.to)
				}
				GrantedOn::Schema(schema) => {
					has(&|p| p.kind == PartKind::Schema && p.name == *schema) || (only.is_none() && schema == "dbo")
				}
				GrantedOn::Object { schema, name, .. } => {
					has(&|p| p.schema.as_deref() == Some(schema.as_str()) && p.name == *name)
				}
			};
			if wanted && let Ok(line) = grant(g) {
				out.push_str(&line);
				out.push('\n');
			}
		}
		if !out.is_empty() {
			out.push_str("GO\n");
		}
		out
	}

	/// A file for each part: its name (`dbo.Order.Table.sql`) and its script, with its foreign keys and permissions.
	pub fn files(&self) -> Vec<(String, String)> {
		let mut out = Vec::new();
		if self.choices.rows == Rows::Only {
			return out;
		}
		for piece in &self.pieces {
			let part = &self.outline.parts[piece.index];
			let mut text = self.use_database();
			for more in [&piece.drop, &piece.make, &piece.after] {
				text.push_str(more);
			}
			if self.choices.permissions {
				text.push_str(&self.permissions(Some(piece.index)));
			}
			let name: String = part
				.label()
				.chars()
				.map(|c| {
					if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
						'_'
					} else {
						c
					}
				})
				.take(180)
				.collect();
			out.push((format!("{name}.{:?}.sql", part.kind), text));
		}
		out
	}
}

/// Drops the foreign keys of a table, so that the tables can go in any order.
pub(crate) fn drop_keys(table: &TableDefinition, out: &mut String) -> Result<(), QuoteError> {
	let name = two_part(&table.schema, &table.name)?;
	for key in &table.foreign_keys {
		let _ = writeln!(
			out,
			"IF OBJECT_ID({}, N'F') IS NOT NULL ALTER TABLE {name} DROP CONSTRAINT {};\nGO",
			quote_string(&two_part(&table.schema, &key.name)?),
			q(&key.name)?
		);
	}
	Ok(())
}

/// Stops SQL Server from checking a table's foreign keys, or has it check them all.
fn keys(table: &TableDefinition, check: bool) -> String {
	let mut out = String::new();
	let Ok(name) = two_part(&table.schema, &table.name) else {
		return out;
	};
	for key in table.foreign_keys.iter().filter(|k| !k.disabled) {
		let Ok(key_name) = q(&key.name) else { continue };
		let what = match (check, key.not_trusted) {
			(false, _) => "NOCHECK",
			(true, false) => "WITH CHECK CHECK",
			(true, true) => "CHECK",
		};
		let _ = writeln!(out, "ALTER TABLE {name} {what} CONSTRAINT {key_name};\nGO");
	}
	out
}

/// Tables others point at first.
pub(crate) fn by_keys(tables: &[TableDefinition]) -> Vec<TableDefinition> {
	let mut left: Vec<&TableDefinition> = tables.iter().collect();
	let mut out: Vec<TableDefinition> = Vec::new();
	while !left.is_empty() {
		let waits = |t: &TableDefinition| {
			t.foreign_keys.iter().any(|k| {
				left.iter().any(|o| {
					o.schema == k.referenced_schema && o.name == k.referenced_table && (o.schema != t.schema || o.name != t.name)
				})
			})
		};
		let next = left.iter().position(|t| !waits(t)).unwrap_or(0);
		out.push(left.remove(next).clone());
	}
	out
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::{ForeignKey, IndexKind, TableIndex};
	use ssmw_domain::outline::Part;

	use super::*;
	use crate::table::tests::{column, table};

	fn part(kind: PartKind, schema: Option<&str>, name: &str) -> Part {
		Part {
			kind,
			schema: schema.map(str::to_owned),
			name: name.into(),
			parent: None,
			rows: None,
			modified: None,
			text: None,
		}
	}

	fn module(text: &str) -> Fetched {
		Fetched::Module(ModuleDefinition {
			definition: Some(text.into()),
			ansi_nulls: true,
			quoted_identifier: true,
			clr: false,
			disabled: false,
			parent: None,
		})
	}

	fn shop(name: &str) -> TableDefinition {
		let mut t = table(vec![column("Id", "int")]);
		t.schema = "sales".into();
		t.name = name.into();
		t.storage.name = "PRIMARY".into();
		let mut key = TableIndex::new(&format!("PK_{name}"), IndexKind::Clustered, &["Id"], t.storage.clone());
		(key.unique, key.primary_key) = (true, true);
		t.indexes = vec![key];
		t.foreign_keys = Vec::new();
		t.checks = Vec::new();
		t
	}

	fn outline() -> Outline {
		let mut trigger = part(PartKind::Trigger, Some("sales"), "TR");
		trigger.parent = Some(("sales".into(), "Line".into()));
		let mut function = part(PartKind::PartitionFunction, None, "pf");
		function.text = Some(PartText::Function {
			type_sql: "date".into(),
			right: true,
			values: vec![("2026-01-01".into(), "date".into())],
		});
		Outline {
			database: "Shop".into(),
			parts: vec![
				part(PartKind::Schema, None, "sales"),
				function,
				part(PartKind::Table, Some("sales"), "Line"),
				part(PartKind::Table, Some("sales"), "Order"),
				part(PartKind::View, Some("sales"), "v"),
				trigger,
				part(PartKind::Role, None, "readers"),
			],
			needs: vec![(4, 3)],
			granted: vec![
				Granted {
					on: GrantedOn::Object {
						schema: "sales".into(),
						name: "Order".into(),
						column: Some("Id".into()),
					},
					state: GrantState::Deny,
					permission: "SELECT".into(),
					to: "readers".into(),
				},
				Granted {
					on: GrantedOn::Schema("sales".into()),
					state: GrantState::WithGrantOption,
					permission: "SELECT".into(),
					to: "readers".into(),
				},
			],
			members: vec![("readers".into(), "nobody here".into())],
			truncated: false,
		}
	}

	fn filled(choices: Choices) -> Whole {
		let mut whole = Whole::new(outline(), &(0..7).collect(), choices);
		let mut line = shop("Line");
		line.foreign_keys = vec![ForeignKey {
			name: "FK_Line_Order".into(),
			columns: vec!["Id".into()],
			referenced_schema: "sales".into(),
			referenced_table: "Order".into(),
			referenced_columns: vec!["Id".into()],
			on_delete: "CASCADE".into(),
			on_update: "NO_ACTION".into(),
			disabled: false,
			not_trusted: false,
			not_for_replication: false,
		}];
		for index in whole.order().to_vec() {
			let fetched = match index {
				0 => Fetched::Script("USE [Shop];\nGO\nCREATE SCHEMA [sales];\nGO\n".into()),
				1 => Fetched::Known,
				2 => Fetched::Table(Box::new(line.clone())),
				3 => Fetched::Table(Box::new(shop("Order"))),
				4 => module("CREATE VIEW sales.v AS SELECT Id FROM sales.[Order]"),
				5 => module("CREATE TRIGGER sales.TR ON sales.Line AFTER INSERT AS RETURN"),
				_ => Fetched::Failed("the definition is encrypted".into()),
			};
			whole.add(index, fetched);
		}
		whole
	}

	#[test]
	fn everything_in_an_order_that_runs() {
		let whole = filled(Choices {
			storage: true,
			..Choices::default()
		});
		insta::assert_snapshot!(format!("{}== rows\n{}", whole.head(), whole.tail()));
	}

	#[test]
	fn dropped_first_and_only_what_is_missing() {
		let whole = filled(Choices {
			drop_first: true,
			if_missing: true,
			permissions: false,
			..Choices::default()
		});
		insta::assert_snapshot!(format!("{}== rows\n{}", whole.head(), whole.tail()));
		let files = whole.files();
		assert_eq!(files.len(), 5, "the partition function belongs to the storage");
		assert_eq!(files[1].0, "sales.Line.Table.sql");
		assert!(files[1].1.contains("FK_Line_Order"));
	}

	#[test]
	fn rows_alone_leave_the_keys_unchecked_meanwhile() {
		let whole = filled(Choices {
			rows: Rows::Only,
			..Choices::default()
		});
		let names: Vec<String> = whole.tables().into_iter().map(|t| t.name).collect();
		assert_eq!(names, ["Order", "Line"]);
		assert!(!whole.head().contains("CREATE"));
		assert!(
			whole
				.head()
				.contains("ALTER TABLE [sales].[Line] NOCHECK CONSTRAINT [FK_Line_Order];")
		);
		assert!(
			whole
				.tail()
				.contains("ALTER TABLE [sales].[Line] WITH CHECK CHECK CONSTRAINT [FK_Line_Order];")
		);
	}
}
