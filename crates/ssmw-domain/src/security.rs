//! Server security: logins as the Login dialog shows and changes them (SSMS: Login - New, Login Properties). The
//! password travels as a [`Secret`] and is never shown, scripted into a query window or logged.

use serde::{Deserialize, Serialize};

use crate::Secret;
use crate::metadata::{LoginDefinition, PrincipalType};
use crate::roles::{RoleMembership, membership_problems};

/// Longest name or password SQL Server takes (`sysname`).
pub const NAME_MAX: usize = 128;

/// A login as the dialog shows it (never its password hash or SID).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "independent facts about the login, as the catalog has them"
)]
pub struct LoginDetails {
	pub definition: LoginDefinition,
	/// SQL logins: must change the password at the next sign-in.
	pub must_change: bool,
	/// SQL logins: locked out by the password policy.
	pub locked: bool,
	/// `CONNECT SQL` granted (a new login has it; it can be revoked).
	pub connect_granted: bool,
	/// `DENY CONNECT SQL`.
	pub connect_denied: bool,
	/// The credential mapped to the login.
	pub credential: Option<String>,
}

impl LoginDetails {
	/// SQL Server's own `##…##` logins (certificate-mapped): not for changing by hand.
	pub fn system(&self) -> bool {
		let n = &self.definition.name;
		n.len() > 4 && n.starts_with("##") && n.ends_with("##")
	}

	/// Whether it may connect: granted and not denied (sysadmins connect anyway).
	pub const fn may_connect(&self) -> bool {
		self.connect_granted && !self.connect_denied
	}
}

/// What the Login dialog needs: the login (`None`: a new one) and the lists it picks from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LoginForm {
	pub login: Option<LoginDetails>,
	pub databases: Vec<String>,
	/// `sys.syslanguages.name` (`us_english`, `Deutsch`, …).
	pub languages: Vec<String>,
	pub credentials: Vec<String>,
	/// Every database this connection can open, with the login's user there (User Mapping).
	pub mappings: Vec<MappingRow>,
	/// Every server role but public, and whether the login is in it (Server Roles).
	pub server_roles: Vec<RoleMembership>,
}

/// A database user as User Mapping shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbUser {
	pub name: String,
	/// `None`: unchanged (or `dbo`, the server's default).
	pub default_schema: Option<String>,
}

impl DbUser {
	/// The database owner's user: it comes with owning the database, not with a mapping.
	pub fn is_owner(&self) -> bool {
		self.name.eq_ignore_ascii_case("dbo")
	}
}

/// One database of User Mapping: the login's user there, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappingRow {
	pub database: String,
	pub user: Option<DbUser>,
	/// Why its user can't be changed now (`None`: it can).
	pub note: Option<MappingNote>,
}

/// Why a database's user can't be changed from User Mapping now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MappingNote {
	/// Read-only, a snapshot, a standby or a readable secondary.
	ReadOnly,
	/// In single-user mode: not opened, so its user isn't known.
	SingleUser,
	/// No `ALTER ANY USER` there (others' users may read as none).
	NoPermission,
	/// Its catalog couldn't be read.
	Unreadable,
}

/// A change in User Mapping: from the user the page saw to the one wanted (`None`: no user).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappingChange {
	pub database: String,
	pub seen: Option<DbUser>,
	pub want: Option<DbUser>,
}

/// A new login, or the changes to one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "the dialog's independent check boxes, as SQL Server has them"
)]
pub struct LoginChange {
	/// The login's name now; `None` for a new login.
	pub original: Option<String>,
	/// Its name after the change (a rename when it differs from `original`).
	pub name: String,
	/// New logins: [`PrincipalType::Sql`], a Windows user or group, or a Microsoft Entra user or group.
	pub kind: PrincipalType,
	/// SQL logins: the password (new logins), or a new one (`None`: unchanged).
	pub password: Option<Secret>,
	pub must_change: bool,
	pub check_policy: bool,
	pub check_expiration: bool,
	/// `None`: the server's default (new logins) or unchanged.
	pub default_database: Option<String>,
	pub default_language: Option<String>,
	pub credential: Option<String>,
	pub enabled: bool,
	/// `GRANT` (or `DENY`) `CONNECT SQL`.
	pub connect: bool,
	/// Unlock a login the password policy locked out.
	pub unlock: bool,
	/// User Mapping: only the databases that change.
	pub mappings: Vec<MappingChange>,
	/// Server Roles: only those ticked or cleared.
	pub server_roles: Vec<RoleMembership>,
}

impl LoginChange {
	/// A new SQL login: policy on, expiration and must-change off, enabled, may connect (the Login page starts with
	/// all three policy boxes ticked, like SSMS).
	pub fn new_sql(name: &str) -> Self {
		Self {
			original: None,
			name: name.to_owned(),
			kind: PrincipalType::Sql,
			password: None,
			must_change: false,
			check_policy: true,
			check_expiration: false,
			default_database: None,
			default_language: None,
			credential: None,
			enabled: true,
			connect: true,
			unlock: false,
			mappings: Vec::new(),
			server_roles: Vec::new(),
		}
	}

	/// The dialog's starting values for an existing login.
	pub fn from_details(d: &LoginDetails) -> Self {
		let l = &d.definition;
		Self {
			original: Some(l.name.clone()),
			name: l.name.clone(),
			kind: l.kind,
			password: None,
			must_change: d.must_change,
			check_policy: l.check_policy,
			check_expiration: l.check_expiration,
			default_database: l.default_database.clone(),
			default_language: l.default_language.clone(),
			credential: d.credential.clone(),
			enabled: !l.disabled,
			connect: d.may_connect(),
			unlock: false,
			mappings: Vec::new(),
			server_roles: Vec::new(),
		}
	}

	pub fn is_sql(&self) -> bool {
		self.kind == PrincipalType::Sql
	}

	fn password_text(&self) -> Option<&str> {
		self.password.as_ref().map(Secret::expose).filter(|p| !p.is_empty())
	}

	/// What stops the change, given the login as it is now (`None`: a new login). Empty when it can go ahead.
	pub fn problems(&self, current: Option<&LoginDetails>) -> Vec<String> {
		let mut out = Vec::new();
		let name = self.name.trim();
		if name.is_empty() {
			out.push("Type the login name.".to_owned());
		} else if name.chars().count() > NAME_MAX {
			out.push("Login names are at most 128 characters.".to_owned());
		} else if name.chars().any(char::is_control) {
			out.push("Login names can't contain control characters.".to_owned());
		}
		if let Some(c) = current {
			if c.system() {
				out.push("SQL Server's own ##…## logins aren't changed by hand.".to_owned());
			}
			if c.definition.kind != self.kind {
				out.push("A login keeps the way it signs in: create another one instead.".to_owned());
			}
		} else {
			match self.kind {
				PrincipalType::Sql if self.password_text().is_none() => out.push("Type a password.".to_owned()),
				PrincipalType::Sql if name.contains('\\') => {
					out.push("SQL Server login names can't contain \\ (that is a Windows login).".to_owned());
				}
				PrincipalType::WindowsUser | PrincipalType::WindowsGroup if !name.contains('\\') => {
					out.push("Windows logins are DOMAIN\\name.".to_owned());
				}
				PrincipalType::Certificate | PrincipalType::AsymmetricKey => {
					out.push("SSMW creates SQL, Windows and Microsoft Entra logins.".to_owned());
				}
				_ => {}
			}
		}
		if self.is_sql() {
			self.sql_problems(current, &mut out);
		}
		let long = |v: &Option<String>| v.as_ref().is_some_and(|v| v.chars().count() > NAME_MAX);
		if long(&self.default_database) || long(&self.default_language) || long(&self.credential) {
			out.push("Database, language and credential names are at most 128 characters.".to_owned());
		}
		self.mapping_problems(&mut out);
		// sa never leaves sysadmin.
		let sa = current.is_some_and(|c| c.definition.built_in && !c.system());
		out.extend(membership_problems(&self.server_roles, sa.then_some("sysadmin")));
		out
	}

	fn mapping_problems(&self, out: &mut Vec<String>) {
		let bad = |n: &str| n.trim().is_empty() || n.chars().count() > NAME_MAX || n.chars().any(char::is_control);
		for (i, m) in self.mappings.iter().enumerate().filter(|(_, m)| m.seen != m.want) {
			if self.mappings[..i].iter().any(|o| o.database == m.database) {
				out.push(format!("{}: one change per database.", m.database));
			}
			if bad(&m.database) {
				out.push("That isn't a database name.".to_owned());
			}
			if m.seen.as_ref().is_some_and(DbUser::is_owner) {
				out.push(format!(
					"{}: the login owns the database (its user is dbo); change the owner instead.",
					m.database
				));
			}
			if let Some(want) = &m.want {
				if bad(&want.name) || want.default_schema.as_deref().is_some_and(bad) {
					out.push(format!(
						"{}: type a user name (and schema) of up to 128 characters.",
						m.database
					));
				}
				if want.is_owner() && !m.seen.as_ref().is_some_and(DbUser::is_owner) {
					out.push(format!("{}: dbo is the database owner's user.", m.database));
				}
			}
		}
	}

	fn sql_problems(&self, current: Option<&LoginDetails>, out: &mut Vec<String>) {
		let password = self.password_text();
		if password.is_some_and(|p| p.chars().count() > NAME_MAX) {
			out.push("Passwords are at most 128 characters.".to_owned());
		}
		// A control character could end the batch inside the literal, and SQL Server's error would quote the rest.
		if password.is_some_and(|p| p.chars().any(char::is_control)) {
			out.push("Passwords can't contain control characters.".to_owned());
		}
		if self.check_expiration && !self.check_policy {
			out.push("Enforcing password expiration needs the password policy.".to_owned());
		}
		if self.must_change && !(self.check_policy && self.check_expiration) {
			out.push("Changing the password at the next sign-in needs the policy and expiration.".to_owned());
		}
		let was_must_change = current.is_some_and(|c| c.must_change);
		if password.is_none() && current.is_some() && self.must_change != was_must_change {
			out.push(if self.must_change {
				"Type a new password to make the login change it at the next sign-in.".to_owned()
			} else {
				"Type a new password to stop the login having to change it.".to_owned()
			});
		}
		if password.is_none() && self.unlock && current.is_some_and(|c| c.locked) && self.must_change {
			out.push("Type a new password to unlock a login that must change its password.".to_owned());
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn details(must_change: bool, locked: bool) -> LoginDetails {
		LoginDetails {
			definition: LoginDefinition {
				name: "app".into(),
				kind: PrincipalType::Sql,
				default_database: Some("master".into()),
				default_language: Some("us_english".into()),
				check_policy: true,
				check_expiration: true,
				disabled: false,
				mapped_to: None,
				built_in: false,
			},
			must_change,
			locked,
			connect_granted: true,
			connect_denied: false,
			credential: None,
		}
	}

	#[test]
	fn a_new_sql_login_needs_a_name_and_a_password() {
		let mut c = LoginChange::new_sql(" ");
		assert_eq!(c.problems(None).len(), 2);
		c.name = "app".into();
		c.password = Some(Secret("Str0ng!pass".into()));
		assert_eq!(c.problems(None), Vec::<String>::new());
		c.check_policy = false;
		c.check_expiration = true;
		assert_eq!(c.problems(None).len(), 1, "expiration without the policy");
	}

	#[test]
	fn windows_logins_name_their_domain_and_certificates_are_not_created() {
		let mut c = LoginChange::new_sql("alice");
		c.kind = PrincipalType::WindowsUser;
		assert_eq!(c.problems(None).len(), 1);
		c.name = "CORP\\alice".into();
		assert_eq!(c.problems(None), Vec::<String>::new());
		c.kind = PrincipalType::Certificate;
		assert_eq!(c.problems(None).len(), 1);
	}

	#[test]
	fn user_mapping_keeps_the_owners_dbo() {
		let mut c = LoginChange::new_sql("app");
		c.password = Some(Secret("Str0ng!pass".into()));
		let user = |name: &str| {
			Some(DbUser {
				name: name.into(),
				default_schema: None,
			})
		};
		c.mappings = vec![MappingChange {
			database: "Shop".into(),
			seen: None,
			want: user("app"),
		}];
		assert_eq!(c.problems(None), Vec::<String>::new());
		c.mappings[0].want = user(" ");
		assert_eq!(c.problems(None).len(), 1);
		c.mappings[0] = MappingChange {
			database: "Shop".into(),
			seen: user("dbo"),
			want: None,
		};
		assert_eq!(c.problems(None).len(), 1);
		// dbo in any case is the owner's; one change per database.
		c.mappings[0] = MappingChange {
			database: "Shop".into(),
			seen: None,
			want: user("DBO"),
		};
		assert_eq!(c.problems(None).len(), 1);
		c.mappings = vec![
			MappingChange {
				database: "Shop".into(),
				seen: None,
				want: user("app"),
			};
			2
		];
		assert_eq!(c.problems(None).len(), 1);
	}

	#[test]
	fn must_change_and_unlock_follow_sql_servers_rules() {
		let now = details(false, false);
		let mut c = LoginChange::from_details(&now);
		assert_eq!(c.problems(Some(&now)), Vec::<String>::new());
		c.must_change = true;
		assert_eq!(c.problems(Some(&now)).len(), 1, "needs a new password");
		c.password = Some(Secret("N3w!password".into()));
		assert_eq!(c.problems(Some(&now)), Vec::<String>::new());
		let locked = details(true, true);
		let mut c = LoginChange::from_details(&locked);
		c.unlock = true;
		assert_eq!(c.problems(Some(&locked)).len(), 1);
		let mut system = details(false, false);
		system.definition.name = "##MS_PolicyTsqlExecutionLogin##".into();
		assert!(system.system());
		assert_eq!(LoginChange::from_details(&system).problems(Some(&system)).len(), 1);
	}
}
