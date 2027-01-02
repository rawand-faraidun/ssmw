//! Database users as the User page shows and changes them (SSMS: Database User - New, User Properties). A contained
//! user's password travels as a [`Secret`] and is never shown, scripted into a query window or logged.

use serde::{Deserialize, Serialize};

use crate::Secret;
use crate::metadata::{PrincipalType, UserAuthentication, UserDefinition};
use crate::roles::{RoleMembership, membership_problems};
use crate::security::NAME_MAX;

/// How a new user signs in (SSMS's user types; certificate and key users are shown, not created).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserKind {
	/// A user of a server login (`FOR LOGIN`).
	Login,
	/// No login: impersonation, signing, ownership (`WITHOUT LOGIN`).
	NoLogin,
	/// A contained user with its own password (needs a contained database, or Azure SQL Database).
	Password,
	/// A Microsoft Entra user or group (`FROM EXTERNAL PROVIDER`).
	External,
	/// Existing users of other kinds (certificate, asymmetric key, contained Windows): only their name and default
	/// schema change here.
	Other,
}

impl UserKind {
	/// What kind an existing user is.
	pub fn of(u: &UserDefinition) -> Self {
		match (u.kind, u.authentication) {
			(PrincipalType::Certificate | PrincipalType::AsymmetricKey, _) => Self::Other,
			(_, UserAuthentication::Instance) => Self::Login,
			(PrincipalType::WindowsUser | PrincipalType::WindowsGroup, _) if u.login.is_some() => Self::Login,
			(_, UserAuthentication::Database) => Self::Password,
			(_, UserAuthentication::External) => Self::External,
			(PrincipalType::Sql, UserAuthentication::None) => Self::NoLogin,
			_ => Self::Other,
		}
	}

	/// Contained users have their own default language.
	pub const fn contained(self) -> bool {
		matches!(self, Self::Password | Self::External)
	}
}

/// What the User page needs: the user (`None`: a new one) and the lists it picks from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UserForm {
	pub user: Option<UserDefinition>,
	/// The server's logins (where they are visible).
	pub logins: Vec<String>,
	pub schemas: Vec<String>,
	pub languages: Vec<String>,
	/// Users with a password can be made here: a contained database, or Azure SQL Database.
	pub contained: bool,
	/// The schemas the user owns (dropping it fails until they get another owner).
	pub owned_schemas: Vec<String>,
	/// Every database role but public, and whether the user is in it (Membership).
	pub roles: Vec<RoleMembership>,
}

/// A new database user, or the changes to one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserChange {
	pub database: String,
	/// The user's name now; `None` for a new user.
	pub original: Option<String>,
	/// Its name after the change (a rename when it differs from `original`).
	pub name: String,
	pub kind: UserKind,
	/// [`UserKind::Login`]: the login (for an existing user, a different one remaps it).
	pub login: Option<String>,
	/// [`UserKind::Password`]: the password (new users), or a new one (`None`: unchanged).
	pub password: Option<Secret>,
	/// `None` or empty: `dbo` for a new user, unchanged for an existing one.
	pub default_schema: Option<String>,
	/// Contained users only; `None` or empty: the database's (new) or unchanged.
	pub default_language: Option<String>,
	/// Membership: only the roles ticked or cleared.
	pub roles: Vec<RoleMembership>,
}

/// The names every database has for itself.
const BUILT_IN: [&str; 4] = ["dbo", "guest", "sys", "INFORMATION_SCHEMA"];

fn text(value: Option<&String>) -> Option<&str> {
	value.map(|v| v.trim()).filter(|v| !v.is_empty())
}

impl UserChange {
	/// A new user of the login with the same name.
	pub fn new_in(database: &str) -> Self {
		Self {
			database: database.to_owned(),
			original: None,
			name: String::new(),
			kind: UserKind::Login,
			login: None,
			password: None,
			default_schema: None,
			default_language: None,
			roles: Vec::new(),
		}
	}

	/// The page's starting values for an existing user.
	pub fn from_user(database: &str, u: &UserDefinition) -> Self {
		Self {
			database: database.to_owned(),
			original: Some(u.name.clone()),
			name: u.name.clone(),
			kind: UserKind::of(u),
			login: u.login.clone(),
			password: None,
			default_schema: u.default_schema.clone(),
			default_language: u.default_language.clone(),
			roles: Vec::new(),
		}
	}

	pub fn password_text(&self) -> Option<&str> {
		self
			.password
			.as_ref()
			.map(Secret::expose)
			.filter(|p| !p.is_empty() && self.kind == UserKind::Password)
	}

	pub fn login_name(&self) -> Option<&str> {
		text(self.login.as_ref())
	}

	pub fn schema(&self) -> Option<&str> {
		text(self.default_schema.as_ref())
	}

	/// The default language to set: contained users, in a database that takes them (`contained`).
	pub fn language(&self, contained: bool) -> Option<&str> {
		text(self.default_language.as_ref()).filter(|_| self.kind.contained() && contained)
	}

	/// What stops the change, given the user as it is now (`None`: a new one) and whether the database takes
	/// users with a password. Empty when it can go ahead.
	pub fn problems(&self, current: Option<&UserDefinition>, contained: bool) -> Vec<String> {
		let mut out = Vec::new();
		// sysname holds 128 UTF-16 code units.
		let bad = |n: &str| n.encode_utf16().count() > NAME_MAX || n.chars().any(char::is_control);
		let name = self.name.trim();
		if self.database.trim().is_empty() || bad(&self.database) {
			out.push("That isn't a database name.".to_owned());
		}
		if name.is_empty() {
			out.push("Type the user name.".to_owned());
		} else if bad(name) {
			out.push("User names are at most 128 characters, without control characters.".to_owned());
		} else if BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(name)) && current.is_none_or(|c| c.name != name) {
			out.push(format!("{name} comes with every database: pick another name."));
		}
		if [
			self.login.as_ref(),
			self.default_schema.as_ref(),
			self.default_language.as_ref(),
		]
		.into_iter()
		.any(|v| text(v).is_some_and(bad))
		{
			out.push("Login, schema and language names are at most 128 characters.".to_owned());
		}
		let password = self.password.as_ref().map(Secret::expose).filter(|p| !p.is_empty());
		if password.is_some_and(bad) {
			out.push("Passwords are at most 128 characters, without control characters.".to_owned());
		}
		let language = text(self.default_language.as_ref()).filter(|_| self.kind.contained());
		if !contained && language.is_some() && language != current.and_then(|c| c.default_language.as_deref()) {
			out.push("A default language needs a contained database.".to_owned());
		}
		match current {
			Some(c) => {
				if matches!(c.kind, PrincipalType::Certificate | PrincipalType::AsymmetricKey)
					&& self.schema().is_some_and(|s| Some(s) != c.default_schema.as_deref())
				{
					out.push("Users mapped to a certificate or key have no default schema.".to_owned());
				}
				if c.built_in {
					out.push(format!("{} comes with every database and isn't changed here.", c.name));
				}
				if UserKind::of(c) != self.kind {
					out.push("A user keeps the way it signs in: create another one instead.".to_owned());
				}
				if self.kind == UserKind::Login && self.login_name().is_none() && c.login.is_some() {
					out.push("Pick the login.".to_owned());
				}
			}
			None => match self.kind {
				UserKind::Login if self.login_name().is_none() => out.push("Pick the login.".to_owned()),
				UserKind::Password if password.is_none() => out.push("Type a password.".to_owned()),
				UserKind::Password if !contained => out.push(
					"Users with a password need a contained database (CONTAINMENT = PARTIAL) or Azure SQL Database.".to_owned(),
				),
				UserKind::Other => out
					.push("SSMW creates users of a login, without login, with a password and Microsoft Entra users.".to_owned()),
				_ => {}
			},
		}
		out.extend(membership_problems(&self.roles, None));
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn user(kind: PrincipalType, authentication: UserAuthentication, login: Option<&str>) -> UserDefinition {
		UserDefinition {
			name: "app".into(),
			kind,
			authentication,
			login: login.map(Into::into),
			default_schema: Some("dbo".into()),
			default_language: None,
			mapped_to: None,
			built_in: false,
		}
	}

	#[test]
	fn users_keep_their_kind() {
		use PrincipalType as P;
		use UserAuthentication as A;
		assert_eq!(UserKind::of(&user(P::Sql, A::Instance, Some("app"))), UserKind::Login);
		assert_eq!(UserKind::of(&user(P::Sql, A::None, None)), UserKind::NoLogin);
		assert_eq!(UserKind::of(&user(P::Sql, A::Database, None)), UserKind::Password);
		assert_eq!(
			UserKind::of(&user(P::ExternalUser, A::External, None)),
			UserKind::External
		);
		assert_eq!(UserKind::of(&user(P::Certificate, A::None, None)), UserKind::Other);
		assert_eq!(
			UserKind::of(&user(P::WindowsUser, A::Windows, Some("CORP\\a"))),
			UserKind::Login
		);
		assert_eq!(UserKind::of(&user(P::WindowsUser, A::Windows, None)), UserKind::Other);
		let now = user(P::Sql, A::Instance, Some("app"));
		let mut c = UserChange::from_user("Shop", &now);
		assert_eq!(c.problems(Some(&now), false), Vec::<String>::new());
		c.kind = UserKind::NoLogin;
		assert_eq!(c.problems(Some(&now), false).len(), 1);
	}

	#[test]
	fn new_users_need_what_their_kind_takes() {
		let mut c = UserChange::new_in("Shop");
		assert_eq!(c.problems(None, false).len(), 2, "a name and a login");
		c.name = "app".into();
		c.login = Some("app".into());
		assert_eq!(c.problems(None, false), Vec::<String>::new());
		c.name = "Guest".into();
		assert_eq!(c.problems(None, false).len(), 1);
		c.name = "app".into();
		c.kind = UserKind::Password;
		assert_eq!(c.problems(None, true).len(), 1, "a password");
		c.password = Some(Secret("Str0ng!pass".into()));
		assert_eq!(c.problems(None, true), Vec::<String>::new());
		assert_eq!(c.problems(None, false).len(), 1, "not contained");
		c.default_schema = Some("x".repeat(129));
		assert_eq!(c.problems(None, true).len(), 1);
		assert_eq!(c.language(true), None);
		c.default_language = Some(" Deutsch ".into());
		assert_eq!(c.language(true), Some("Deutsch"));
		assert_eq!(c.language(false), None);
		assert_eq!(
			c.problems(None, false).len(),
			3,
			"not contained: no password users, no language"
		);
	}
}
