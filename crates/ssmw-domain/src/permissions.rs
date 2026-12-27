//! Permissions as the Securables and Permissions pages show and change them (SSMS: Securables of a login, user or role;
//! Permissions of an object): the explicit `GRANT`, `GRANT … WITH GRANT OPTION` and `DENY` entries, one per permission
//! and grantor, of one principal or on one securable; on the server, or in a database down to a column.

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
	Type,
	XmlSchemaCollection,
	User,
	Role,
	ApplicationRole,
	Assembly,
	Certificate,
	AsymmetricKey,
	SymmetricKey,
	Server,
	Login,
	ServerRole,
	Endpoint,
	AvailabilityGroup,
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
			Self::Type => "TYPE",
			Self::XmlSchemaCollection => "XML SCHEMA COLLECTION",
			Self::User => "USER",
			Self::Role => "ROLE",
			Self::ApplicationRole => "APPLICATION ROLE",
			Self::Assembly => "ASSEMBLY",
			Self::Certificate => "CERTIFICATE",
			Self::AsymmetricKey => "ASYMMETRIC KEY",
			Self::SymmetricKey => "SYMMETRIC KEY",
			Self::Server => "SERVER",
			Self::Login => "LOGIN",
			Self::ServerRole => "SERVER ROLE",
			Self::Endpoint => "ENDPOINT",
			Self::AvailabilityGroup => "AVAILABILITY GROUP",
			_ => "OBJECT",
		}
	}

	/// On the server rather than in a database.
	pub const fn on_server(self) -> bool {
		matches!(
			self,
			Self::Server | Self::Login | Self::ServerRole | Self::Endpoint | Self::AvailabilityGroup
		)
	}

	/// The database or the server itself: it has no name of its own here.
	pub const fn is_whole(self) -> bool {
		matches!(self, Self::Database | Self::Server)
	}

	/// Named with its schema.
	pub const fn in_schema(self) -> bool {
		matches!(
			self,
			Self::Table
				| Self::View
				| Self::Procedure
				| Self::ScalarFunction
				| Self::TableFunction
				| Self::InlineFunction
				| Self::Synonym
				| Self::Sequence
				| Self::Queue
				| Self::Object
				| Self::Type
				| Self::XmlSchemaCollection
		)
	}

	/// The permissions one of its columns can have of its own (empty: it takes none).
	pub const fn column_permissions(self) -> &'static [&'static str] {
		match self {
			Self::Table => &["REFERENCES", "SELECT", "UNMASK", "UPDATE"],
			Self::View | Self::InlineFunction => &["REFERENCES", "SELECT", "UPDATE"],
			Self::TableFunction => &["REFERENCES", "SELECT"],
			_ => &[],
		}
	}

	/// The object permissions that apply to this kind (`None`: the class's whole list).
	const fn object_permissions(self) -> Option<&'static [&'static str]> {
		Some(match self {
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
			_ => return None,
		})
	}
}

/// The database or the server, something in it with a name, or a schema's (`schema` and `name`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Securable {
	pub kind: SecurableKind,
	/// Objects, types and XML schema collections: their schema.
	pub schema: Option<String>,
	/// `None` for the database and the server.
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

	pub const fn server() -> Self {
		Self {
			kind: SecurableKind::Server,
			schema: None,
			name: None,
		}
	}

	pub fn schema(name: &str) -> Self {
		Self::named(SecurableKind::Schema, name)
	}

	/// Something with a name and no schema: a schema, a user, a login, a certificate, ….
	pub fn named(kind: SecurableKind, name: &str) -> Self {
		Self {
			kind,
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

	/// `schema.name`, its name, or empty for the database and the server.
	pub fn display(&self) -> String {
		match (&self.schema, &self.name) {
			(Some(s), Some(n)) => format!("{s}.{n}"),
			(None, Some(n)) => n.clone(),
			_ => String::new(),
		}
	}

	/// The names its kind has, and ones SQL Server takes.
	pub fn is_well_formed(&self) -> bool {
		let good = |n: &Option<String>| n.as_deref().is_some_and(|n| !bad_name(n));
		match self.kind {
			k if k.is_whole() => self.schema.is_none() && self.name.is_none(),
			k if k.in_schema() => good(&self.schema) && good(&self.name),
			_ => self.schema.is_none() && good(&self.name),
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

/// An entry's state (`state` in `sys.database_permissions` and `sys.server_permissions`), or none.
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
	/// `R`: a column left out of what the whole object has (column entries only).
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

/// Whose permissions, or the permissions on what.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Subject {
	Grantee(String),
	Securable(Securable),
}

/// One explicit entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionEntry {
	pub grantee: String,
	pub securable: Securable,
	/// A column's own permission.
	pub column: Option<String>,
	pub permission: String,
	pub state: PermissionState,
	/// Who granted it (`dbo` or `sa` for most).
	pub grantor: String,
}

/// Why a grantee takes no permissions (SQL Server refuses them: 4617, 4624).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
	/// `db_owner`, `db_datareader` and the other fixed roles.
	FixedRole,
	/// dbo, sys and `INFORMATION_SCHEMA`; sa.
	Special,
	/// The connection's own user or login.
	Yourself,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PrincipalKind {
	User,
	Role,
	ApplicationRole,
	Login,
	ServerRole,
}

/// Someone who can have permissions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
	pub name: String,
	pub kind: PrincipalKind,
	/// Why it takes no permissions, if it doesn't.
	pub refused: Option<Refusal>,
	/// Owns the securable the form is about: an owner has every permission on it (SQL Server refuses, 4624).
	pub owner: bool,
	/// SQL Server can act as it (`EXECUTE AS`): a user or login, not a role, a group, a certificate's or a key's. Only
	/// such principals have effective permissions to show.
	pub impersonable: bool,
}

/// The permissions a class of securables takes on this server (`sys.fn_builtin_permissions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassPermissions {
	pub class: String,
	pub names: Vec<String>,
}

/// What the page needs for one [`Subject`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PermissionsForm {
	/// The explicit entries, columns' too.
	pub entries: Vec<PermissionEntry>,
	/// The grantee; or, for a securable, everyone who could be given permissions on it.
	pub principals: Vec<Principal>,
	/// For a grantee: what there is to give permissions on.
	pub securables: Vec<Securable>,
	/// For a grantee: what it owns.
	pub owned: Vec<Securable>,
	pub permissions: Vec<ClassPermissions>,
	/// For a securable: itself, with the kind the catalog has it as.
	pub on: Option<Securable>,
	/// For an object: its columns.
	pub columns: Vec<String>,
	/// For a grantee: entries on kinds the page doesn't show (message types, contracts, routes, …).
	pub others: u32,
	/// Whether this connection may see every entry (else some may be missing).
	pub sees_all: bool,
}

/// One permission a principal ends up with on a securable, through its own grants, its roles and ownership (a
/// column's when `column` is set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectivePermission {
	pub permission: String,
	pub column: Option<String>,
}

/// What `sys.fn_my_permissions` says a user or login has on one securable, as SQL Server works it out.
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

impl PermissionsForm {
	/// The permissions `securable` takes on this server.
	pub fn permissions_of(&self, securable: &Securable) -> Vec<String> {
		let class = securable.kind.class();
		let all = self
			.permissions
			.iter()
			.find(|c| c.class == class)
			.map_or(&[][..], |c| &c.names);
		match securable.kind.object_permissions() {
			Some(wanted) => all.iter().filter(|p| wanted.contains(&p.as_str())).cloned().collect(),
			None => all.to_vec(),
		}
	}

	/// The permissions a column of `securable` takes on this server.
	pub fn column_permissions_of(&self, securable: &Securable) -> Vec<String> {
		let mut names = self.permissions_of(securable);
		names.retain(|p| securable.kind.column_permissions().contains(&p.as_str()));
		names
	}

	pub fn principal(&self, name: &str) -> Option<&Principal> {
		self.principals.iter().find(|p| p.name == name)
	}

	/// Whether `grantee` owns `securable`.
	pub fn owns(&self, grantee: &str, securable: &Securable) -> bool {
		self.owned.iter().any(|o| o.same(securable)) || self.principal(grantee).is_some_and(|p| p.owner)
	}

	/// The entry that `change` is about: the same grantee, securable, column, permission and grantor.
	pub fn entry(
		&self,
		grantee: &str,
		securable: &Securable,
		column: Option<&str>,
		permission: &str,
		grantor: &str,
	) -> Option<&PermissionEntry> {
		self.entries.iter().find(|e| {
			e.grantee == grantee
				&& e.column.as_deref() == column
				&& e.securable.same(securable)
				&& e.permission == permission
				&& e.grantor == grantor
		})
	}

	/// The state of [`Self::entry`].
	pub fn state(
		&self,
		grantee: &str,
		securable: &Securable,
		column: Option<&str>,
		permission: &str,
		grantor: &str,
	) -> PermissionState {
		self
			.entry(grantee, securable, column, permission, grantor)
			.map_or(PermissionState::None, |e| e.state)
	}

	/// Whether every entry `change` touches is still as its page saw it. A new entry only while nobody has granted that
	/// permission meanwhile.
	pub fn is_as_seen_by(&self, change: &PermissionChange) -> bool {
		let c = change;
		let column = c.column.as_deref();
		match c.grantor.as_deref() {
			Some(g) => {
				self.state(&c.grantee, &c.securable, column, &c.permission, g) == c.from
					&& (column.is_none() || self.state(&c.grantee, &c.securable, None, &c.permission, g) == c.whole)
			}
			None => !self.entries.iter().any(|e| {
				e.grantee == c.grantee
					&& (e.column.as_deref() == column || e.column.is_none())
					&& e.securable.same(&c.securable)
					&& e.permission == c.permission
			}),
		}
	}
}

/// One permission going from one state to another, for an entry's grantor (`None`: a new entry, whoever grants it).
///
/// A column without an entry of its own has what the whole object has (from the same grantor), so for a column
/// [`PermissionState::None`] means "as the whole object" and [`PermissionState::ColumnRevoke`] "without what the whole
/// object has".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionChange {
	pub grantee: String,
	pub securable: Securable,
	pub column: Option<String>,
	pub permission: String,
	pub grantor: Option<String>,
	/// A column's change: what the whole object has from the same grantor ([`PermissionState::None`] otherwise).
	pub whole: PermissionState,
	pub from: PermissionState,
	pub to: PermissionState,
}

impl PermissionChange {
	/// What holds before the change: a column's own entry, or the whole object's.
	pub fn before(&self) -> PermissionState {
		if self.from == PermissionState::None {
			self.whole
		} else {
			self.from
		}
	}

	/// What holds after it.
	pub fn after(&self) -> PermissionState {
		if self.to == PermissionState::None {
			self.whole
		} else {
			self.to
		}
	}

	/// Taking back a grant option also takes back what the grantee granted on (`CASCADE`).
	pub fn cascades(&self) -> bool {
		self.before() == PermissionState::WithGrant && self.after() != PermissionState::WithGrant
	}

	/// Whether `other` is about the same entry.
	pub fn same_entry(&self, other: &Self) -> bool {
		self.same_permission(other) && self.column == other.column && self.grantor == other.grantor
	}

	/// The same permission of the same grantee on the same object, whatever the column.
	fn same_permission(&self, other: &Self) -> bool {
		self.grantee == other.grantee && self.securable.same(&other.securable) && self.permission == other.permission
	}
}

/// The states a column's permission can go to, given what the whole object has: its own entry is only kept when it
/// differs from the whole object's.
pub fn column_states(whole: PermissionState) -> Vec<PermissionState> {
	let mut out = vec![PermissionState::None];
	out.extend(
		[
			PermissionState::Grant,
			PermissionState::WithGrant,
			PermissionState::Deny,
		]
		.into_iter()
		.filter(|s| *s != whole),
	);
	if whole != PermissionState::None {
		out.push(PermissionState::ColumnRevoke);
	}
	out
}

/// The page's changes, all or none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionsChange {
	/// `None`: the server's permissions.
	pub database: Option<String>,
	pub subject: Subject,
	pub changes: Vec<PermissionChange>,
}

impl PermissionsChange {
	/// What stops the change, given the form read for its subject. Empty when it can go ahead.
	pub fn problems(&self, form: &PermissionsForm) -> Vec<String> {
		let mut out = Vec::new();
		let mut say = |text: String| {
			if !out.contains(&text) {
				out.push(text);
			}
		};
		if self.database.as_deref().is_some_and(bad_name) {
			say("That isn't a database name.".to_owned());
		}
		for (i, c) in self.changes.iter().enumerate() {
			let s = &c.securable;
			let here = match &self.subject {
				Subject::Grantee(g) => *g == c.grantee,
				Subject::Securable(on) => on.same(s),
			};
			if !here || !s.is_well_formed() || c.grantor.as_deref().is_some_and(bad_name) {
				say("That isn't a securable name.".to_owned());
			}
			if s.kind.on_server() != self.database.is_none() {
				say("Permissions on the server and in a database are changed apart.".to_owned());
			}
			match form.principal(&c.grantee) {
				Some(p) => {
					if let Some(r) = p.refused {
						say(r.why().to_owned());
					}
				}
				None => say(format!("There is no {} to give permissions to.", c.grantee)),
			}
			let applies = match &c.column {
				Some(column) => !bad_name(column) && form.column_permissions_of(s).contains(&c.permission),
				None => form.permissions_of(s).contains(&c.permission),
			};
			if !applies {
				say(format!("{} doesn't apply here.", c.permission));
			}
			let reachable = match c.column {
				Some(_) => column_states(c.whole).contains(&c.to),
				None => c.to != PermissionState::ColumnRevoke && c.whole == PermissionState::None,
			};
			if c.from == c.to || !reachable {
				say(format!("{}: nothing changes.", c.permission));
			}
			if form.owns(&c.grantee, s) {
				say(format!(
					"{} owns {}: an owner has every permission on it.",
					c.grantee,
					s.display()
				));
			}
			let before = &self.changes[..i];
			if before.iter().any(|o| o.same_entry(c)) {
				say(format!("{}: one change per permission.", c.permission));
			}
			// A change of the whole object clears its columns' entries: what each change starts from would be wrong.
			if before
				.iter()
				.any(|o| o.same_permission(c) && o.column.is_some() != c.column.is_some())
			{
				say(format!(
					"{}: save the change of the whole object first, then its columns.",
					c.permission
				));
			}
		}
		out
	}
}

impl Refusal {
	pub const fn why(self) -> &'static str {
		match self {
			Self::FixedRole => "Fixed roles take no permissions: SQL Server's own are theirs.",
			Self::Special => "sa, dbo, sys and INFORMATION_SCHEMA take no permissions.",
			Self::Yourself => "You can't change your own permissions.",
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn someone(name: &str) -> Principal {
		Principal {
			name: name.into(),
			kind: PrincipalKind::User,
			refused: None,
			owner: false,
			impersonable: true,
		}
	}

	fn form() -> PermissionsForm {
		let class = |class: &str, names: &[&str]| ClassPermissions {
			class: class.into(),
			names: names.iter().map(|n| (*n).to_owned()).collect(),
		};
		PermissionsForm {
			principals: vec![someone("app")],
			permissions: vec![
				class("DATABASE", &["CONNECT", "CREATE TABLE"]),
				class("SCHEMA", &["SELECT", "EXECUTE"]),
				class("OBJECT", &["SELECT", "EXECUTE", "INSERT", "CONTROL", "RECEIVE"]),
				class("SERVER", &["VIEW SERVER STATE"]),
			],
			sees_all: true,
			..Default::default()
		}
	}

	fn change(securable: Securable, permission: &str, to: PermissionState) -> PermissionChange {
		PermissionChange {
			grantee: "app".into(),
			securable,
			column: None,
			permission: permission.into(),
			grantor: None,
			whole: PermissionState::None,
			from: PermissionState::None,
			to,
		}
	}

	fn changes(changes: Vec<PermissionChange>) -> PermissionsChange {
		PermissionsChange {
			database: Some("Shop".into()),
			subject: Subject::Grantee("app".into()),
			changes,
		}
	}

	#[test]
	fn objects_take_their_kind_s_permissions() {
		let f = form();
		let proc = Securable::object(SecurableKind::of_object("P "), "dbo", "p");
		assert_eq!(f.permissions_of(&proc), ["EXECUTE", "CONTROL"]);
		let table = Securable::object(SecurableKind::of_object("U"), "dbo", "t");
		assert_eq!(f.permissions_of(&table), ["SELECT", "INSERT", "CONTROL"]);
		assert_eq!(f.column_permissions_of(&table), ["SELECT"]);
		assert_eq!(f.permissions_of(&Securable::database()), ["CONNECT", "CREATE TABLE"]);
		assert_eq!(f.permissions_of(&Securable::server()), ["VIEW SERVER STATE"]);
		assert_eq!(
			f.permissions_of(&Securable::named(SecurableKind::Login, "x")),
			Vec::<String>::new()
		);
		assert!(proc.same(&Securable::object(SecurableKind::Object, "dbo", "p")));
		assert!(!proc.same(&Securable::schema("p")));
		assert_eq!(table.display(), "dbo.t");
		let queue = Securable::object(SecurableKind::of_object("SQ"), "dbo", "q");
		assert_eq!(f.permissions_of(&queue), ["CONTROL", "RECEIVE"]);
		let other = Securable::object(SecurableKind::of_object("X"), "dbo", "x");
		assert_eq!(f.permissions_of(&other).len(), 5);
		let c = changes(vec![change(table.clone(), "SELECT", PermissionState::Grant)]);
		let owned = PermissionsForm {
			owned: vec![table],
			..form()
		};
		assert_eq!(
			c.problems(&owned),
			["app owns dbo.t: an owner has every permission on it."]
		);
		let mut owner = form();
		owner.principals[0].owner = true;
		assert_eq!(c.problems(&owner), c.problems(&owned));
	}

	#[test]
	fn changes_are_checked_against_the_form() {
		let f = form();
		let table = Securable::object(SecurableKind::Table, "dbo", "t");
		let mut c = changes(vec![change(table.clone(), "SELECT", PermissionState::Grant)]);
		assert_eq!(c.problems(&f), Vec::<String>::new());
		c.changes.push(change(table.clone(), "EXECUTE", PermissionState::Deny));
		c.changes.push(change(table.clone(), "SELECT", PermissionState::Deny));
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
		let mut refused = form();
		refused.principals[0].refused = Some(Refusal::Yourself);
		c.changes.truncate(1);
		assert_eq!(c.problems(&refused), ["You can't change your own permissions."]);
		c.changes[0].grantee = "someone".into();
		assert_eq!(c.problems(&f).len(), 2, "another grantee, and one that isn't there");
		c.subject = Subject::Securable(table);
		assert_eq!(c.problems(&f), ["There is no someone to give permissions to."]);
		c.changes[0].grantee = "app".into();
		assert_eq!(c.problems(&f), Vec::<String>::new());
		c.database = None;
		assert_eq!(c.problems(&f).len(), 1, "a table's permissions aren't the server's");
	}

	#[test]
	fn a_column_has_what_its_table_has_until_it_has_its_own() {
		use PermissionState as S;
		assert_eq!(column_states(S::None), [S::None, S::Grant, S::WithGrant, S::Deny]);
		assert_eq!(
			column_states(S::Grant),
			[S::None, S::WithGrant, S::Deny, S::ColumnRevoke]
		);
		let table = Securable::object(SecurableKind::Table, "dbo", "t");
		let on_column = |whole, from, to| PermissionChange {
			column: Some("secret".into()),
			whole,
			from,
			..change(table.clone(), "SELECT", to)
		};
		let f = form();
		let c = on_column(S::WithGrant, S::None, S::ColumnRevoke);
		assert!(c.cascades());
		assert_eq!(changes(vec![c]).problems(&f), Vec::<String>::new());
		assert!(!on_column(S::WithGrant, S::Grant, S::None).cascades());
		assert_eq!(
			changes(vec![on_column(S::Grant, S::Deny, S::Grant)]).problems(&f),
			["SELECT: nothing changes."],
			"SQL Server keeps no entry equal to the table's"
		);
		assert_eq!(
			changes(vec![
				change(table.clone(), "SELECT", S::Grant),
				on_column(S::None, S::None, S::Deny)
			])
			.problems(&f),
			["SELECT: save the change of the whole object first, then its columns."]
		);
		let insert = PermissionChange {
			permission: "INSERT".into(),
			..on_column(S::None, S::None, S::Grant)
		};
		assert_eq!(changes(vec![insert]).problems(&f), ["INSERT doesn't apply here."]);
	}

	#[test]
	fn a_page_is_out_of_date_when_an_entry_moved() {
		use PermissionState as S;
		let table = Securable::object(SecurableKind::Table, "dbo", "t");
		let mut f = form();
		let mut c = change(table.clone(), "SELECT", S::Grant);
		assert!(f.is_as_seen_by(&c));
		f.entries.push(PermissionEntry {
			grantee: "app".into(),
			securable: table,
			column: None,
			permission: "SELECT".into(),
			state: S::Grant,
			grantor: "dbo".into(),
		});
		assert!(!f.is_as_seen_by(&c), "granted meanwhile");
		c.grantor = Some("dbo".into());
		c.from = S::Grant;
		c.to = S::Deny;
		assert!(f.is_as_seen_by(&c));
		c.column = Some("secret".into());
		c.from = S::None;
		assert!(!f.is_as_seen_by(&c), "the page saw no table permission");
		c.whole = S::Grant;
		assert!(f.is_as_seen_by(&c));
	}
}
