//! Database permissions as the Securables page shows and changes them (SSMS: Database User / Role → Securables):
//! a grantee's explicit `GRANT`, `GRANT … WITH GRANT OPTION` and `DENY` entries on the database, its schemas and
//! objects, one per permission and grantor.

use serde::{Deserialize, Serialize};

use crate::security::NAME_MAX;

/// What a permission is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SecurableKind {
	Database,
	Schema,
	Table,
	View,
	Procedure,
	ScalarFunction,
	TableFunction,
	/// An inline table-valued function (it also takes INSERT, UPDATE and DELETE).
	InlineFunction,
	Synonym,
	Sequence,
	/// A Service Broker queue.
	Queue,
	/// Another object: every object permission the server has.
	Object,
}

impl SecurableKind {
	/// From `sys.objects.type`.
	pub fn of_object(code: &str) -> Self {
		match code.trim() {
			"U" => Self::Table,
			"V" => Self::View,
			"P" | "PC" => Self::Procedure,
			"FN" | "FS" | "AF" => Self::ScalarFunction,
			"TF" | "FT" => Self::TableFunction,
			"IF" => Self::InlineFunction,
			"SN" => Self::Synonym,
			"SO" => Self::Sequence,
			"SQ" => Self::Queue,
			_ => Self::Object,
		}
	}

	/// The class `sys.fn_builtin_permissions` and the `ON` clause name.
	pub const fn class(self) -> &'static str {
		match self {
			Self::Database => "DATABASE",
			Self::Schema => "SCHEMA",
			_ => "OBJECT",
		}
	}

	/// The object permissions that apply to this kind (`None`: the class's whole list).
	const fn object_permissions(self) -> Option<&'static [&'static str]> {
		Some(match self {
			Self::Database | Self::Schema | Self::Object => return None,
			Self::Table => &[
				"ALTER",
				"CONTROL",
				"DELETE",
				"INSERT",
				"REFERENCES",
				"SELECT",
				"TAKE OWNERSHIP",
				"UNMASK",
				"UPDATE",
				"VIEW CHANGE TRACKING",
				"VIEW DEFINITION",
			],
			Self::View => &[
				"ALTER",
				"CONTROL",
				"DELETE",
				"INSERT",
				"REFERENCES",
				"SELECT",
				"TAKE OWNERSHIP",
				"UPDATE",
				"VIEW CHANGE TRACKING",
				"VIEW DEFINITION",
			],
			Self::Procedure => &["ALTER", "CONTROL", "EXECUTE", "TAKE OWNERSHIP", "VIEW DEFINITION"],
			Self::ScalarFunction => &[
				"ALTER",
				"CONTROL",
				"EXECUTE",
				"REFERENCES",
				"TAKE OWNERSHIP",
				"VIEW DEFINITION",
			],
			Self::TableFunction => &[
				"ALTER",
				"CONTROL",
				"REFERENCES",
				"SELECT",
				"TAKE OWNERSHIP",
				"VIEW DEFINITION",
			],
			Self::InlineFunction => &[
				"ALTER",
				"CONTROL",
				"DELETE",
				"INSERT",
				"REFERENCES",
				"SELECT",
				"TAKE OWNERSHIP",
				"UPDATE",
				"VIEW DEFINITION",
			],
			Self::Synonym => &[
				"CONTROL",
				"DELETE",
				"EXECUTE",
				"INSERT",
				"SELECT",
				"TAKE OWNERSHIP",
				"UPDATE",
				"VIEW DEFINITION",
			],
			Self::Sequence => &[
				"ALTER",
				"CONTROL",
				"REFERENCES",
				"TAKE OWNERSHIP",
				"UPDATE",
				"VIEW DEFINITION",
			],
			Self::Queue => &[
				"ALTER",
				"CONTROL",
				"RECEIVE",
				"TAKE OWNERSHIP",
				"VIEW CHANGE TRACKING",
				"VIEW DEFINITION",
			],
		})
	}
}

/// The database, a schema, or an object (`schema` and `name`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Securable {
	pub kind: SecurableKind,
	/// Objects: their schema.
	pub schema: Option<String>,
	/// Schemas and objects: the name (`None` for the database).
	pub name: Option<String>,
}

impl Securable {
	pub const fn database() -> Self {
		Self {
			kind: SecurableKind::Database,
			schema: None,
			name: None,
		}
	}

	pub fn schema(name: &str) -> Self {
		Self {
			kind: SecurableKind::Schema,
			schema: None,
			name: Some(name.to_owned()),
		}
	}

	pub fn object(kind: SecurableKind, schema: &str, name: &str) -> Self {
		Self {
			kind,
			schema: Some(schema.to_owned()),
			name: Some(name.to_owned()),
		}
	}

	/// `schema.name`, the schema's name, or empty for the database.
	pub fn display(&self) -> String {
		match (&self.schema, &self.name) {
			(Some(s), Some(n)) => format!("{s}.{n}"),
			(None, Some(n)) => n.clone(),
			_ => String::new(),
		}
	}

	/// The database without names, a schema with its name, an object with both: names SQL Server takes.
	pub fn is_well_formed(&self) -> bool {
		let good = |n: &Option<String>| n.as_deref().is_some_and(|n| !bad_name(n));
		match self.kind {
			SecurableKind::Database => self.schema.is_none() && self.name.is_none(),
			SecurableKind::Schema => self.schema.is_none() && good(&self.name),
			_ => good(&self.schema) && good(&self.name),
		}
	}

	/// Whether `other` names the same thing (objects of another kind count: the kind is only how it is shown).
	pub fn same(&self, other: &Self) -> bool {
		self.kind.class() == other.kind.class() && self.schema == other.schema && self.name == other.name
	}
}

fn bad_name(n: &str) -> bool {
	n.trim().is_empty() || n.encode_utf16().count() > NAME_MAX || n.chars().any(char::is_control)
}

/// An entry's state (`sys.database_permissions.state`), or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PermissionState {
	#[default]
	None,
	/// `G`
	Grant,
	/// `W`: granted, and the grantee may grant it on.
	WithGrant,
	/// `D`
	Deny,
	/// `R`: a column left out of a table-level grant (column entries only).
	ColumnRevoke,
}

impl PermissionState {
	pub fn of(code: &str) -> Self {
		match code.trim() {
			"G" => Self::Grant,
			"W" => Self::WithGrant,
			"D" => Self::Deny,
			"R" => Self::ColumnRevoke,
			_ => Self::None,
		}
	}
}

/// One explicit entry for the grantee.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionEntry {
	pub securable: Securable,
	pub permission: String,
	/// Column permissions (shown, not changed here).
	pub column: Option<String>,
	pub state: PermissionState,
	/// Who granted it (`dbo` for most).
	pub grantor: String,
}

/// Why a grantee takes no permissions (SQL Server refuses them: 4617, 4624).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
	/// `db_owner`, `db_datareader` and the other fixed roles.
	FixedRole,
	/// dbo, sys and `INFORMATION_SCHEMA`.
	Special,
	/// The connection's own user.
	Yourself,
}

/// What the Securables page needs for one grantee in one database.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SecurablesForm {
	/// The grantee's explicit entries, columns' too.
	pub entries: Vec<PermissionEntry>,
	/// Securables to add: the schemas, and objects (tables, views, procedures, functions, …).
	pub schemas: Vec<String>,
	pub objects: Vec<Securable>,
	/// `sys.fn_builtin_permissions` for DATABASE, SCHEMA and OBJECT, as this server has them.
	pub database_permissions: Vec<String>,
	pub schema_permissions: Vec<String>,
	pub object_permissions: Vec<String>,
	/// Why the grantee takes no permissions, if it doesn't.
	pub refused: Option<Refusal>,
	/// Schemas and objects the grantee owns: an owner has every permission on them (SQL Server refuses, 4624).
	pub owned: Vec<Securable>,
	/// Whether this connection may see every entry (else some may be missing).
	pub sees_all: bool,
	/// Whether the grantee is a user SQL Server can act as (`EXECUTE AS USER`): not a role, a group, a certificate
	/// or key user. Only such users have effective permissions to show.
	pub impersonable: bool,
}

/// One permission a user ends up with on a securable, through its own grants, its roles and ownership (a
/// column's when `column` is set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectivePermission {
	pub permission: String,
	pub column: Option<String>,
}

/// What `sys.fn_my_permissions` says a database user has on one securable, as SQL Server works it out.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EffectivePermissions {
	/// The object's own permissions first, then each column's in table order.
	pub permissions: Vec<EffectivePermission>,
	/// `false`: SQL Server wouldn't let this connection act as the user (it needs IMPERSONATE on it), or couldn't
	/// resolve its Windows account (`windows_unresolved`).
	pub impersonated: bool,
	pub windows_unresolved: bool,
	/// How many there are: more than `permissions` holds when the list was cut (a very wide table).
	pub total: u32,
}

impl SecurablesForm {
	/// The permissions `securable` takes on this server.
	pub fn permissions_of(&self, securable: &Securable) -> Vec<String> {
		match securable.kind {
			SecurableKind::Database => self.database_permissions.clone(),
			SecurableKind::Schema => self.schema_permissions.clone(),
			kind => match kind.object_permissions() {
				Some(wanted) => self
					.object_permissions
					.iter()
					.filter(|p| wanted.contains(&p.as_str()))
					.cloned()
					.collect(),
				None => self.object_permissions.clone(),
			},
		}
	}

	/// The grantee's entry for `permission` on `securable` by `grantor` (not columns').
	pub fn entry(&self, securable: &Securable, permission: &str, grantor: &str) -> Option<&PermissionEntry> {
		self
			.entries
			.iter()
			.find(|e| e.column.is_none() && e.securable.same(securable) && e.permission == permission && e.grantor == grantor)
	}
}

/// One permission going from one state to another, for an entry's grantor (`None`: a new entry, whoever grants it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionChange {
	pub securable: Securable,
	pub permission: String,
	pub grantor: Option<String>,
	pub from: PermissionState,
	pub to: PermissionState,
}

impl PermissionChange {
	/// Taking back a grant option also takes back what the grantee granted on (`CASCADE`).
	pub fn cascades(&self) -> bool {
		self.from == PermissionState::WithGrant && self.to != PermissionState::WithGrant
	}
}

/// The Securables page's changes for one grantee.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionsChange {
	pub database: String,
	pub grantee: String,
	pub changes: Vec<PermissionChange>,
}

impl PermissionsChange {
	/// What stops the change, given the form read for it. Empty when it can go ahead.
	pub fn problems(&self, form: &SecurablesForm) -> Vec<String> {
		let mut out = Vec::new();
		let bad = bad_name;
		if bad(&self.database) || bad(&self.grantee) {
			out.push("That isn't a database or principal name.".to_owned());
		}
		match form.refused {
			Some(Refusal::FixedRole) => out.push("Fixed roles take no permissions: SQL Server's own are theirs.".to_owned()),
			Some(Refusal::Special) => out.push("dbo, sys and INFORMATION_SCHEMA take no permissions.".to_owned()),
			Some(Refusal::Yourself) => out.push("You can't change your own permissions.".to_owned()),
			None => {}
		}
		for (i, c) in self.changes.iter().enumerate() {
			let s = &c.securable;
			if !s.is_well_formed() || c.grantor.as_deref().is_some_and(bad) {
				out.push("That isn't a securable name.".to_owned());
			}
			if !form.permissions_of(s).contains(&c.permission) {
				out.push(format!("{} doesn't apply here.", c.permission));
			}
			if c.from == c.to || c.to == PermissionState::ColumnRevoke || c.from == PermissionState::ColumnRevoke {
				out.push(format!("{}: nothing changes.", c.permission));
			}
			if form.owned.iter().any(|o| o.same(s)) {
				out.push(format!(
					"{} owns {}: an owner has every permission on it.",
					self.grantee,
					s.display()
				));
			}
			if self.changes[..i]
				.iter()
				.any(|o| o.securable.same(s) && o.permission == c.permission && o.grantor == c.grantor)
			{
				out.push(format!("{}: one change per permission.", c.permission));
			}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn form() -> SecurablesForm {
		SecurablesForm {
			database_permissions: vec!["CONNECT".into(), "CREATE TABLE".into()],
			schema_permissions: vec!["SELECT".into(), "EXECUTE".into()],
			object_permissions: ["SELECT", "EXECUTE", "INSERT", "CONTROL", "RECEIVE"]
				.map(String::from)
				.to_vec(),
			sees_all: true,
			..Default::default()
		}
	}

	#[test]
	fn objects_take_their_kind_s_permissions() {
		let f = form();
		let proc = Securable::object(SecurableKind::of_object("P "), "dbo", "p");
		assert_eq!(f.permissions_of(&proc), ["EXECUTE", "CONTROL"]);
		let table = Securable::object(SecurableKind::of_object("U"), "dbo", "t");
		assert_eq!(f.permissions_of(&table), ["SELECT", "INSERT", "CONTROL"]);
		assert_eq!(f.permissions_of(&Securable::database()), ["CONNECT", "CREATE TABLE"]);
		assert!(proc.same(&Securable::object(SecurableKind::Object, "dbo", "p")));
		assert!(!proc.same(&Securable::schema("p")));
		assert_eq!(table.display(), "dbo.t");
		let queue = Securable::object(SecurableKind::of_object("SQ"), "dbo", "q");
		assert_eq!(f.permissions_of(&queue), ["CONTROL", "RECEIVE"]);
		let other = Securable::object(SecurableKind::of_object("X"), "dbo", "x");
		assert_eq!(f.permissions_of(&other).len(), f.object_permissions.len());
		let owned = SecurablesForm {
			owned: vec![table.clone()],
			..form()
		};
		let c = PermissionsChange {
			database: "Shop".into(),
			grantee: "app".into(),
			changes: vec![PermissionChange {
				securable: table,
				permission: "SELECT".into(),
				grantor: None,
				from: PermissionState::None,
				to: PermissionState::Grant,
			}],
		};
		assert_eq!(
			c.problems(&owned),
			["app owns dbo.t: an owner has every permission on it."]
		);
	}

	#[test]
	fn changes_are_checked_against_the_form() {
		let f = form();
		let change = |securable: Securable, permission: &str, to| PermissionChange {
			securable,
			permission: permission.into(),
			grantor: None,
			from: PermissionState::None,
			to,
		};
		let table = Securable::object(SecurableKind::Table, "dbo", "t");
		let mut c = PermissionsChange {
			database: "Shop".into(),
			grantee: "app".into(),
			changes: vec![change(table.clone(), "SELECT", PermissionState::Grant)],
		};
		assert_eq!(c.problems(&f), Vec::<String>::new());
		c.changes.push(change(table.clone(), "EXECUTE", PermissionState::Deny));
		c.changes.push(change(table, "SELECT", PermissionState::Deny));
		c.changes
			.push(change(Securable::schema("s"), "SELECT", PermissionState::None));
		assert_eq!(
			c.problems(&f),
			[
				"EXECUTE doesn't apply here.",
				"SELECT: one change per permission.",
				"SELECT: nothing changes."
			]
		);
		let refused = SecurablesForm {
			refused: Some(Refusal::Yourself),
			..form()
		};
		c.changes.clear();
		assert_eq!(c.problems(&refused), ["You can't change your own permissions."]);
		let w = PermissionChange {
			from: PermissionState::WithGrant,
			..change(Securable::database(), "CONNECT", PermissionState::Grant)
		};
		assert!(w.cascades());
	}
}
