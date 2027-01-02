//! A database's objects as a whole: what there is, and what stands on what. Generate Scripts, Compare and the diagrams
//! start from it.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::objects::{ObjectKind, ObjectRef};

/// The kinds, in the order in which a new database gets them. Tables, views, functions and procedures need each
/// other: [`Outline::in_order`] sorts those by that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PartKind {
	User,
	Role,
	/// Can belong to one of those.
	Schema,
	PartitionFunction,
	PartitionScheme,
	XmlSchemas,
	Type,
	Sequence,
	Synonym,
	Table,
	Function,
	View,
	Procedure,
	Trigger,
	DatabaseTrigger,
}

impl PartKind {
	pub const ALL: [Self; 15] = [
		Self::User,
		Self::Role,
		Self::Schema,
		Self::PartitionFunction,
		Self::PartitionScheme,
		Self::XmlSchemas,
		Self::Type,
		Self::Sequence,
		Self::Synonym,
		Self::Table,
		Self::Function,
		Self::View,
		Self::Procedure,
		Self::Trigger,
		Self::DatabaseTrigger,
	];

	/// From `sys.objects.type`, or the letters of `sql/script/outline.sql` for what isn't an object.
	pub fn from_code(code: &str) -> Option<Self> {
		Some(match code.trim() {
			"SC" => Self::Schema,
			"RO" => Self::Role,
			"US" => Self::User,
			"PF" => Self::PartitionFunction,
			"PS" => Self::PartitionScheme,
			"XS" => Self::XmlSchemas,
			"TY" => Self::Type,
			"SO" => Self::Sequence,
			"SN" => Self::Synonym,
			"U" => Self::Table,
			"FN" | "FS" | "IF" | "TF" | "FT" | "AF" => Self::Function,
			"V" => Self::View,
			"P" | "PC" => Self::Procedure,
			"TR" | "TA" => Self::Trigger,
			"DT" => Self::DatabaseTrigger,
			_ => return None,
		})
	}

	/// What Object Explorer calls it; `None`: SSMW reads it with the outline.
	pub const fn object_kind(self) -> Option<ObjectKind> {
		Some(match self {
			Self::Schema => ObjectKind::Schema,
			Self::Role => ObjectKind::DatabaseRole,
			Self::User => ObjectKind::User,
			Self::PartitionFunction | Self::PartitionScheme | Self::XmlSchemas => return None,
			Self::Type => ObjectKind::Type,
			Self::Sequence => ObjectKind::Sequence,
			Self::Synonym => ObjectKind::Synonym,
			Self::Table => ObjectKind::Table,
			Self::Function => ObjectKind::Function,
			Self::View => ObjectKind::View,
			Self::Procedure => ObjectKind::StoredProcedure,
			Self::Trigger => ObjectKind::Trigger,
			Self::DatabaseTrigger => ObjectKind::DatabaseTrigger,
		})
	}

	/// Defined by a T-SQL text of its own.
	pub const fn is_module(self) -> bool {
		matches!(
			self,
			Self::Function | Self::View | Self::Procedure | Self::Trigger | Self::DatabaseTrigger
		)
	}

	/// Kinds whose order among themselves depends on who needs whom.
	const fn sorted_by_need(self) -> bool {
		matches!(self, Self::Table | Self::Function | Self::View | Self::Procedure)
	}
}

/// What isn't an object of `sys.objects` and has no script of its own elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartText {
	/// The XML schemas of a collection.
	Xml(String),
	/// A partition function: its type, whether a value belongs to the partition on its right, and the values as text
	/// with their type.
	Function {
		type_sql: String,
		right: bool,
		values: Vec<(String, String)>,
	},
	/// A partition scheme: its function and its filegroups.
	Scheme { function: String, filegroups: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
	pub kind: PartKind,
	pub schema: Option<String>,
	pub name: String,
	/// The table or view a trigger is on.
	pub parent: Option<(String, String)>,
	/// Rows of a table, as the catalog counts them.
	pub rows: Option<i64>,
	/// `2026-01-31 13:45:00`, the server's clock.
	pub modified: Option<String>,
	pub text: Option<PartText>,
}

impl Part {
	/// `schema.name`.
	pub fn label(&self) -> String {
		match &self.schema {
			Some(schema) => format!("{schema}.{}", self.name),
			None => self.name.clone(),
		}
	}

	/// Where the server finds it; `None`: everything about it is here.
	pub fn reference(&self, database: &str) -> Option<ObjectRef> {
		let kind = self.kind.object_kind()?;
		let (name, child) = match &self.parent {
			// A trigger is found below its table.
			Some((_, table)) => (table.clone(), Some(self.name.clone())),
			None => (self.name.clone(), None),
		};
		Some(ObjectRef {
			kind,
			database: Some(database.to_owned()),
			schema: self.schema.clone(),
			name: Some(name),
			child,
			object_id: None,
		})
	}
}

/// What a permission is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrantedOn {
	Database,
	Schema(String),
	Object {
		schema: String,
		name: String,
		column: Option<String>,
	},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrantState {
	Grant,
	WithGrantOption,
	Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Granted {
	pub on: GrantedOn,
	pub state: GrantState,
	/// `SELECT`, `VIEW DEFINITION`.
	pub permission: String,
	pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outline {
	pub database: String,
	pub parts: Vec<Part>,
	/// `(a, b)`: part `a` needs part `b`.
	pub needs: Vec<(u32, u32)>,
	pub granted: Vec<Granted>,
	/// Database roles and who is in them.
	pub members: Vec<(String, String)>,
	/// The database has more than was read.
	pub truncated: bool,
}

impl Outline {
	/// The chosen parts in an order in which they can be made, and whether some need each other in a circle (those
	/// stand in the order of their names).
	pub fn in_order(&self, chosen: &BTreeSet<usize>) -> (Vec<usize>, bool) {
		let mut order = Vec::with_capacity(chosen.len());
		let mut circle = false;
		let rank = |i: usize| (self.parts[i].kind, i);
		let mut all: Vec<usize> = chosen.iter().copied().filter(|i| *i < self.parts.len()).collect();
		all.sort_by_key(|i| rank(*i));
		let (before, rest): (Vec<usize>, Vec<usize>) = all.iter().partition(|i| self.parts[**i].kind < PartKind::Table);
		order.extend(before);
		let (mut open, after): (Vec<usize>, Vec<usize>) =
			rest.into_iter().partition(|i| self.parts[*i].kind.sorted_by_need());
		// How many of the open ones each still waits for, and who waits for it.
		let there: BTreeSet<usize> = open.iter().copied().collect();
		let mut waits: HashMap<usize, usize> = open.iter().map(|i| (*i, 0)).collect();
		let mut wanted: HashMap<usize, Vec<usize>> = HashMap::new();
		let pairs: BTreeSet<(usize, usize)> = self
			.needs
			.iter()
			.map(|(a, b)| (*a as usize, *b as usize))
			.filter(|(a, b)| a != b && there.contains(a) && there.contains(b))
			.collect();
		for (a, b) in pairs {
			*waits.entry(a).or_default() += 1;
			wanted.entry(b).or_default().push(a);
		}
		let mut ready: BTreeSet<(PartKind, usize)> = open.iter().filter(|i| waits[*i] == 0).map(|i| rank(*i)).collect();
		let mut done = BTreeSet::new();
		loop {
			let next = if let Some(first) = ready.pop_first() {
				first.1
			} else {
				open.retain(|i| !done.contains(i));
				let Some(first) = open.first() else { break };
				circle = true;
				*first
			};
			if !done.insert(next) {
				continue;
			}
			order.push(next);
			for waiting in wanted.remove(&next).unwrap_or_default() {
				if let Some(n) = waits.get_mut(&waiting) {
					*n -= 1;
					if *n == 0 && !done.contains(&waiting) {
						ready.insert(rank(waiting));
					}
				}
			}
		}
		order.extend(after);
		(order, circle)
	}
}

#[cfg(test)]
mod tests {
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

	fn names(outline: &Outline, order: &[usize]) -> String {
		let names: Vec<&str> = order.iter().map(|i| outline.parts[*i].name.as_str()).collect();
		names.join(" ")
	}

	#[test]
	fn what_is_needed_comes_first() {
		use PartKind as K;
		let mut outline = Outline {
			parts: vec![
				part(K::Trigger, "trigger"),
				part(K::View, "a_view"),
				part(K::View, "b_view"),
				part(K::Function, "function"),
				part(K::Table, "table"),
				part(K::Sequence, "sequence"),
				part(K::Table, "computed"),
				part(K::Schema, "schema"),
			],
			// a_view reads b_view, which reads the table; `computed` has a column made by the function.
			needs: vec![(1, 2), (2, 4), (6, 3), (0, 4)],
			..Outline::default()
		};
		let all: BTreeSet<usize> = (0..8).collect();
		let (order, circle) = outline.in_order(&all);
		assert_eq!(
			names(&outline, &order),
			"schema sequence table function computed b_view a_view trigger"
		);
		assert!(!circle);
		// What isn't chosen is waited for by nobody.
		let (order, _) = outline.in_order(&BTreeSet::from([1, 6]));
		assert_eq!(names(&outline, &order), "computed a_view");
		// Two procedures that call each other.
		outline.needs.push((2, 1));
		let (order, circle) = outline.in_order(&all);
		assert_eq!(order.len(), 8);
		assert!(circle);
	}

	#[test]
	fn a_trigger_is_below_its_table() {
		let mut trigger = part(PartKind::Trigger, "TR_Order");
		trigger.parent = Some(("dbo".into(), "Order".into()));
		let node = trigger.reference("Shop").expect("one");
		assert_eq!(
			(node.name.as_deref(), node.child.as_deref()),
			(Some("Order"), Some("TR_Order"))
		);
		assert!(part(PartKind::XmlSchemas, "x").reference("Shop").is_none());
	}
}
