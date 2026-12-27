//! Two databases side by side: which objects only one of them has, which differ, and a script that makes the right one
//! like the left one. Tables are changed in place, never made again.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ssmw_domain::design::{Reference, TableDesign, same_name};
use ssmw_domain::metadata::{ForeignKey, ModuleDefinition, Storage, TableDefinition, TableIndex};
use ssmw_domain::outline::{GrantedOn, Outline, Part, PartKind};
use ssmw_tsql::{QuoteError, comment_text, quote_ident, tokenize};

use crate::alter::design_script;
use crate::maintenance::use_database;
use crate::module::{ScriptAs, script_module, with_current_name};
use crate::table::{create_table, foreign_key_sql, two_part};
use crate::whole::{Choices, Fetched, Whole, drop_keys, drop_part, grant, known, module_kind, without_use};

/// What doesn't count as a difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "the boxes of the page, each on its own")]
pub struct Ignore {
	/// Spaces, line breaks and comments in views, procedures, functions and triggers.
	pub spaces: bool,
	/// Names of keys and constraints.
	pub names: bool,
	pub collations: bool,
	/// Filegroups and partitions.
	pub storage: bool,
	pub column_order: bool,
}

impl Default for Ignore {
	fn default() -> Self {
		Self {
			spaces: true,
			names: false,
			collations: true,
			storage: true,
			column_order: true,
		}
	}
}

/// How `Whole` begins the lines about what isn't in its script.
const LEFT_OUT: &str = "-- Left out: ";
const CIRCLE: &str =
	"-- Some of these need each other. Where SQL Server says that something is missing, run the script twice.\n";

/// One of the two databases, with what was read about its parts.
#[derive(Debug, Clone, Default)]
pub struct Side {
	pub outline: Outline,
	pub parts: BTreeMap<usize, Fetched>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Found {
	Different,
	OnlyLeft,
	OnlyRight,
	/// One of them can't be read.
	Unknown,
	Same,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compared {
	pub kind: PartKind,
	pub label: String,
	/// Its place in the outline of each side.
	pub left: Option<usize>,
	pub right: Option<usize>,
	pub found: Found,
	pub why: Option<String>,
}

/// The script, and what it leaves out with the reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sync {
	pub script: String,
	pub left_out: Vec<(String, String)>,
	/// What gets lost, and what may stop it: the object with the reason.
	pub warnings: Vec<(String, String)>,
}

/// `PK__Customer__A4AE64D8B1C2D3E4`: SQL Server made it up, so it is another one in every database.
fn made_up(name: &str) -> bool {
	let prefix = ["PK__", "UQ__", "DF__", "CK__", "FK__"]
		.iter()
		.any(|p| name.starts_with(p));
	prefix
		&& name.rsplit_once("__").is_some_and(|(_, end)| {
			matches!(end.len(), 8 | 16) && end.chars().all(|c| c.is_ascii_digit() || matches!(c, 'A'..='F'))
		})
}

/// A definition without what may differ, to be compared.
fn plain(definition: &str, ignore: Ignore) -> String {
	let mut out = String::with_capacity(definition.len());
	if ignore.spaces {
		let tokens = tokenize(definition).filter(|t| !t.kind.is_trivia());
		for (at, token) in tokens.enumerate() {
			let text = token.text(definition);
			if at > 0 {
				out.push(' ');
			}
			if at == 0 {
				out.push_str(&text.to_uppercase());
			} else {
				out.push_str(text);
			}
		}
		// The way it was made isn't part of it; one semicolon more at the end isn't either.
		let text = out
			.strip_prefix("CREATE OR ALTER ")
			.map(|rest| format!("CREATE {rest}"));
		let text = text.unwrap_or(out);
		return text.trim_end_matches([';', ' ']).to_owned();
	}
	for line in definition.trim().lines() {
		out.push_str(line.trim_end());
		out.push('\n');
	}
	out
}

fn module_name(part: &Part) -> Result<String, QuoteError> {
	match (&part.schema, part.kind) {
		(Some(schema), kind) if kind != PartKind::DatabaseTrigger => two_part(schema, &part.name),
		_ => quote_ident(&part.name),
	}
}

fn same_module(part: &Part, a: &ModuleDefinition, b: &ModuleDefinition, ignore: Ignore) -> Result<bool, String> {
	let name = module_name(part).map_err(|e| e.to_string())?;
	let text = |m: &ModuleDefinition| {
		let definition = m.definition.as_deref().ok_or_else(|| {
			if m.clr {
				"its code is in an assembly".to_owned()
			} else {
				"its definition is encrypted, or hidden from this login".to_owned()
			}
		})?;
		Ok::<_, String>(plain(&with_current_name(definition, &name), ignore))
	};
	let set = |m: &ModuleDefinition| (m.ansi_nulls, m.quoted_identifier, m.disabled);
	Ok(text(a)? == text(b)? && set(a) == set(b))
}

/// `source` in the words of `target`: what is ignored is as it is there. What still differs is a difference.
#[allow(clippy::too_many_lines, reason = "one part of a table after the other")]
pub fn aligned(source: &TableDefinition, target: &TableDefinition, ignore: Ignore) -> TableDefinition {
	let mut now = source.clone();
	now.schema.clone_from(&target.schema);
	now.name.clone_from(&target.name);
	// Can't be changed for a table that is there, and says little.
	now.ansi_nulls = target.ansi_nulls;
	let either = |a: &str, b: &str| ignore.names || made_up(a) || made_up(b);
	let keys = |i: &TableIndex| i.keys.iter().map(|(n, d)| (n.to_lowercase(), *d)).collect::<Vec<_>>();
	let mut taken = BTreeSet::new();
	for index in &mut now.indexes {
		if !(index.primary_key || index.unique_constraint) {
			continue;
		}
		let fits = |t: &&TableIndex| {
			(index.primary_key, index.unique_constraint) == (t.primary_key, t.unique_constraint)
				&& (index.primary_key || keys(index) == keys(t))
				&& either(&index.name, &t.name)
				&& !taken.contains(&t.name)
		};
		if let Some(t) = target.indexes.iter().find(fits) {
			taken.insert(t.name.clone());
			index.name.clone_from(&t.name);
		}
	}
	let points = |k: &ForeignKey| {
		let low = |names: &[String]| names.iter().map(|n| n.to_lowercase()).collect::<Vec<_>>();
		(
			low(&k.columns),
			k.referenced_schema.to_lowercase(),
			k.referenced_table.to_lowercase(),
			low(&k.referenced_columns),
		)
	};
	for key in &mut now.foreign_keys {
		let fits = |t: &&ForeignKey| points(t) == points(key) && either(&key.name, &t.name) && !taken.contains(&t.name);
		if let Some(t) = target.foreign_keys.iter().find(fits) {
			taken.insert(t.name.clone());
			key.name.clone_from(&t.name);
		}
		if let Some(t) = target.foreign_keys.iter().find(|t| same_name(&t.name, &key.name)) {
			// How its rows came in, not how it is.
			key.not_trusted = t.not_trusted;
		}
	}
	for check in &mut now.checks {
		let fit = target
			.checks
			.iter()
			.find(|t| t.definition == check.definition && either(&check.name, &t.name) && !taken.contains(&t.name));
		if let Some(t) = fit {
			taken.insert(t.name.clone());
			check.name.clone_from(&t.name);
		}
		if let Some(t) = target.checks.iter().find(|t| same_name(&t.name, &check.name)) {
			check.not_trusted = t.not_trusted;
		}
	}
	for column in &mut now.columns {
		let Some(t) = target.columns.iter().find(|t| same_name(&t.name, &column.name)) else {
			if ignore.collations {
				column.collation = None;
			}
			continue;
		};
		if let (Some((name, _)), Some((there, _))) = (&mut column.default, &t.default)
			&& either(name, there)
		{
			name.clone_from(there);
		}
		if ignore.collations {
			column.collation.clone_from(&t.collation);
		}
	}
	if ignore.storage {
		now.storage = target.storage.clone();
		now.text_image_space.clone_from(&target.text_image_space);
		now.compression.clone_from(&target.compression);
		for index in &mut now.indexes {
			let there = target.indexes.iter().find(|t| same_name(&t.name, &index.name));
			index.storage = there.map_or_else(Storage::default, |t| t.storage.clone());
			if let Some(t) = there {
				index.compression.clone_from(&t.compression);
			}
		}
	}
	if ignore.column_order {
		let place = |name: &str| {
			target
				.columns
				.iter()
				.position(|t| same_name(&t.name, name))
				.unwrap_or(usize::MAX)
		};
		now.columns.sort_by_key(|c| place(&c.name));
	}
	// Lists without an order of their own.
	let order = |names: Vec<&String>, name: &str| names.iter().position(|n| same_name(n, name)).unwrap_or(usize::MAX);
	now
		.indexes
		.sort_by_key(|i| order(target.indexes.iter().map(|t| &t.name).collect(), &i.name));
	now
		.foreign_keys
		.sort_by_key(|i| order(target.foreign_keys.iter().map(|t| &t.name).collect(), &i.name));
	now
		.checks
		.sort_by_key(|i| order(target.checks.iter().map(|t| &t.name).collect(), &i.name));
	for index in &mut now.indexes {
		if let Some(t) = target.indexes.iter().find(|t| same_name(&t.name, &index.name)) {
			index.included.sort_by_key(|n| order(t.included.iter().collect(), n));
		}
	}
	now
}

fn same(part: &Part, other: &Part, a: &Fetched, b: &Fetched, ignore: Ignore) -> Result<bool, String> {
	Ok(match (a, b) {
		(Fetched::Failed(why), _) | (_, Fetched::Failed(why)) => return Err(why.clone()),
		(Fetched::Table(a), Fetched::Table(b)) => {
			if let Some(why) = a.unsupported.as_ref().or(b.unsupported.as_ref()) {
				return Err(why.clone());
			}
			aligned(a, b, ignore) == **b
		}
		(Fetched::Module(a), Fetched::Module(b)) => same_module(part, a, b, ignore)?,
		(Fetched::Script(a), Fetched::Script(b)) => without_use(a).trim() == without_use(b).trim(),
		(Fetched::Known, Fetched::Known) => part.text == other.text,
		_ => false,
	})
}

/// Whether two parts are the same thing: by kind and name, a trigger also by its table.
fn key(part: &Part) -> (PartKind, String, String) {
	(
		part.kind,
		part.schema.as_deref().unwrap_or_default().to_lowercase(),
		part.name.to_lowercase(),
	)
}

/// Everything both have, by kind and name.
pub fn compare(left: &Side, right: &Side, ignore: Ignore) -> Vec<Compared> {
	// Nothing in the script would stand on partitions that are ignored.
	let counts =
		|p: &Part| !(ignore.storage && matches!(p.kind, PartKind::PartitionFunction | PartKind::PartitionScheme));
	let index = |side: &Side| {
		let parts = side.outline.parts.iter().enumerate().filter(|(_, p)| counts(p));
		parts.map(|(i, p)| (key(p), i)).collect::<BTreeMap<_, _>>()
	};
	let (on_left, on_right) = (index(left), index(right));
	let all: BTreeSet<_> = on_left.keys().chain(on_right.keys()).cloned().collect();
	let missing = || Fetched::Failed("it wasn't read".to_owned());
	all
		.into_iter()
		.map(|key| {
			let (l, r) = (on_left.get(&key).copied(), on_right.get(&key).copied());
			let (found, why) = match (l, r) {
				(Some(l), Some(r)) => {
					let (a, b) = (&left.outline.parts[l], &right.outline.parts[r]);
					let (gone_a, gone_b) = (missing(), missing());
					let one = left.parts.get(&l).unwrap_or(&gone_a);
					let two = right.parts.get(&r).unwrap_or(&gone_b);
					if a.parent.as_ref().map(low) == b.parent.as_ref().map(low) {
						match same(a, b, one, two, ignore) {
							Ok(true) => (Found::Same, None),
							Ok(false) => (Found::Different, None),
							Err(why) => (Found::Unknown, Some(why)),
						}
					} else {
						(Found::Different, None)
					}
				}
				(Some(_), None) => (Found::OnlyLeft, None),
				_ => (Found::OnlyRight, None),
			};
			let part = l.map_or_else(
				|| &right.outline.parts[r.unwrap_or_default()],
				|l| &left.outline.parts[l],
			);
			Compared {
				kind: key.0,
				label: part.label(),
				left: l,
				right: r,
				found,
				why,
			}
		})
		.collect()
}

fn low(name: &(String, String)) -> (String, String) {
	(name.0.to_lowercase(), name.1.to_lowercase())
}

/// The scripts of one difference, left and right, to be shown beside each other.
pub fn texts(left: &Side, right: &Side, at: &Compared, ignore: Ignore) -> (String, String) {
	let table = |side: &Side, index: Option<usize>| match index.and_then(|i| side.parts.get(&i)) {
		Some(Fetched::Table(t)) => Some((**t).clone()),
		_ => None,
	};
	let bare = |mut t: TableDefinition| {
		if ignore.storage {
			t.storage = Storage::default();
			t.text_image_space = None;
			t.indexes.iter_mut().for_each(|i| i.storage = Storage::default());
		}
		t
	};
	let (one, two) = (table(left, at.left), table(right, at.right));
	let one = match (one, &two) {
		(Some(a), Some(b)) => Some(aligned(&a, b, ignore)),
		(a, _) => a,
	};
	let text = |side: &Side, index: Option<usize>, table: Option<TableDefinition>| -> String {
		let Some(index) = index else {
			return String::new();
		};
		if let Some(table) = table {
			let name = two_part(&table.schema, &table.name).unwrap_or_default();
			let mut out = match create_table(&TableDefinition {
				foreign_keys: Vec::new(),
				..bare(table.clone())
			}) {
				Ok(text) => text,
				Err(e) => return format!("-- {}\n", comment_text(&e.to_string())),
			};
			for key in &table.foreign_keys {
				if let Ok(text) = foreign_key_sql(key, &name) {
					let _ = writeln!(out, "{text}\nGO");
				}
			}
			return out;
		}
		let part = &side.outline.parts[index];
		match side.parts.get(&index) {
			Some(Fetched::Script(text)) => without_use(text).to_owned(),
			Some(Fetched::Known) => known(part).unwrap_or_default(),
			Some(Fetched::Module(m)) => {
				module(ScriptAs::Create, part, m).unwrap_or_else(|why| format!("-- {}\n", comment_text(&why)))
			}
			Some(Fetched::Failed(why)) => format!("-- {}\n", comment_text(why)),
			_ => String::new(),
		}
	};
	(text(left, at.left, one), text(right, at.right, two))
}

fn module(how: ScriptAs, part: &Part, definition: &ModuleDefinition) -> Result<String, String> {
	let kind = module_kind(part.kind).ok_or("not a module")?;
	let schema = part.schema.as_deref().unwrap_or("dbo");
	let text = script_module(how, kind, "x", schema, &part.name, Some(definition)).map_err(|e| e.to_string())?;
	Ok(without_use(&text).to_owned())
}

/// `CREATE SEQUENCE` as `ALTER`, which goes on where the sequence is. `None`: of another type, which has no `ALTER`.
fn sequence(left: &str, right: &str) -> Option<String> {
	let kind = |text: &str| {
		text
			.lines()
			.find(|l| l.trim_start().starts_with("AS "))
			.map(str::to_owned)
	};
	let left = without_use(left);
	if kind(left) != kind(without_use(right)) {
		return None;
	}
	let mut out = String::new();
	for line in left.lines() {
		let start = line.trim_start();
		if start.starts_with("AS ") || start.starts_with("START WITH ") {
			continue;
		}
		out.push_str(&line.replacen("CREATE SEQUENCE", "ALTER SEQUENCE", 1));
		out.push('\n');
	}
	Some(out)
}

/// The parts of the script, in the order in which they run.
#[derive(Default)]
struct Steps {
	/// Modules that go: they may stand on tables that change.
	drops_first: String,
	new: String,
	changed: String,
	/// Foreign keys and role members of what is new.
	tail: String,
	modules: String,
	granted: String,
	drops_last: String,
	left_out: Vec<(String, String)>,
	warnings: Vec<(String, String)>,
}

/// A script for the right database that makes the chosen differences go away.
#[allow(clippy::too_many_lines, reason = "the steps of the script in their order")]
pub fn sync(left: &Side, right: &Side, chosen: &[Compared], ignore: Ignore) -> Sync {
	let mut steps = Steps::default();
	let named = |e: QuoteError| e.to_string();
	let only_left = |module: bool| -> BTreeSet<usize> {
		let new = chosen
			.iter()
			.filter(|c| c.found == Found::OnlyLeft && c.kind.is_module() == module);
		new.filter_map(|c| c.left).collect()
	};
	let known_there = |name: &str| {
		let has = |side: &Side, fits: &dyn Fn(usize) -> bool| {
			side
				.outline
				.parts
				.iter()
				.enumerate()
				.any(|(i, p)| matches!(p.kind, PartKind::User | PartKind::Role) && same_name(&p.name, name) && fits(i))
		};
		let new = only_left(false);
		name.starts_with("db_")
			|| matches!(name, "public" | "dbo" | "guest")
			|| has(right, &|_| true)
			|| has(left, &|i| new.contains(&i))
	};

	// Everything new but the modules.
	let mut outline = left.outline.clone();
	outline.database.clone_from(&right.outline.database);
	outline
		.members
		.retain(|(role, member)| known_there(role) && known_there(member));
	let choices = Choices {
		use_database: false,
		permissions: false,
		storage: !ignore.storage,
		..Choices::default()
	};
	let mut whole = Whole::new(outline, &only_left(false), choices);
	for index in whole.order().to_vec() {
		let fetched = left.parts.get(&index).cloned();
		whole.add(
			index,
			fetched.unwrap_or_else(|| Fetched::Failed("it wasn't read".into())),
		);
	}
	steps.new = whole.head();
	steps.left_out.extend(whole.left_out().iter().cloned());
	// The lines about what is left out come once, at the end.
	let tail = whole.tail();
	for line in tail.lines().filter(|l| !l.starts_with(LEFT_OUT)) {
		steps.tail.push_str(line);
		steps.tail.push('\n');
	}

	// What changes.
	let changed = |module: bool| {
		chosen
			.iter()
			.filter(move |c| c.found == Found::Different && c.kind.is_module() == module)
	};
	for c in changed(false) {
		let (Some(l), Some(r)) = (c.left, c.right) else {
			continue;
		};
		let (Some(a), Some(b)) = (left.parts.get(&l), right.parts.get(&r)) else {
			continue;
		};
		match change(right, c, a, b, ignore, &mut steps.warnings) {
			Ok(text) => steps.changed.push_str(&text),
			Err(why) => steps.left_out.push((c.label.clone(), why)),
		}
	}

	// Modules in the order in which they need each other.
	let new = only_left(true);
	let mut wanted = new.clone();
	wanted.extend(changed(true).filter_map(|c| c.left));
	let (order, circle) = left.outline.in_order(&wanted);
	if circle {
		steps.modules.push_str(CIRCLE);
	}
	for index in order {
		let part = &left.outline.parts[index];
		let how = if new.contains(&index) {
			ScriptAs::Create
		} else {
			ScriptAs::Alter
		};
		let text = match left.parts.get(&index) {
			Some(Fetched::Module(m)) => module(how, part, m),
			Some(Fetched::Failed(why)) => Err(why.clone()),
			_ => Err("it wasn't read".to_owned()),
		};
		match text {
			Ok(text) => {
				steps.modules.push_str(&text);
				steps.modules.push_str(&enabled(part, left.parts.get(&index), right));
			}
			Err(why) => steps.left_out.push((part.label(), why)),
		}
	}

	// Permissions of what is new.
	let mut all_new = only_left(false);
	all_new.extend(&new);
	for g in &left.outline.granted {
		let mut parts = all_new.iter().map(|i| &left.outline.parts[*i]);
		let wanted = match &g.on {
			GrantedOn::Database => parts.any(|p| matches!(p.kind, PartKind::User | PartKind::Role) && p.name == g.to),
			GrantedOn::Schema(schema) => parts.any(|p| p.kind == PartKind::Schema && p.name == *schema),
			GrantedOn::Object { schema, name, .. } => {
				parts.any(|p| p.schema.as_deref() == Some(schema.as_str()) && p.name == *name)
			}
		};
		if !wanted {
			continue;
		}
		if !known_there(&g.to) {
			let what = format!("GRANT {}", g.permission);
			steps
				.left_out
				.push((what, format!("there is no user or role {} in the target", g.to)));
		} else if let Ok(line) = grant(g) {
			steps.granted.push_str(&line);
			steps.granted.push('\n');
		}
	}
	if !steps.granted.is_empty() {
		steps.granted.push_str("GO\n");
	}

	// What goes: what needs others before them.
	let gone: BTreeSet<usize> = chosen
		.iter()
		.filter(|c| c.found == Found::OnlyRight)
		.filter_map(|c| c.right)
		.collect();
	let (order, _) = right.outline.in_order(&gone);
	let table = |i: usize| match right.parts.get(&i) {
		Some(Fetched::Table(t)) => Some(&**t),
		_ => None,
	};
	for t in order.iter().filter_map(|i| table(*i)) {
		let _ = drop_keys(t, &mut steps.drops_last);
		steps.warnings.push((
			format!("{}.{}", t.schema, t.name),
			"The table is dropped with its rows.".to_owned(),
		));
	}
	for index in order.iter().rev() {
		let part = &right.outline.parts[*index];
		let to = if part.kind.is_module() {
			&mut steps.drops_first
		} else {
			&mut steps.drops_last
		};
		match drop_part(part, table(*index)).map_err(named) {
			Ok(text) => to.push_str(&text),
			Err(why) => steps.left_out.push((part.label(), why)),
		}
	}
	steps.write(&right.outline.database)
}

/// Turns a trigger on that is off in the right database only.
fn enabled(part: &Part, here: Option<&Fetched>, right: &Side) -> String {
	let off = |f: Option<&Fetched>| matches!(f, Some(Fetched::Module(m)) if m.disabled);
	let there = right.outline.parts.iter().position(|p| key(p) == key(part));
	if off(here) || !off(there.and_then(|i| right.parts.get(&i))) {
		return String::new();
	}
	let on = match &part.parent {
		Some((schema, name)) => two_part(schema, name),
		None => Ok("DATABASE".to_owned()),
	};
	match (module_name(part), on) {
		(Ok(name), Ok(on)) => format!("ENABLE TRIGGER {name} ON {on};\nGO\n"),
		_ => String::new(),
	}
}

impl Steps {
	fn write(self, database: &str) -> Sync {
		let body = [
			&self.drops_first,
			&self.new,
			&self.changed,
			&self.tail,
			&self.modules,
			&self.granted,
			&self.drops_last,
		];
		let mut script = use_database(database).unwrap_or_default();
		for (name, w) in &self.warnings {
			let _ = writeln!(script, "-- {}: {}", comment_text(name), comment_text(w));
		}
		for text in body {
			script.push_str(text);
		}
		for (name, why) in &self.left_out {
			let _ = writeln!(script, "-- Left out: {}: {}", comment_text(name), comment_text(why));
		}
		Sync {
			script,
			left_out: self.left_out,
			warnings: self.warnings,
		}
	}
}

/// The statements for something both have. Fails with the reason why there are none.
fn change(
	right: &Side,
	c: &Compared,
	a: &Fetched,
	b: &Fetched,
	ignore: Ignore,
	warnings: &mut Vec<(String, String)>,
) -> Result<String, String> {
	match (a, b) {
		(Fetched::Table(a), Fetched::Table(b)) => {
			let references = right.parts.values().filter_map(|p| match p {
				Fetched::Table(t) => Some(t),
				_ => None,
			});
			let references = references
				.flat_map(|t| {
					let here = t
						.foreign_keys
						.iter()
						.filter(|k| same_name(&k.referenced_schema, &b.schema) && same_name(&k.referenced_table, &b.name));
					here.map(|key| Reference {
						schema: t.schema.clone(),
						table: t.name.clone(),
						key: key.clone(),
					})
				})
				.filter(|r| !(same_name(&r.schema, &b.schema) && same_name(&r.table, &b.name)))
				.collect();
			let design = TableDesign::between((**b).clone(), aligned(a, b, ignore), references);
			if let Some(problem) = design.problems().into_iter().next() {
				return Err(problem);
			}
			let text = design_script(&design).map_err(|e| e.to_string())?;
			if text.is_empty() {
				return Err(
					"what differs can't be changed in a table that is there (the order of its columns, or how it is \
				            stored)"
						.to_owned(),
				);
			}
			warnings.extend(design.warnings().into_iter().map(|w| (c.label.clone(), w)));
			Ok(text)
		}
		(Fetched::Script(a), Fetched::Script(b)) => match c.kind {
			PartKind::Sequence => sequence(a, b).ok_or_else(|| "a sequence can't get another type".to_owned()),
			PartKind::Synonym => {
				let part = &right.outline.parts[c.right.unwrap_or_default()];
				let drop = drop_part(part, None).map_err(|e| e.to_string())?;
				Ok(format!("{drop}{}", without_use(a)))
			}
			_ => Err("SSMW doesn't change this kind of object: others may stand on it".to_owned()),
		},
		(Fetched::Failed(why), _) | (_, Fetched::Failed(why)) => Err(why.clone()),
		_ => Err("SSMW doesn't change this kind of object: others may stand on it".to_owned()),
	}
}

/// More pairs of lines than this aren't tried one by one.
const MOST_PAIRS: usize = 4_000_000;

/// Two texts line by line: the lines of both that belong together, `None` where one has no such line.
pub fn lines<'a>(left: &'a str, right: &'a str) -> Vec<(Option<&'a str>, Option<&'a str>)> {
	let (a, b): (Vec<&str>, Vec<&str>) = (left.lines().collect(), right.lines().collect());
	let start = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
	let end = a[start..]
		.iter()
		.rev()
		.zip(b[start..].iter().rev())
		.take_while(|(a, b)| a == b)
		.count();
	let (mid_a, mid_b) = (&a[start..a.len() - end], &b[start..b.len() - end]);
	let mut out: Vec<(Option<&str>, Option<&str>)> = a[..start].iter().map(|l| (Some(*l), Some(*l))).collect();
	// A run of lines only one has stands beside a run only the other has.
	let pair = |ones: &mut Vec<&'a str>, twos: &mut Vec<&'a str>, out: &mut Vec<_>| {
		for i in 0..ones.len().max(twos.len()) {
			out.push((ones.get(i).copied(), twos.get(i).copied()));
		}
		ones.clear();
		twos.clear();
	};
	let (mut ones, mut twos) = (Vec::new(), Vec::new());
	if mid_a.len().saturating_mul(mid_b.len()) > MOST_PAIRS {
		ones.extend_from_slice(mid_a);
		twos.extend_from_slice(mid_b);
	} else {
		// How long the longest common rest is from each pair of places on.
		let wide = mid_b.len() + 1;
		let mut rest = vec![0_u32; (mid_a.len() + 1) * wide];
		for i in (0..mid_a.len()).rev() {
			for j in (0..mid_b.len()).rev() {
				rest[i * wide + j] = if mid_a[i] == mid_b[j] {
					rest[(i + 1) * wide + j + 1] + 1
				} else {
					rest[(i + 1) * wide + j].max(rest[i * wide + j + 1])
				};
			}
		}
		let (mut i, mut j) = (0, 0);
		while i < mid_a.len() && j < mid_b.len() {
			if mid_a[i] == mid_b[j] {
				pair(&mut ones, &mut twos, &mut out);
				out.push((Some(mid_a[i]), Some(mid_b[j])));
				i += 1;
				j += 1;
			} else if rest[(i + 1) * wide + j] >= rest[i * wide + j + 1] {
				ones.push(mid_a[i]);
				i += 1;
			} else {
				twos.push(mid_b[j]);
				j += 1;
			}
		}
		ones.extend_from_slice(&mid_a[i..]);
		twos.extend_from_slice(&mid_b[j..]);
	}
	pair(&mut ones, &mut twos, &mut out);
	out.extend(a[a.len() - end..].iter().map(|l| (Some(*l), Some(*l))));
	out
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::{CheckConstraint, IndexKind, TableColumn};

	use super::*;

	fn part(kind: PartKind, name: &str) -> Part {
		Part {
			kind,
			schema: Some("dbo".into()),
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

	fn table(name: &str, columns: &[(&str, &str)], key: &str) -> TableDefinition {
		let mut t = TableDefinition::new_in("dbo");
		t.name = name.into();
		t.columns = columns.iter().map(|(n, ty)| TableColumn::plain(n, ty)).collect();
		t.columns[0].nullable = false;
		let mut index = TableIndex::new(key, IndexKind::Clustered, &[columns[0].0], Storage::default());
		index.primary_key = true;
		index.unique = true;
		t.indexes = vec![index];
		t
	}

	fn side(database: &str, parts: Vec<(Part, Fetched)>) -> Side {
		let mut out = Side::default();
		out.outline.database = database.into();
		for (i, (part, fetched)) in parts.into_iter().enumerate() {
			out.outline.parts.push(part);
			out.parts.insert(i, fetched);
		}
		out
	}

	fn both() -> (Side, Side) {
		let mut customer = table(
			"Customer",
			&[("Id", "int"), ("Name", "nvarchar(100)"), ("Country", "char(2)")],
			"PK__Customer__3214EC0712345678",
		);
		customer.columns[2].default = Some(("DF__Customer__Land__0A9D95DB".into(), "('IQ')".into()));
		let mut old = table(
			"customer",
			&[
				("Id", "int"),
				("Country", "char(2)"),
				("Name", "nvarchar(50)"),
				("Fax", "varchar(20)"),
			],
			"PK__Customer__3214EC07ABCDEF01",
		);
		old.columns[1].default = Some(("DF__Customer__Land__1B9D95DB".into(), "('IQ')".into()));
		let mut same = table("Same", &[("Id", "int")], "PK_Same");
		same.checks = vec![CheckConstraint {
			name: "CK__Same__Id__12345678".into(),
			definition: "([Id]>(0))".into(),
			disabled: false,
			not_trusted: false,
			not_for_replication: false,
		}];
		let mut same_too = same.clone();
		same_too.checks[0].name = "CK__Same__Id__87654321".into();
		same_too.checks[0].not_trusted = true;
		let boxed = |t: TableDefinition| Fetched::Table(Box::new(t));
		let mut left = side(
			"Dev",
			vec![
				(part(PartKind::Table, "Customer"), boxed(customer)),
				(part(PartKind::Table, "Same"), boxed(same)),
				(
					part(PartKind::Table, "New"),
					boxed(table("New", &[("Id", "int")], "PK_New")),
				),
				(
					part(PartKind::View, "Names"),
					module("create view dbo.Names as -- all\n\tselect Name, Country from dbo.Customer"),
				),
				(
					part(PartKind::View, "Spaces"),
					module("CREATE VIEW [dbo].[Spaces] AS SELECT 1 AS a;"),
				),
				(
					part(PartKind::Function, "Fresh"),
					module("CREATE FUNCTION dbo.Fresh() RETURNS int AS BEGIN RETURN 1 END"),
				),
				(
					part(PartKind::Sequence, "Numbers"),
					Fetched::Script(
						"USE [Dev];\nGO\nCREATE SEQUENCE [dbo].[Numbers]\n\tAS int\n\tSTART WITH 1\n\tINCREMENT BY 2;\nGO\n".into(),
					),
				),
				(
					part(PartKind::Type, "Email"),
					Fetched::Script("CREATE TYPE [dbo].[Email] FROM nvarchar(320);\nGO\n".into()),
				),
			],
		);
		// The view reads the function.
		left.outline.needs = vec![(3, 5)];
		let right = side(
			"Live",
			vec![
				(part(PartKind::Table, "customer"), boxed(old)),
				(part(PartKind::Table, "Same"), boxed(same_too)),
				(
					part(PartKind::Table, "Old"),
					boxed(table("Old", &[("Id", "int")], "PK_Old")),
				),
				(
					part(PartKind::View, "Names"),
					module("CREATE VIEW dbo.Names AS SELECT Name FROM dbo.Customer"),
				),
				(
					part(PartKind::View, "Spaces"),
					module("CREATE OR ALTER VIEW dbo.Spaces\r\nAS /* one */\r\nSELECT 1 AS a"),
				),
				(
					part(PartKind::View, "OldView"),
					module("CREATE VIEW dbo.OldView AS SELECT Id FROM dbo.Old"),
				),
				(
					part(PartKind::Sequence, "Numbers"),
					Fetched::Script(
						"USE [Live];\nGO\nCREATE SEQUENCE [dbo].[Numbers]\n\tAS int\n\tSTART WITH 1\n\tINCREMENT BY 1;\nGO\n"
							.into(),
					),
				),
				(
					part(PartKind::Type, "Email"),
					Fetched::Script("CREATE TYPE [dbo].[Email] FROM nvarchar(256);\nGO\n".into()),
				),
			],
		);
		(left, right)
	}

	#[test]
	fn what_differs_is_found() {
		let (left, right) = both();
		let found = |ignore: Ignore| -> Vec<(String, Found)> {
			let all = compare(&left, &right, ignore).into_iter();
			all
				.map(|c| (c.label, c.found))
				.filter(|(_, f)| *f != Found::Same)
				.collect()
		};
		let of = |list: &[(&str, Found)]| list.iter().map(|(n, f)| ((*n).to_owned(), *f)).collect::<Vec<_>>();
		let mut expected = vec![
			("dbo.Email", Found::Different),
			("dbo.Numbers", Found::Different),
			("dbo.Customer", Found::Different),
			("dbo.New", Found::OnlyLeft),
			("dbo.Old", Found::OnlyRight),
			("dbo.Fresh", Found::OnlyLeft),
			("dbo.Names", Found::Different),
			("dbo.OldView", Found::OnlyRight),
		];
		assert_eq!(found(Ignore::default()), of(&expected));
		// With every space and comment, the other view differs too.
		expected.push(("dbo.Spaces", Found::Different));
		assert_eq!(
			found(Ignore {
				spaces: false,
				..Ignore::default()
			}),
			of(&expected)
		);
	}

	#[test]
	fn the_right_one_becomes_like_the_left_one() {
		let (left, right) = both();
		let all = compare(&left, &right, Ignore::default());
		let sync = sync(&left, &right, &all, Ignore::default());
		insta::assert_snapshot!(sync.script);
		assert_eq!(sync.left_out.len(), 1);
	}

	#[test]
	fn the_order_of_columns_is_said_but_not_changed() {
		let boxed = |t: TableDefinition| Fetched::Table(Box::new(t));
		let one = table("T", &[("Id", "int"), ("A", "int"), ("B", "int")], "PK_T");
		let two = table("T", &[("Id", "int"), ("B", "int"), ("A", "int")], "PK_T");
		let left = side("a", vec![(part(PartKind::Table, "T"), boxed(one))]);
		let right = side("b", vec![(part(PartKind::Table, "T"), boxed(two))]);
		assert_eq!(compare(&left, &right, Ignore::default())[0].found, Found::Same);
		let strict = Ignore {
			column_order: false,
			..Ignore::default()
		};
		let all = compare(&left, &right, strict);
		assert_eq!(all[0].found, Found::Different);
		let sync = sync(&left, &right, &all, strict);
		assert_eq!(sync.left_out.len(), 1, "{}", sync.script);
	}

	#[test]
	fn lines_beside_each_other() {
		let show = |a: &str, b: &str| {
			let pairs = lines(a, b).into_iter();
			pairs
				.map(|(a, b)| format!("{}|{}", a.unwrap_or("-"), b.unwrap_or("-")))
				.collect::<Vec<_>>()
				.join(" ")
		};
		assert_eq!(show("a\nb\nc", "a\nx\nc"), "a|a b|x c|c");
		assert_eq!(show("a\nc", "a\nb\nc\nd"), "a|a -|b c|c -|d");
		assert_eq!(show("a\nb\nc\nd", "b\nd\ne"), "a|- b|b c|- d|d -|e");
		assert_eq!(show("", "a"), "-|a");
		assert_eq!(show("same", "same"), "same|same");
	}

	#[test]
	fn names_sql_server_made() {
		assert!(made_up("PK__Customer__A4AE64D8B1C2D3E4"));
		assert!(made_up("DF__Order__Status__4BAC3F29"));
		assert!(!made_up("PK_Customer"));
		assert!(!made_up("DF__Order__Status__old"));
	}
}
