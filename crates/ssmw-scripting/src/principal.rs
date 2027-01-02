//! Script Login / User As CREATE / DROP (SSMS: Script Login as, Script User as). Passwords and SIDs are never
//! scripted: like SSMS, a SQL login is created disabled with a random password — one SQL Server makes up while the
//! script runs (`CRYPT_GEN_RANDOM`), so it never appears in the script, a file or the browser.

use std::fmt::Write as _;

use ssmw_domain::metadata::{LoginDefinition, PrincipalType, ScriptAction, UserAuthentication, UserDefinition};
use ssmw_tsql::{QuoteError, quote_ident, quote_string};

use crate::maintenance::use_database;

/// Why an object (login, user, schema, …) can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ObjectScriptError {
	#[error("SSMW can't script {0}.")]
	Unsupported(String),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

/// `prefix PASSWORD = N'<random>'suffix;` run through `sp_executesql`, the password made up on the server: 48 hex
/// digits and `!` (three of the four kinds the policy counts), never one containing `principal`'s name of three or
/// more characters, which the policy refuses. Nothing fixed in it can hold such a name, so the loop ends.
/// No `GO` after it.
pub(crate) fn random_password_statement(principal: &str, prefix: &str, suffix: &str) -> String {
	const RANDOM: &str = "CONVERT(nvarchar(64), CRYPT_GEN_RANDOM(24), 2) + N'!'";
	format!(
		"DECLARE @password nvarchar(64) = {RANDOM};\n\
		 WHILE LEN({0}) >= 3 AND CHARINDEX({0} COLLATE Latin1_General_CI_AS, @password) > 0\n\tSET @password = {RANDOM};\n\
		 DECLARE @create nvarchar(max) = {1} + QUOTENAME(@password, '''') + {2};\n\
		 EXEC sys.sp_executesql @create;\n",
		quote_string(principal),
		quote_string(&format!("{prefix}PASSWORD = N")),
		quote_string(&format!("{suffix};"))
	)
}

/// [`random_password_statement`], then `GO`.
fn with_random_password(principal: &str, prefix: &str, suffix: &str) -> String {
	random_password_statement(principal, prefix, suffix) + "GO\n"
}

/// `, NAME = [value]` for the options that are set.
fn options(list: &[(&str, Option<&String>)]) -> Result<String, QuoteError> {
	let mut out = String::new();
	for (name, value) in list {
		if let Some(value) = value {
			let _ = write!(out, ", {name} = {}", quote_ident(value)?);
		}
	}
	Ok(out)
}

/// `CREATE LOGIN` (and `ALTER LOGIN … DISABLE` when it is disabled), `DROP LOGIN`, or both (the DROP first), after
/// `USE [database]` when given (`master`; leave it out on Azure SQL Database, which has no `USE`).
///
/// # Errors
/// [`ObjectScriptError::Unsupported`] for `sa` and SQL Server's own `##…##` logins, and a mapped login without its
/// certificate or key; bad names.
pub fn login_script(
	l: &LoginDefinition,
	action: ScriptAction,
	database: Option<&str>,
) -> Result<String, ObjectScriptError> {
	if l.built_in {
		return Err(ObjectScriptError::Unsupported(format!(
			"{}: it comes with SQL Server",
			l.name
		)));
	}
	let name = quote_ident(&l.name)?;
	let mut out = database.map(use_database).transpose()?.unwrap_or_default();
	if action.drops() {
		let _ = write!(
			out,
			"IF EXISTS (SELECT 1 FROM sys.server_principals WHERE name = {})\n\tDROP LOGIN {name};\nGO\n",
			quote_string(&l.name)
		);
	}
	if !action.creates() {
		return Ok(out);
	}
	let defaults = options(&[
		("DEFAULT_DATABASE", l.default_database.as_ref()),
		("DEFAULT_LANGUAGE", l.default_language.as_ref()),
	])?;
	let mut disabled = l.disabled;
	match l.kind {
		PrincipalType::Sql => {
			out.push_str(
				"-- Created disabled with a random password SQL Server makes up (nobody sees it): give it one with\n\
				 -- ALTER LOGIN … WITH PASSWORD, then ENABLE it.\n",
			);
			let policy = format!(
				", CHECK_EXPIRATION = {}, CHECK_POLICY = {}",
				if l.check_expiration { "ON" } else { "OFF" },
				if l.check_policy { "ON" } else { "OFF" }
			);
			// Disabled in the same statement: no moment where it could be used.
			out.push_str(&with_random_password(
				&l.name,
				&format!("CREATE LOGIN {name} WITH "),
				&format!("{defaults}{policy}; ALTER LOGIN {name} DISABLE"),
			));
			disabled = false;
		}
		PrincipalType::WindowsUser | PrincipalType::WindowsGroup => {
			let with = defaults
				.strip_prefix(", ")
				.map(|o| format!(" WITH {o}"))
				.unwrap_or_default();
			let _ = write!(out, "CREATE LOGIN {name} FROM WINDOWS{with};\nGO\n");
		}
		PrincipalType::ExternalUser | PrincipalType::ExternalGroup => {
			// SQL Server 2022 takes no other options here, so the defaults follow in ALTER LOGIN.
			let _ = write!(
				out,
				"-- A login created WITH OBJECT_ID (under another name than the Entra one) needs it again here.\n\
				 CREATE LOGIN {name} FROM EXTERNAL PROVIDER;\nGO\n"
			);
			if let Some(options) = defaults.strip_prefix(", ") {
				let _ = write!(out, "ALTER LOGIN {name} WITH {options};\nGO\n");
			}
		}
		PrincipalType::Certificate | PrincipalType::AsymmetricKey => {
			let Some(source) = &l.mapped_to else {
				return Err(ObjectScriptError::Unsupported(format!(
					"login {} (its certificate or key isn't visible)",
					l.name
				)));
			};
			let what = if l.kind == PrincipalType::Certificate {
				"CERTIFICATE"
			} else {
				"ASYMMETRIC KEY"
			};
			let _ = write!(out, "CREATE LOGIN {name} FROM {what} {};\nGO\n", quote_ident(source)?);
		}
	}
	if disabled {
		let _ = write!(out, "ALTER LOGIN {name} DISABLE;\nGO\n");
	}
	Ok(out)
}

/// `CREATE USER`, `DROP USER IF EXISTS`, or both (the DROP first), after `USE [database]` when given (leave it out
/// on Azure SQL Database).
///
/// # Errors
/// [`ObjectScriptError::Unsupported`] for the built-in users and a mapped user without its certificate or key.
pub fn user_script(
	u: &UserDefinition,
	action: ScriptAction,
	database: Option<&str>,
) -> Result<String, ObjectScriptError> {
	if u.built_in {
		return Err(ObjectScriptError::Unsupported(format!(
			"{}: it comes with every database",
			u.name
		)));
	}
	let name = quote_ident(&u.name)?;
	let mut out = database.map(use_database).transpose()?.unwrap_or_default();
	if action.drops() {
		let _ = write!(out, "DROP USER IF EXISTS {name};\nGO\n");
	}
	if !action.creates() {
		return Ok(out);
	}
	// A contained user's own language (users of a login take the login's).
	let contained = u.login.is_none()
		&& matches!(
			u.authentication,
			UserAuthentication::Database | UserAuthentication::Windows | UserAuthentication::External
		);
	let language = if contained { u.default_language.as_ref() } else { None };
	let defaults = options(&[
		("DEFAULT_SCHEMA", u.default_schema.as_ref()),
		("DEFAULT_LANGUAGE", language),
	])?;
	let with = |prefix: &str| {
		defaults
			.strip_prefix(", ")
			.map(|o| format!("{prefix}{o}"))
			.unwrap_or_default()
	};
	let login = u.login.as_ref().map(|l| quote_ident(l)).transpose()?;
	match (u.kind, u.authentication) {
		(PrincipalType::Certificate | PrincipalType::AsymmetricKey, _) => {
			let Some(source) = &u.mapped_to else {
				return Err(ObjectScriptError::Unsupported(format!(
					"user {} (its certificate or key isn't visible)",
					u.name
				)));
			};
			let what = if u.kind == PrincipalType::Certificate {
				"CERTIFICATE"
			} else {
				"ASYMMETRIC KEY"
			};
			let _ = write!(out, "CREATE USER {name} FOR {what} {};\nGO\n", quote_ident(source)?);
		}
		(PrincipalType::Sql, UserAuthentication::Database) => {
			out.push_str(
				"-- A contained user, created with a random password SQL Server makes up (nobody sees it): give it\n\
				 -- one with ALTER USER … WITH PASSWORD.\n",
			);
			out.push_str(&with_random_password(
				&u.name,
				&format!("CREATE USER {name} WITH "),
				&defaults,
			));
		}
		// A user of a login (a Windows user may be one under another name). Where the login isn't visible — Azure SQL
		// Database's user databases show only your own, elsewhere it takes VIEW ANY DEFINITION — it is assumed to
		// have the user's name, and the script says so.
		(kind, UserAuthentication::Instance | UserAuthentication::Windows)
			if login.is_some() || u.authentication == UserAuthentication::Instance =>
		{
			let login = login.unwrap_or_else(|| {
				out.push_str("-- Its login isn't visible from here: assumed to have the same name.\n");
				name.clone()
			});
			let from = if matches!(kind, PrincipalType::ExternalUser | PrincipalType::ExternalGroup) {
				"FROM"
			} else {
				"FOR"
			};
			let _ = write!(out, "CREATE USER {name} {from} LOGIN {login}{};\nGO\n", with(" WITH "));
		}
		(PrincipalType::ExternalUser | PrincipalType::ExternalGroup, _) => {
			let _ = write!(
				out,
				"CREATE USER {name} FROM EXTERNAL PROVIDER{};\nGO\n",
				with(" WITH ")
			);
		}
		// A contained Windows user.
		(PrincipalType::WindowsUser | PrincipalType::WindowsGroup, _) => {
			let _ = write!(out, "CREATE USER {name}{};\nGO\n", with(" WITH "));
		}
		_ => {
			let _ = write!(out, "CREATE USER {name} WITHOUT LOGIN{};\nGO\n", with(" WITH "));
		}
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn login(kind: PrincipalType) -> LoginDefinition {
		LoginDefinition {
			name: "app'user".into(),
			kind,
			default_database: Some("Sales".into()),
			default_language: Some("us_english".into()),
			check_policy: true,
			check_expiration: false,
			disabled: false,
			mapped_to: None,
			built_in: false,
		}
	}

	fn user(kind: PrincipalType, authentication: UserAuthentication) -> UserDefinition {
		UserDefinition {
			name: "app".into(),
			kind,
			authentication,
			login: Some("app'user".into()),
			default_schema: Some("sales".into()),
			default_language: Some("us_english".into()),
			mapped_to: None,
			built_in: false,
		}
	}

	#[test]
	fn sql_logins_get_a_random_password_and_start_disabled() {
		let script = login_script(&login(PrincipalType::Sql), ScriptAction::DropAndCreate, None).expect("script");
		assert_eq!(
			script,
			"IF EXISTS (SELECT 1 FROM sys.server_principals WHERE name = N'app''user')\n\tDROP LOGIN [app'user];\nGO\n\
			 -- Created disabled with a random password SQL Server makes up (nobody sees it): give it one with\n\
			 -- ALTER LOGIN … WITH PASSWORD, then ENABLE it.\n\
			 DECLARE @password nvarchar(64) = CONVERT(nvarchar(64), CRYPT_GEN_RANDOM(24), 2) + N'!';\n\
			 WHILE LEN(N'app''user') >= 3 AND CHARINDEX(N'app''user' COLLATE Latin1_General_CI_AS, @password) > 0\n\
			 \tSET @password = CONVERT(nvarchar(64), CRYPT_GEN_RANDOM(24), 2) + N'!';\n\
			 DECLARE @create nvarchar(max) = N'CREATE LOGIN [app''user] WITH PASSWORD = N' + QUOTENAME(@password, '''') + \
			 N', DEFAULT_DATABASE = [Sales], DEFAULT_LANGUAGE = [us_english], CHECK_EXPIRATION = OFF, CHECK_POLICY = ON; \
			 ALTER LOGIN [app''user] DISABLE;';\n\
			 EXEC sys.sp_executesql @create;\nGO\n"
		);
		let sa = LoginDefinition {
			built_in: true,
			..login(PrincipalType::Sql)
		};
		assert!(login_script(&sa, ScriptAction::DropAndCreate, None).is_err());
	}

	#[test]
	fn other_logins() {
		let windows = LoginDefinition {
			name: r"CORP\ann".into(),
			default_language: None,
			disabled: true,
			..login(PrincipalType::WindowsUser)
		};
		assert_eq!(
			login_script(&windows, ScriptAction::Create, None).expect("windows"),
			"CREATE LOGIN [CORP\\ann] FROM WINDOWS WITH DEFAULT_DATABASE = [Sales];\nGO\nALTER LOGIN [CORP\\ann] DISABLE;\nGO\n"
		);
		assert_eq!(
			login_script(&login(PrincipalType::ExternalUser), ScriptAction::Create, None).expect("entra"),
			"-- A login created WITH OBJECT_ID (under another name than the Entra one) needs it again here.\n\
			 CREATE LOGIN [app'user] FROM EXTERNAL PROVIDER;\nGO\n\
			 ALTER LOGIN [app'user] WITH DEFAULT_DATABASE = [Sales], DEFAULT_LANGUAGE = [us_english];\nGO\n"
		);
		let certificate = LoginDefinition {
			mapped_to: Some("SigningCert".into()),
			..login(PrincipalType::Certificate)
		};
		assert_eq!(
			login_script(&certificate, ScriptAction::Create, None).expect("certificate"),
			"CREATE LOGIN [app'user] FROM CERTIFICATE [SigningCert];\nGO\n"
		);
		assert!(login_script(&login(PrincipalType::AsymmetricKey), ScriptAction::Create, None).is_err());
	}

	#[test]
	fn users() {
		let script = |u: &UserDefinition| user_script(u, ScriptAction::Create, None).expect("script");
		assert_eq!(
			script(&user(PrincipalType::Sql, UserAuthentication::Instance)),
			"CREATE USER [app] FOR LOGIN [app'user] WITH DEFAULT_SCHEMA = [sales];\nGO\n"
		);
		let orphan = UserDefinition {
			login: None,
			default_schema: None,
			..user(PrincipalType::Sql, UserAuthentication::None)
		};
		assert_eq!(script(&orphan), "CREATE USER [app] WITHOUT LOGIN;\nGO\n");
		let contained = UserDefinition {
			login: None,
			..user(PrincipalType::Sql, UserAuthentication::Database)
		};
		assert!(script(&contained).contains(
			"DECLARE @create nvarchar(max) = N'CREATE USER [app] WITH PASSWORD = N' + QUOTENAME(@password, '''') + \
			 N', DEFAULT_SCHEMA = [sales], DEFAULT_LANGUAGE = [us_english];'"
		));
		// The login of a user isn't always visible (Azure SQL Database): assumed, and said.
		let unseen = UserDefinition {
			login: None,
			..user(PrincipalType::Sql, UserAuthentication::Instance)
		};
		assert_eq!(
			script(&unseen),
			"-- Its login isn't visible from here: assumed to have the same name.\n\
			 CREATE USER [app] FOR LOGIN [app] WITH DEFAULT_SCHEMA = [sales];\nGO\n"
		);
		// A Windows user of a login under another name; an Entra user of a login.
		let ann = UserDefinition {
			name: "ann".into(),
			login: Some(r"CORP\ann".into()),
			..user(PrincipalType::WindowsUser, UserAuthentication::Windows)
		};
		assert_eq!(
			script(&ann),
			"CREATE USER [ann] FOR LOGIN [CORP\\ann] WITH DEFAULT_SCHEMA = [sales];\nGO\n"
		);
		assert_eq!(
			script(&user(PrincipalType::ExternalUser, UserAuthentication::Instance)),
			"CREATE USER [app] FROM LOGIN [app'user] WITH DEFAULT_SCHEMA = [sales];\nGO\n"
		);
		let entra = UserDefinition {
			login: None,
			..user(PrincipalType::ExternalUser, UserAuthentication::External)
		};
		assert_eq!(
			script(&entra),
			"CREATE USER [app] FROM EXTERNAL PROVIDER WITH DEFAULT_SCHEMA = [sales], DEFAULT_LANGUAGE = [us_english];\nGO\n"
		);
		let windows = UserDefinition {
			name: r"CORP\ann".into(),
			login: None,
			..user(PrincipalType::WindowsUser, UserAuthentication::Windows)
		};
		assert_eq!(
			script(&windows),
			"CREATE USER [CORP\\ann] WITH DEFAULT_SCHEMA = [sales], DEFAULT_LANGUAGE = [us_english];\nGO\n"
		);
		assert_eq!(
			user_script(
				&user(PrincipalType::Sql, UserAuthentication::Instance),
				ScriptAction::Drop,
				None
			)
			.expect("drop"),
			"DROP USER IF EXISTS [app];\nGO\n"
		);
		let dbo = UserDefinition {
			built_in: true,
			..user(PrincipalType::Sql, UserAuthentication::Instance)
		};
		assert!(user_script(&dbo, ScriptAction::Create, None).is_err());
		// Where it belongs, when the server has USE.
		assert_eq!(
			user_script(&orphan, ScriptAction::Drop, Some("Sales")).expect("use"),
			"USE [Sales];\nGO\nDROP USER IF EXISTS [app];\nGO\n"
		);
		assert!(
			login_script(&login(PrincipalType::ExternalUser), ScriptAction::Drop, Some("master"))
				.expect("use")
				.starts_with("USE [master];\nGO\nIF EXISTS")
		);
	}
}
