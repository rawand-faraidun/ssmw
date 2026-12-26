//! Server and database roles as the Role page shows and changes them (SSMS: Server Role - New, Database Role - New,
//! their Properties): name, owner and members.

use serde::{Deserialize, Serialize};

use crate::metadata::RoleDefinition;
use crate::security::NAME_MAX;

/// A role as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleDetails {
	pub definition: RoleDefinition,
	/// `public`: everyone is in it, so it has no members to change.
	pub public: bool,
	/// Its members' names, sorted.
	pub members: Vec<String>,
	/// Members SQL Server never takes out (sa in sysadmin, dbo in `db_owner`).
	pub pinned: Vec<String>,
}

/// What the Role page needs: the role (`None`: a new one) and who can own it or be in it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RoleForm {
	pub role: Option<RoleDetails>,
	/// Logins and server roles, or database users and roles, that may be members.
	pub principals: Vec<String>,
	/// Those that may own it.
	pub owners: Vec<String>,
	/// Database roles: the schemas it owns (dropping it fails until they get another owner).
	pub owned_schemas: Vec<String>,
}

/// A new role, or the changes to one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleChange {
	/// `None`: a server role; else the database's.
	pub database: Option<String>,
	/// The role's name now; `None` for a new role.
	pub original: Option<String>,
	pub name: String,
	/// `None` or empty: you (new roles) or unchanged.
	pub owner: Option<String>,
	/// The members it should have.
	pub members: Vec<String>,
}

/// A role and whether someone is in it: the Login page's Server Roles and the User page's Membership list every role
/// so; their changes carry only the roles ticked or cleared (`ADD` / `DROP MEMBER` are no-ops when nothing changes,
/// so someone else's change in between isn't undone).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleMembership {
	pub role: String,
	pub member: bool,
}

/// What stops `changes`: names, a role twice, `public` (everyone is in it), and `pinned` — a role the principal
/// never leaves (sa's sysadmin).
pub fn membership_problems(changes: &[RoleMembership], pinned: Option<&str>) -> Vec<String> {
	let mut out = Vec::new();
	for (i, m) in changes.iter().enumerate() {
		let role = m.role.trim();
		if role.is_empty() || role.encode_utf16().count() > NAME_MAX || role.chars().any(char::is_control) {
			out.push("That isn't a role name.".to_owned());
		} else if role == "public" {
			out.push("Everyone is in public.".to_owned());
		} else if changes[..i].iter().any(|o| o.role.trim() == role) {
			out.push(format!("{role}: one change per role."));
		}
		if !m.member && pinned.is_some_and(|p| p.eq_ignore_ascii_case(role)) {
			out.push(format!("This one is always in {role}."));
		}
	}
	out
}

/// `changes` after ticking (`member`) or clearing `role`, given what the page loaded (`listed`): back to how it was
/// loaded drops the entry.
pub fn toggle(changes: &mut Vec<RoleMembership>, listed: &[RoleMembership], role: &str, member: bool) {
	changes.retain(|m| m.role != role);
	if listed.iter().any(|l| l.role == role && l.member != member) {
		changes.push(RoleMembership {
			role: role.to_owned(),
			member,
		});
	}
}

fn text(value: Option<&String>) -> Option<&str> {
	value.map(|v| v.trim()).filter(|v| !v.is_empty())
}

impl RoleChange {
	/// A new role in `database` (`None`: a server role).
	pub fn new_in(database: Option<&str>) -> Self {
		Self {
			database: database.map(ToOwned::to_owned),
			original: None,
			name: String::new(),
			owner: None,
			members: Vec::new(),
		}
	}

	/// The page's starting values for an existing role.
	pub fn from_role(database: Option<&str>, r: &RoleDetails) -> Self {
		Self {
			database: database.map(ToOwned::to_owned),
			original: Some(r.definition.name.clone()),
			name: r.definition.name.clone(),
			owner: r.definition.owner.clone(),
			members: r.members.clone(),
		}
	}

	pub const fn server(&self) -> bool {
		self.database.is_none()
	}

	pub fn owner_name(&self) -> Option<&str> {
		text(self.owner.as_ref())
	}

	/// The members to add and to drop, against `current` (`None`: none yet).
	pub fn member_changes<'a>(&'a self, current: Option<&'a RoleDetails>) -> (Vec<&'a str>, Vec<&'a str>) {
		let have: &[String] = current.map_or(&[], |c| &c.members);
		let want: Vec<&str> = self
			.members
			.iter()
			.map(|m| m.trim())
			.filter(|m| !m.is_empty())
			.collect();
		let add = want.iter().copied().filter(|m| !have.iter().any(|h| h == m)).collect();
		let drop = have.iter().map(String::as_str).filter(|h| !want.contains(h)).collect();
		(add, drop)
	}

	/// What stops the change, given the role as it is now (`None`: a new one). Empty when it can go ahead.
	pub fn problems(&self, current: Option<&RoleDetails>) -> Vec<String> {
		let mut out = Vec::new();
		// sysname holds 128 UTF-16 code units.
		let bad = |n: &str| n.encode_utf16().count() > NAME_MAX || n.chars().any(char::is_control);
		let name = self.name.trim();
		if self.database.as_deref().is_some_and(|d| d.trim().is_empty() || bad(d)) {
			out.push("That isn't a database name.".to_owned());
		}
		if name.is_empty() {
			out.push("Type the role name.".to_owned());
		} else if bad(name) {
			out.push("Role names are at most 128 characters, without control characters.".to_owned());
		}
		if self.owner_name().is_some_and(bad) || self.members.iter().any(|m| bad(m.trim())) {
			out.push("Owner and member names are at most 128 characters.".to_owned());
		}
		if self.owner_name().is_some_and(|o| o == name) {
			out.push("A role can't own itself.".to_owned());
		}
		if self.members.iter().any(|m| m.trim() == name) {
			out.push("A role can't be a member of itself.".to_owned());
		}
		let mut seen: Vec<&str> = Vec::new();
		// Names compare as most servers do: without case.
		for m in self.members.iter().map(|m| m.trim()).filter(|m| !m.is_empty()) {
			if seen.iter().any(|s| s.eq_ignore_ascii_case(m)) {
				out.push(format!("{m} is listed twice."));
			}
			seen.push(m);
		}
		if let Some(c) = current {
			let d = &c.definition;
			if d.built_in && (name != d.name || self.owner_name().is_some_and(|o| Some(o) != d.owner.as_deref())) {
				out.push(format!("{} comes with SQL Server: only its members change.", d.name));
			}
			let (_, dropped) = self.member_changes(current);
			for m in dropped.iter().filter(|m| c.pinned.iter().any(|p| p == *m)) {
				out.push(format!("{m} is always in {}.", d.name));
			}
			if c.public && self.member_changes(current) != (Vec::new(), Vec::new()) {
				out.push("Everyone is in public: it has no members to change.".to_owned());
			}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn member(role: &str, member: bool) -> RoleMembership {
		RoleMembership {
			role: role.into(),
			member,
		}
	}

	#[test]
	fn membership_changes_are_only_what_was_ticked_or_cleared() {
		let listed = [member("dbcreator", false), member("sysadmin", true)];
		let mut changes = Vec::new();
		toggle(&mut changes, &listed, "dbcreator", true);
		toggle(&mut changes, &listed, "sysadmin", false);
		assert_eq!(changes, [member("dbcreator", true), member("sysadmin", false)]);
		toggle(&mut changes, &listed, "dbcreator", false);
		assert_eq!(changes, [member("sysadmin", false)]);
		assert_eq!(membership_problems(&changes, None), Vec::<String>::new());
		assert_eq!(
			membership_problems(&changes, Some("SYSADMIN")),
			["This one is always in sysadmin."]
		);
		// Names compare exactly: a case-sensitive server may have both x and X.
		let bad = [
			member("public", true),
			member("x", true),
			member("X", false),
			member("x", false),
			member("", true),
		];
		assert_eq!(
			membership_problems(&bad, None),
			[
				"Everyone is in public.",
				"x: one change per role.",
				"That isn't a role name."
			]
		);
	}

	fn role(name: &str, built_in: bool, members: &[&str]) -> RoleDetails {
		RoleDetails {
			definition: RoleDefinition {
				name: name.into(),
				owner: Some("dbo".into()),
				server: false,
				built_in,
			},
			public: name == "public",
			members: members.iter().map(|m| (*m).to_owned()).collect(),
			pinned: Vec::new(),
		}
	}

	#[test]
	fn members_are_added_and_dropped_by_difference() {
		let now = role("readers", false, &["ann", "bob"]);
		let mut c = RoleChange::from_role(Some("Shop"), &now);
		assert_eq!(c.member_changes(Some(&now)), (vec![], vec![]));
		c.members = vec!["bob".into(), " cat ".into()];
		assert_eq!(c.member_changes(Some(&now)), (vec!["cat"], vec!["ann"]));
		assert_eq!(c.problems(Some(&now)), Vec::<String>::new());
		c.members.push("cat".into());
		assert_eq!(c.problems(Some(&now)).len(), 1, "twice");
	}

	#[test]
	fn fixed_roles_change_only_their_members() {
		let fixed = role("db_datareader", true, &[]);
		let mut c = RoleChange::from_role(Some("Shop"), &fixed);
		c.members = vec!["ann".into()];
		assert_eq!(c.problems(Some(&fixed)), Vec::<String>::new());
		c.name = "readers".into();
		assert_eq!(c.problems(Some(&fixed)).len(), 1);
		let mut owner = role("db_owner", true, &["dbo", "ann"]);
		owner.pinned = vec!["dbo".into()];
		let mut c = RoleChange::from_role(Some("Shop"), &owner);
		c.members = vec!["ann".into()];
		assert_eq!(c.problems(Some(&owner)).len(), 1, "dbo stays");
		c.members = vec!["dbo".into(), "ANN".into(), "ann".into()];
		assert_eq!(c.problems(Some(&owner)).len(), 1, "twice, whatever the case");
		let public = role("public", true, &[]);
		let mut c = RoleChange::from_role(Some("Shop"), &public);
		c.members = vec!["ann".into()];
		assert_eq!(c.problems(Some(&public)).len(), 1);
		let mut new = RoleChange::new_in(None);
		assert_eq!(new.problems(None).len(), 1);
		new.name = "ops".into();
		new.members = vec!["ops".into()];
		assert_eq!(new.problems(None).len(), 1, "itself");
	}
}
