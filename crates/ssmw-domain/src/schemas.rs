//! Database schemas as the Schema page shows and changes them (SSMS: Schema - New, Schema Properties): name and
//! owner. SQL Server has no rename for a schema, so an existing one changes only its owner.

use serde::{Deserialize, Serialize};

use crate::metadata::SchemaDefinition;
use crate::security::NAME_MAX;

/// What the Schema page needs: the schema (`None`: a new one), who may own it, and how much is in it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SchemaForm {
	pub schema: Option<SchemaDefinition>,
	/// Database users, roles and application roles.
	pub owners: Vec<String>,
	/// Objects, types and XML schema collections in it (dropping it fails until they are moved or dropped).
	pub objects: u32,
	/// Permissions granted or denied on the schema itself: a new owner drops them.
	pub grants: u32,
}

/// A new schema, or a new owner for one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaChange {
	pub database: String,
	/// The schema's name now; `None` for a new schema.
	pub original: Option<String>,
	pub name: String,
	/// `None` or empty: you (new schemas) or unchanged.
	pub owner: Option<String>,
}

/// What `ALTER SCHEMA … TRANSFER` calls the thing it moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MovableClass {
	Object,
	Type,
	XmlSchemaCollection,
}

/// Something in a schema that can go to another one. Constraints, triggers and indexes go with their table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Movable {
	pub class: MovableClass,
	/// `sys.objects.type`, or `TT` (table type), `T` (alias or CLR type), `XS` (XML schema collection).
	pub kind: String,
	pub name: String,
	/// Permissions on it: a move drops them.
	pub grants: u32,
	/// Other modules, constraints and computed columns whose text names it: they keep the old name.
	pub used_by: u32,
	/// Something else is schema-bound to it: SQL Server refuses to move it.
	pub bound: bool,
}

impl Movable {
	/// Procedures, functions, views and other modules keep the text they were created with, old schema name included.
	pub fn keeps_its_text(&self) -> bool {
		self.class == MovableClass::Object && ["P", "V", "FN", "IF", "TF"].contains(&self.kind.trim())
	}
}

/// What is in a schema, and where it can go.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SchemaContents {
	pub items: Vec<Movable>,
	/// The other schemas.
	pub schemas: Vec<String>,
}

/// Moving things from one schema to another, all or none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaMove {
	pub database: String,
	pub from: String,
	pub to: String,
	pub items: Vec<(MovableClass, String)>,
}

impl SchemaMove {
	/// What stops the move, given what the schema holds now. Empty when it can go ahead.
	pub fn problems(&self, now: &SchemaContents) -> Vec<String> {
		let mut out = Vec::new();
		if self.items.is_empty() {
			out.push("Tick what to move.".to_owned());
		}
		if self.to.is_empty() {
			out.push("Choose the schema to move to.".to_owned());
		} else if !now.schemas.contains(&self.to) {
			out.push(format!("There is no schema {} to move to.", self.to));
		}
		for (i, item) in self.items.iter().enumerate() {
			let (class, name) = item;
			match now.items.iter().find(|m| m.class == *class && m.name == *name) {
				None => out.push(format!("{}.{name} isn't there (any more).", self.from)),
				Some(m) if m.bound => {
					out.push(format!(
						"{}.{name} can't move: something else is schema-bound to it.",
						self.from
					));
				}
				Some(_) if self.items[..i].contains(item) => out.push(format!("{}.{name}: once is enough.", self.from)),
				Some(_) => {}
			}
		}
		out
	}
}

/// Names a new schema can't take: every database has these.
const BUILT_IN: [&str; 4] = ["dbo", "guest", "sys", "INFORMATION_SCHEMA"];

impl SchemaChange {
	/// A new schema in `database`.
	pub fn new_in(database: &str) -> Self {
		Self {
			database: database.to_owned(),
			original: None,
			name: String::new(),
			owner: None,
		}
	}

	/// The page's starting values for an existing schema.
	pub fn from_schema(database: &str, s: &SchemaDefinition) -> Self {
		Self {
			database: database.to_owned(),
			original: Some(s.name.clone()),
			name: s.name.clone(),
			owner: s.owner.clone(),
		}
	}

	pub fn owner_name(&self) -> Option<&str> {
		self.owner.as_deref().map(str::trim).filter(|o| !o.is_empty())
	}

	/// What stops the change, given the schema as it is now (`None`: a new one). Empty when it can go ahead.
	pub fn problems(&self, current: Option<&SchemaDefinition>) -> Vec<String> {
		let mut out = Vec::new();
		// sysname holds 128 UTF-16 code units.
		let bad = |n: &str| n.encode_utf16().count() > NAME_MAX || n.chars().any(char::is_control);
		let name = self.name.trim();
		if self.database.trim().is_empty() || bad(&self.database) {
			out.push("That isn't a database name.".to_owned());
		}
		if name.is_empty() {
			out.push("Type the schema name.".to_owned());
		} else if bad(name) {
			out.push("Schema names are at most 128 characters, without control characters.".to_owned());
		}
		if self.owner_name().is_some_and(bad) {
			out.push("Owner names are at most 128 characters.".to_owned());
		}
		match current {
			Some(c) => {
				if c.built_in {
					out.push(format!("{} comes with the database and isn't changed here.", c.name));
				}
				if name != c.name {
					out.push(
						"SQL Server can't rename a schema: create another and move its objects there (ALTER SCHEMA … \
						 TRANSFER)."
							.to_owned(),
					);
				}
			}
			None => {
				// Exactly: a case-sensitive database may have a schema Sys besides sys.
				if BUILT_IN.contains(&name) {
					out.push(format!("{name} is a name every database keeps for itself."));
				}
			}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn existing(built_in: bool) -> SchemaDefinition {
		SchemaDefinition {
			name: "sales".into(),
			owner: Some("dbo".into()),
			built_in,
		}
	}

	#[test]
	fn a_schema_keeps_its_name() {
		let now = existing(false);
		let mut c = SchemaChange::from_schema("Shop", &now);
		assert_eq!(c.problems(Some(&now)), Vec::<String>::new());
		c.owner = Some("ann".into());
		assert_eq!(c.problems(Some(&now)), Vec::<String>::new());
		c.name = "sales2".into();
		assert_eq!(c.problems(Some(&now)).len(), 1);
		let dbo = existing(true);
		let c = SchemaChange::from_schema("Shop", &dbo);
		assert_eq!(
			c.problems(Some(&dbo)),
			["sales comes with the database and isn't changed here."]
		);
	}

	#[test]
	fn new_schemas_need_a_free_name() {
		let mut c = SchemaChange::new_in("Shop");
		assert_eq!(c.problems(None), ["Type the schema name."]);
		c.name = "sys".into();
		assert_eq!(c.problems(None), ["sys is a name every database keeps for itself."]);
		c.name = "Sys".into();
		assert_eq!(c.problems(None), Vec::<String>::new());
		c.name = " sales ".into();
		c.owner = Some(" ".into());
		assert_eq!(c.owner_name(), None);
		assert_eq!(c.problems(None), Vec::<String>::new());
	}
}
