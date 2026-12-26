//! The User page's changes as T-SQL, run in the user's database: one `CREATE USER` for a new user, or one
//! `ALTER USER` taking it from how it is now to how the page has it.
//!
//! A contained user's password goes into the text only for the server's own Save ([`Password::Typed`]). The script
//! a window shows ([`Password::Hidden`]) never has it: a new user gets a random one SQL Server makes up while the
//! script runs, and a new password for an existing user is left out with a note.

use ssmw_domain::database_user::{UserChange, UserKind};
use ssmw_domain::metadata::UserDefinition;
use ssmw_tsql::{QuoteError, quote_ident};

use crate::login::{Password, Piece, assemble};
use crate::principal::random_password_statement;

/// Why a user change can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UserError {
	#[error("{}", .0.join(" "))]
	Invalid(Vec<String>),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

/// The statements for `change` (`current`: the user as it is now; `None`: create it; `contained`: the database
/// takes users with a password), then its Membership changes — in one transaction when there is more than one.
/// Empty when nothing changes. With a password, the text is built in one allocation (no partial copies left in
/// freed memory); the caller wipes it.
///
/// # Errors
/// [`UserError::Invalid`] with what stops the change ([`UserChange::problems`]); names that can't be quoted.
pub fn user_script(
	change: &UserChange,
	current: Option<&UserDefinition>,
	contained: bool,
	password: Password,
) -> Result<String, UserError> {
	let problems = change.problems(current, contained);
	if !problems.is_empty() {
		return Err(UserError::Invalid(problems));
	}
	let name = quote_ident(change.name.trim())?;
	let typed = change.password_text().filter(|_| password == Password::Typed);
	let mut pieces = Vec::new();
	match current {
		None => create(change, &name, contained, typed.is_some(), &mut pieces)?,
		Some(now) => alter(change, now, &name, contained, typed.is_some(), &mut pieces)?,
	}
	for m in &change.roles {
		let how = if m.member { "ADD" } else { "DROP" };
		pieces.push(Piece::Text(format!(
			"ALTER ROLE {} {how} MEMBER {name};\n",
			quote_ident(m.role.trim())?
		)));
	}
	Ok(assemble(&pieces, typed))
}

/// `lead` and the options, or nothing without options.
fn with_options(lead: &str, options: &[String]) -> String {
	if options.is_empty() {
		String::new()
	} else {
		format!("{lead}{}", options.join(", "))
	}
}

fn create(
	change: &UserChange,
	name: &str,
	contained: bool,
	typed: bool,
	pieces: &mut Vec<Piece>,
) -> Result<(), QuoteError> {
	let mut options = Vec::new();
	if let Some(s) = change.schema() {
		options.push(format!("DEFAULT_SCHEMA = {}", quote_ident(s)?));
	}
	if let Some(l) = change.language(contained) {
		options.push(format!("DEFAULT_LANGUAGE = {}", quote_ident(l)?));
	}
	let with = with_options(" WITH ", &options);
	let statement = match change.kind {
		UserKind::Login => Piece::Text(format!(
			"CREATE USER {name} FOR LOGIN {}{with};\n",
			quote_ident(change.login_name().unwrap_or_default())?
		)),
		UserKind::NoLogin => Piece::Text(format!("CREATE USER {name} WITHOUT LOGIN{with};\n")),
		UserKind::External => Piece::Text(format!("CREATE USER {name} FROM EXTERNAL PROVIDER{with};\n")),
		UserKind::Password if typed => Piece::Password {
			before: format!("CREATE USER {name} WITH PASSWORD = "),
			after: format!("{};\n", with_options(", ", &options)),
		},
		UserKind::Password => {
			pieces.push(Piece::Text(
				"-- The password isn't in the script: SQL Server makes up a random one here (Create user sets the one \
				 you typed).\n"
					.to_owned(),
			));
			Piece::Text(random_password_statement(
				change.name.trim(),
				&format!("CREATE USER {name} WITH "),
				&with_options(", ", &options),
			))
		}
		UserKind::Other => return Ok(()),
	};
	pieces.push(statement);
	Ok(())
}

fn alter(
	change: &UserChange,
	now: &UserDefinition,
	name: &str,
	contained: bool,
	typed: bool,
	pieces: &mut Vec<Piece>,
) -> Result<(), QuoteError> {
	let mut options = Vec::new();
	if change.name.trim() != now.name {
		options.push(format!("NAME = {name}"));
	}
	if let Some(s) = change.schema().filter(|s| Some(*s) != now.default_schema.as_deref()) {
		options.push(format!("DEFAULT_SCHEMA = {}", quote_ident(s)?));
	}
	if change.kind == UserKind::Login
		&& let Some(l) = change.login_name().filter(|l| Some(*l) != now.login.as_deref())
	{
		options.push(format!("LOGIN = {}", quote_ident(l)?));
	}
	if let Some(l) = change
		.language(contained)
		.filter(|l| Some(*l) != now.default_language.as_deref())
	{
		options.push(format!("DEFAULT_LANGUAGE = {}", quote_ident(l)?));
	}
	let target = quote_ident(&now.name)?;
	if typed {
		pieces.push(Piece::Password {
			before: format!("ALTER USER {target} WITH PASSWORD = "),
			after: format!("{};\n", with_options(", ", &options)),
		});
		return Ok(());
	}
	if change.password_text().is_some() {
		pieces.push(Piece::Text(
			"-- The new password isn't in the script: Save sets it (ALTER USER … WITH PASSWORD = N'…').\n".to_owned(),
		));
	}
	if !options.is_empty() {
		pieces.push(Piece::Text(format!(
			"ALTER USER {target}{};\n",
			with_options(" WITH ", &options)
		)));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Secret;
	use ssmw_domain::metadata::{PrincipalType, UserAuthentication};
	use ssmw_domain::roles::RoleMembership;

	use super::*;

	fn existing(authentication: UserAuthentication, login: Option<&str>) -> UserDefinition {
		UserDefinition {
			name: "app".into(),
			kind: PrincipalType::Sql,
			authentication,
			login: login.map(Into::into),
			default_schema: Some("dbo".into()),
			default_language: None,
			mapped_to: None,
			built_in: false,
		}
	}

	#[test]
	fn new_users_are_one_create() {
		let mut c = UserChange::new_in("Shop");
		c.name = "app]x".into();
		c.login = Some("app".into());
		c.default_schema = Some("sales".into());
		assert_eq!(
			user_script(&c, None, false, Password::Hidden).expect("script"),
			"CREATE USER [app]]x] FOR LOGIN [app] WITH DEFAULT_SCHEMA = [sales];\n"
		);
		c.kind = UserKind::NoLogin;
		c.default_schema = None;
		assert_eq!(
			user_script(&c, None, false, Password::Hidden).expect("script"),
			"CREATE USER [app]]x] WITHOUT LOGIN;\n"
		);
		c.kind = UserKind::Password;
		c.password = Some(Secret("it's-Secret1".into()));
		c.default_language = Some("Deutsch".into());
		assert_eq!(
			user_script(&c, None, true, Password::Typed).expect("script"),
			"CREATE USER [app]]x] WITH PASSWORD = N'it''s-Secret1', DEFAULT_LANGUAGE = [Deutsch];\n"
		);
		let hidden = user_script(&c, None, true, Password::Hidden).expect("script");
		assert!(
			!hidden.contains("Secret1") && hidden.contains("CRYPT_GEN_RANDOM"),
			"{hidden}"
		);
		assert!(user_script(&c, None, false, Password::Typed).is_err(), "not contained");
	}

	#[test]
	fn existing_users_are_one_alter() {
		let now = existing(UserAuthentication::Instance, Some("app"));
		let mut c = UserChange::from_user("Shop", &now);
		assert_eq!(user_script(&c, Some(&now), false, Password::Typed).expect("script"), "");
		c.name = "app2".into();
		c.default_schema = Some("sales".into());
		c.login = Some("app_login".into());
		assert_eq!(
			user_script(&c, Some(&now), false, Password::Typed).expect("script"),
			"ALTER USER [app] WITH NAME = [app2], DEFAULT_SCHEMA = [sales], LOGIN = [app_login];\n"
		);
		let now = existing(UserAuthentication::Database, None);
		let mut c = UserChange::from_user("Shop", &now);
		c.password = Some(Secret("N3w-pass".into()));
		assert_eq!(
			user_script(&c, Some(&now), true, Password::Typed).expect("script"),
			"ALTER USER [app] WITH PASSWORD = N'N3w-pass';\n"
		);
		let hidden = user_script(&c, Some(&now), true, Password::Hidden).expect("script");
		assert!(
			hidden.starts_with("-- The new password") && !hidden.contains("N3w"),
			"{hidden}"
		);
		c.default_language = Some("Deutsch".into());
		assert_eq!(
			user_script(&c, Some(&now), true, Password::Typed).expect("script"),
			"ALTER USER [app] WITH PASSWORD = N'N3w-pass', DEFAULT_LANGUAGE = [Deutsch];\n"
		);
		c.kind = UserKind::NoLogin;
		assert!(user_script(&c, Some(&now), true, Password::Typed).is_err());
	}

	#[test]
	fn membership_follows_in_the_same_transaction() {
		let now = existing(UserAuthentication::Instance, Some("app"));
		let mut c = UserChange::from_user("Shop", &now);
		let role = |role: &str, member| RoleMembership {
			role: role.into(),
			member,
		};
		c.roles = vec![role("db_datareader", true)];
		assert_eq!(
			user_script(&c, Some(&now), false, Password::Typed).expect("script"),
			"ALTER ROLE [db_datareader] ADD MEMBER [app];\n"
		);
		c.name = "app2".into();
		c.roles.push(role("old]r", false));
		let script = user_script(&c, Some(&now), false, Password::Typed).expect("script");
		assert!(
			script.contains(
				"BEGIN TRANSACTION;\nALTER USER [app] WITH NAME = [app2];\nALTER ROLE [db_datareader] ADD MEMBER [app2];\n\
				 ALTER ROLE [old]]r] DROP MEMBER [app2];\nCOMMIT TRANSACTION;"
			),
			"{script}"
		);
		c.roles = vec![role("public", true)];
		assert!(user_script(&c, Some(&now), false, Password::Typed).is_err());
	}
}
