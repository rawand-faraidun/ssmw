//! The Login dialog's changes as T-SQL: `CREATE LOGIN` for a new one, or the `ALTER LOGIN` / `GRANT` / `DENY`
//! statements that take a login from how it is now to how the dialog has it — in one transaction when there is
//! more than one.
//!
//! The password goes into the text only for the server's own Save ([`Password::Typed`]), sent as a plain batch
//! (SQL Server masks such statements in traces and doesn't cache them). The script a window shows
//! ([`Password::Hidden`]) never has it: a new SQL login gets a random one SQL Server makes up while the script runs,
//! and a new password for an existing login is left out with a note.

use ssmw_domain::Secret;
use ssmw_domain::metadata::PrincipalType;
use ssmw_domain::security::{DbUser, LoginChange, LoginDetails};
use ssmw_tsql::{QuoteError, quote_ident, quote_string};

use crate::credential::push_literal;
use crate::principal::random_password_statement;

/// Whether the password is written into the script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Password {
	/// The typed password, for the server to run (never shown).
	Typed,
	/// Left out, for a query window.
	Hidden,
}

/// Why a login change can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoginError {
	#[error("{}", .0.join(" "))]
	Invalid(Vec<String>),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

/// A piece of the script: text, or a statement with the password between two texts.
pub(crate) enum Piece {
	Text(String),
	Password { before: String, after: String },
}

const fn on_off(on: bool) -> &'static str {
	if on { "ON" } else { "OFF" }
}

/// `, NAME = [value]` options for the values that are set.
fn named(options: &mut Vec<String>, name: &str, value: Option<&String>) -> Result<(), QuoteError> {
	if let Some(v) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) {
		options.push(format!("{name} = {}", quote_ident(v)?));
	}
	Ok(())
}

/// The statements for `change` (`current`: the login as it is now; `None`: create it). Empty when nothing changes.
///
/// # Errors
/// [`LoginError::Invalid`] with what stops the change ([`LoginChange::problems`]); names that can't be quoted.
pub fn login_script(
	change: &LoginChange,
	current: Option<&LoginDetails>,
	password: Password,
) -> Result<String, LoginError> {
	let problems = change.problems(current);
	if !problems.is_empty() {
		return Err(LoginError::Invalid(problems));
	}
	let name = quote_ident(change.name.trim())?;
	let typed = change
		.password
		.as_ref()
		.map(Secret::expose)
		.filter(|p| !p.is_empty() && change.is_sql());
	let mut pieces = Vec::new();
	match current {
		None => create(change, &name, typed.is_some(), password, &mut pieces)?,
		Some(now) => alter(change, now, &name, typed.is_some(), password, &mut pieces)?,
	}
	for m in &change.server_roles {
		let how = if m.member { "ADD" } else { "DROP" };
		pieces.push(Piece::Text(format!(
			"ALTER SERVER ROLE {} {how} MEMBER {name};\n",
			quote_ident(m.role.trim())?
		)));
	}
	mapping(change, &name, &mut pieces)?;
	let (enabled, connect) = current.map_or((true, true), |c| (!c.definition.disabled, c.may_connect()));
	if change.enabled != enabled {
		let how = if change.enabled { "ENABLE" } else { "DISABLE" };
		pieces.push(Piece::Text(format!("ALTER LOGIN {name} {how};\n")));
	}
	// GRANT also lifts a DENY, and gives back a revoked CONNECT SQL.
	if change.connect != connect {
		let how = if change.connect { "GRANT" } else { "DENY" };
		pieces.push(Piece::Text(format!("{how} CONNECT SQL TO {name};\n")));
	}
	Ok(assemble(&pieces, typed.filter(|_| password == Password::Typed)))
}

fn create(
	change: &LoginChange,
	name: &str,
	has_password: bool,
	password: Password,
	pieces: &mut Vec<Piece>,
) -> Result<(), LoginError> {
	let mut defaults = Vec::new();
	named(&mut defaults, "DEFAULT_DATABASE", change.default_database.as_ref())?;
	named(&mut defaults, "DEFAULT_LANGUAGE", change.default_language.as_ref())?;
	let mut credential = Vec::new();
	named(&mut credential, "CREDENTIAL", change.credential.as_ref())?;
	match change.kind {
		PrincipalType::Sql => {
			defaults.push(format!(
				"CHECK_POLICY = {}, CHECK_EXPIRATION = {}",
				on_off(change.check_policy),
				on_off(change.check_expiration)
			));
			defaults.extend(credential);
			let after = format!(
				"{}, {};\n",
				if change.must_change { " MUST_CHANGE" } else { "" },
				defaults.join(", ")
			);
			let before = format!("CREATE LOGIN {name} WITH PASSWORD = ");
			if password == Password::Typed && has_password {
				pieces.push(Piece::Password { before, after });
			} else {
				pieces.push(Piece::Text(
					"-- The password isn't in the script: SQL Server makes up a random one here (Create login sets the \
					 one you typed).\n"
						.to_owned(),
				));
				let suffix = after.trim_end().trim_end_matches(';');
				pieces.push(Piece::Text(random_password_statement(
					change.name.trim(),
					&format!("CREATE LOGIN {name} WITH "),
					suffix,
				)));
			}
		}
		PrincipalType::WindowsUser | PrincipalType::WindowsGroup => {
			let with = if defaults.is_empty() {
				String::new()
			} else {
				format!(" WITH {}", defaults.join(", "))
			};
			pieces.push(Piece::Text(format!("CREATE LOGIN {name} FROM WINDOWS{with};\n")));
			if !credential.is_empty() {
				pieces.push(Piece::Text(format!(
					"ALTER LOGIN {name} WITH {};\n",
					credential.join(", ")
				)));
			}
		}
		_ => {
			// SQL Server 2022 takes no other options after FROM EXTERNAL PROVIDER (Managed Instance does): the
			// defaults follow in ALTER LOGIN, which both take.
			pieces.push(Piece::Text(format!("CREATE LOGIN {name} FROM EXTERNAL PROVIDER;\n")));
			defaults.extend(credential);
			if !defaults.is_empty() {
				pieces.push(Piece::Text(format!(
					"ALTER LOGIN {name} WITH {};\n",
					defaults.join(", ")
				)));
			}
		}
	}
	Ok(())
}

fn alter(
	change: &LoginChange,
	now: &LoginDetails,
	name: &str,
	has_password: bool,
	password: Password,
	pieces: &mut Vec<Piece>,
) -> Result<(), LoginError> {
	let l = &now.definition;
	if change.name.trim() != l.name {
		pieces.push(Piece::Text(format!(
			"ALTER LOGIN {} WITH NAME = {name};\n",
			quote_ident(&l.name)?
		)));
	}
	let mut options = Vec::new();
	let differs = |want: Option<&String>, have: Option<&String>| {
		want
			.map(|w| w.trim())
			.filter(|w| !w.is_empty())
			.is_some_and(|w| Some(w) != have.map(String::as_str))
	};
	if differs(change.default_database.as_ref(), l.default_database.as_ref()) {
		named(&mut options, "DEFAULT_DATABASE", change.default_database.as_ref())?;
	}
	if differs(change.default_language.as_ref(), l.default_language.as_ref()) {
		named(&mut options, "DEFAULT_LANGUAGE", change.default_language.as_ref())?;
	}
	// How it signs in is the login's own (the browser's kind is only checked against it).
	let sql = l.kind == PrincipalType::Sql;
	let unlock = sql && change.unlock && now.locked;
	let hidden = password == Password::Hidden;
	// Without a password (or one the script leaves out), a lock goes when the policy is turned off and on again —
	// which also clears the password history; SQL Server refuses that while the login must change its password.
	let toggle = unlock && (!has_password || (hidden && !now.must_change));
	if toggle {
		pieces.push(Piece::Text(format!(
			"ALTER LOGIN {name} WITH CHECK_POLICY = OFF, CHECK_EXPIRATION = OFF; -- unlocks it\n"
		)));
	}
	if sql && (toggle || change.check_policy != l.check_policy || change.check_expiration != l.check_expiration) {
		options.push(format!(
			"CHECK_POLICY = {}, CHECK_EXPIRATION = {}",
			on_off(change.check_policy),
			on_off(change.check_expiration)
		));
	}
	let credential = change.credential.as_deref().map(str::trim).filter(|c| !c.is_empty());
	if credential != now.credential.as_deref() {
		match change.credential.as_ref() {
			Some(_) if credential.is_some() => named(&mut options, "CREDENTIAL", change.credential.as_ref())?,
			_ => options.push("NO CREDENTIAL".to_owned()),
		}
	}
	let options = options.join(", ");
	if sql && has_password {
		let flags = format!(
			"{}{}",
			if change.must_change { " MUST_CHANGE" } else { "" },
			if unlock && !toggle { " UNLOCK" } else { "" }
		);
		let rest = if options.is_empty() {
			String::new()
		} else {
			format!(", {options}")
		};
		if password == Password::Typed {
			pieces.push(Piece::Password {
				before: format!("ALTER LOGIN {name} WITH PASSWORD = "),
				after: format!("{flags}{rest};\n"),
			});
			return Ok(());
		}
		// MUST_CHANGE only changes with the password, and the policy can't go off while it is on: then the whole
		// statement waits for the password.
		let rest = if change.must_change == now.must_change {
			""
		} else {
			rest.as_str()
		};
		pieces.push(Piece::Text(format!(
			"-- ALTER LOGIN {name} WITH PASSWORD = N'…'{flags}{rest}; -- the new password isn't in the script: Save sets \
			 it\n"
		)));
		if change.must_change != now.must_change {
			return Ok(());
		}
	}
	if !options.is_empty() {
		pieces.push(Piece::Text(format!("ALTER LOGIN {name} WITH {options};\n")));
	}
	Ok(())
}

/// User Mapping: `CREATE USER … FOR LOGIN`, `ALTER USER` or `DROP USER` in each database that changes, run there
/// through its `sp_executesql` (the session stays in its database; all of it in the one transaction).
fn mapping(change: &LoginChange, login: &str, pieces: &mut Vec<Piece>) -> Result<(), LoginError> {
	for m in change.mappings.iter().filter(|m| m.seen != m.want) {
		let schema = |u: &DbUser| {
			u.default_schema
				.as_deref()
				.map(str::trim)
				.filter(|s| !s.is_empty())
				.map(quote_ident)
		};
		let inner = match (&m.seen, &m.want) {
			(None, Some(want)) => {
				let with = schema(want)
					.transpose()?
					.map(|s| format!(" WITH DEFAULT_SCHEMA = {s}"))
					.unwrap_or_default();
				format!(
					"CREATE USER {} FOR LOGIN {login}{with};",
					quote_ident(want.name.trim())?
				)
			}
			(Some(seen), None) => format!("DROP USER {};", quote_ident(&seen.name)?),
			(Some(seen), Some(want)) => {
				let mut options = Vec::new();
				if want.name.trim() != seen.name {
					options.push(format!("NAME = {}", quote_ident(want.name.trim())?));
				}
				if let Some(s) = schema(want).transpose()?
					&& want.default_schema.as_deref().map(str::trim) != seen.default_schema.as_deref()
				{
					options.push(format!("DEFAULT_SCHEMA = {s}"));
				}
				if options.is_empty() {
					continue;
				}
				format!("ALTER USER {} WITH {};", quote_ident(&seen.name)?, options.join(", "))
			}
			(None, None) => continue,
		};
		pieces.push(Piece::Text(format!(
			"EXEC {}.sys.sp_executesql {};\n",
			quote_ident(&m.database)?,
			quote_string(&inner)
		)));
	}
	Ok(())
}

/// The pieces as one text, in a transaction when there is more than one statement. With a password, the text is
/// built in one allocation (no partial copies of it left in freed memory); the caller wipes it.
pub(crate) fn assemble(pieces: &[Piece], password: Option<&str>) -> String {
	let statements = pieces
		.iter()
		.filter(|p| !matches!(p, Piece::Text(t) if t.starts_with("--")))
		.count();
	let wrap = statements > 1;
	// XACT_ABORT is the session's: it is set back afterwards, also after an error.
	let (head, tail) = (
		"SET XACT_ABORT ON;\nBEGIN TRY\nBEGIN TRANSACTION;\n",
		"COMMIT TRANSACTION;\nEND TRY\nBEGIN CATCH\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n\tSET XACT_ABORT OFF;\n\tTHROW;\n\
		 END CATCH;\nSET XACT_ABORT OFF;\n",
	);
	let size: usize = pieces
		.iter()
		.map(|p| match p {
			Piece::Text(t) => t.len(),
			Piece::Password { before, after } => before.len() + after.len() + password.map_or(0, |p| p.len() * 2 + 3),
		})
		.sum::<usize>()
		+ head.len()
		+ tail.len();
	let mut out = String::with_capacity(size);
	if wrap {
		out.push_str(head);
	}
	for piece in pieces {
		match piece {
			Piece::Text(t) => out.push_str(t),
			Piece::Password { before, after } => {
				out.push_str(before);
				push_literal(&mut out, password.unwrap_or_default());
				out.push_str(after);
			}
		}
	}
	if wrap {
		out.push_str(tail);
	}
	out
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::LoginDefinition;

	use super::*;

	fn existing() -> LoginDetails {
		LoginDetails {
			definition: LoginDefinition {
				name: "app".into(),
				kind: PrincipalType::Sql,
				default_database: Some("master".into()),
				default_language: Some("us_english".into()),
				check_policy: true,
				check_expiration: false,
				disabled: false,
				mapped_to: None,
				built_in: false,
			},
			must_change: false,
			locked: false,
			connect_granted: true,
			connect_denied: false,
			credential: None,
		}
	}

	#[test]
	fn a_new_sql_login_has_its_password_only_for_the_server() {
		let mut c = LoginChange::new_sql("app");
		c.password = Some(Secret("it's S3cret!".into()));
		c.default_database = Some("Shop".into());
		let run = login_script(&c, None, Password::Typed).expect("script");
		assert_eq!(
			run,
			"CREATE LOGIN [app] WITH PASSWORD = N'it''s S3cret!', DEFAULT_DATABASE = [Shop], CHECK_POLICY = ON, \
			 CHECK_EXPIRATION = OFF;\n"
		);
		let shown = login_script(&c, None, Password::Hidden).expect("script");
		assert!(!shown.contains("S3cret"), "{shown}");
		assert!(
			shown.contains("CRYPT_GEN_RANDOM") && shown.contains("CHECK_EXPIRATION = OFF;'"),
			"{shown}"
		);
		c.enabled = false;
		c.connect = false;
		let run = login_script(&c, None, Password::Typed).expect("script");
		assert!(
			run.starts_with("SET XACT_ABORT ON;\nBEGIN TRY\nBEGIN TRANSACTION;\nCREATE LOGIN"),
			"{run}"
		);
		assert!(
			run.contains("ALTER LOGIN [app] DISABLE;\nDENY CONNECT SQL TO [app];\nCOMMIT TRANSACTION;\nEND TRY\n"),
			"{run}"
		);
	}

	#[test]
	fn windows_and_entra_logins_take_their_defaults() {
		let mut c = LoginChange::new_sql("CORP\\ana");
		c.kind = PrincipalType::WindowsUser;
		c.default_language = Some("Deutsch".into());
		assert_eq!(
			login_script(&c, None, Password::Typed).expect("script"),
			"CREATE LOGIN [CORP\\ana] FROM WINDOWS WITH DEFAULT_LANGUAGE = [Deutsch];\n"
		);
		c.kind = PrincipalType::ExternalUser;
		c.name = "ana@contoso.com".into();
		let run = login_script(&c, None, Password::Typed).expect("script");
		assert!(run.contains("CREATE LOGIN [ana@contoso.com] FROM EXTERNAL PROVIDER;\nALTER LOGIN [ana@contoso.com] WITH DEFAULT_LANGUAGE = [Deutsch];\n"), "{run}");
	}

	#[test]
	fn changes_become_one_alter_and_nothing_changed_is_empty() {
		let now = existing();
		let mut c = LoginChange::from_details(&now);
		assert_eq!(login_script(&c, Some(&now), Password::Typed).expect("script"), "");
		c.name = "app2".into();
		c.check_expiration = true;
		c.must_change = true;
		c.password = Some(Secret("N3w!pass".into()));
		c.credential = Some("vault".into());
		let run = login_script(&c, Some(&now), Password::Typed).expect("script");
		assert_eq!(
			run,
			"SET XACT_ABORT ON;\nBEGIN TRY\nBEGIN TRANSACTION;\nALTER LOGIN [app] WITH NAME = [app2];\nALTER LOGIN [app2] \
			 WITH PASSWORD = N'N3w!pass' MUST_CHANGE, CHECK_POLICY = ON, CHECK_EXPIRATION = ON, CREDENTIAL = [vault];\n\
			 COMMIT TRANSACTION;\nEND TRY\nBEGIN CATCH\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n\tSET XACT_ABORT OFF;\n\
			 \tTHROW;\nEND CATCH;\nSET XACT_ABORT OFF;\n"
		);
		let shown = login_script(&c, Some(&now), Password::Hidden).expect("script");
		assert!(!shown.contains("N3w"), "{shown}");
		// Must change goes with the password: the whole statement waits for it.
		assert!(
			shown.contains(
				"-- ALTER LOGIN [app2] WITH PASSWORD = N'…' MUST_CHANGE, CHECK_POLICY = ON, CHECK_EXPIRATION = ON, \
				 CREDENTIAL = [vault]; -- the new"
			),
			"{shown}"
		);
		assert!(!shown.contains("\nALTER LOGIN [app2] WITH CHECK"), "{shown}");
		c.must_change = false;
		c.check_expiration = false;
		let shown = login_script(&c, Some(&now), Password::Hidden).expect("script");
		assert!(
			shown.contains("\nALTER LOGIN [app2] WITH CREDENTIAL = [vault];\n"),
			"{shown}"
		);
	}

	#[test]
	fn server_roles_change_after_the_login() {
		use ssmw_domain::roles::RoleMembership;
		let now = existing();
		let mut c = LoginChange::from_details(&now);
		c.name = "app2".into();
		c.server_roles = vec![
			RoleMembership {
				role: "dbcreator".into(),
				member: true,
			},
			RoleMembership {
				role: "ops]x".into(),
				member: false,
			},
		];
		let run = login_script(&c, Some(&now), Password::Typed).expect("script");
		assert!(
			run.contains(
				"ALTER LOGIN [app] WITH NAME = [app2];\nALTER SERVER ROLE [dbcreator] ADD MEMBER [app2];\n\
				 ALTER SERVER ROLE [ops]]x] DROP MEMBER [app2];\nCOMMIT"
			),
			"{run}"
		);
		let mut sa = existing();
		sa.definition.name = "sa".into();
		sa.definition.built_in = true;
		let mut c = LoginChange::from_details(&sa);
		c.server_roles = vec![RoleMembership {
			role: "sysadmin".into(),
			member: false,
		}];
		assert!(login_script(&c, Some(&sa), Password::Typed).is_err());
	}

	#[test]
	fn user_mapping_runs_in_each_database() {
		use ssmw_domain::security::MappingChange;
		let now = existing();
		let mut c = LoginChange::from_details(&now);
		let user = |name: &str, schema: Option<&str>| {
			Some(DbUser {
				name: name.into(),
				default_schema: schema.map(Into::into),
			})
		};
		c.mappings = vec![
			MappingChange {
				database: "Shop".into(),
				seen: None,
				want: user("app", Some("sales")),
			},
			MappingChange {
				database: "Old's".into(),
				seen: user("app", None),
				want: None,
			},
			MappingChange {
				database: "Hr".into(),
				seen: user("app", Some("dbo")),
				want: user("app_hr", Some("dbo")),
			},
		];
		let run = login_script(&c, Some(&now), Password::Typed).expect("script");
		assert!(
			run.contains(
				"EXEC [Shop].sys.sp_executesql N'CREATE USER [app] FOR LOGIN [app] WITH DEFAULT_SCHEMA = [sales];';\n\
				 EXEC [Old's].sys.sp_executesql N'DROP USER [app];';\n\
				 EXEC [Hr].sys.sp_executesql N'ALTER USER [app] WITH NAME = [app_hr];';\n"
			),
			"{run}"
		);
		assert!(run.starts_with("SET XACT_ABORT ON;"), "{run}");
	}

	#[test]
	fn a_locked_login_is_unlocked_with_or_without_a_password() {
		let mut now = existing();
		now.locked = true;
		now.definition.check_expiration = true;
		let mut c = LoginChange::from_details(&now);
		c.unlock = true;
		let run = login_script(&c, Some(&now), Password::Typed).expect("script");
		assert!(
			run.contains("WITH CHECK_POLICY = OFF, CHECK_EXPIRATION = OFF; -- unlocks it\n"),
			"{run}"
		);
		assert!(
			run.contains("ALTER LOGIN [app] WITH CHECK_POLICY = ON, CHECK_EXPIRATION = ON;\n"),
			"{run}"
		);
		c.password = Some(Secret("N3w!pass".into()));
		let run = login_script(&c, Some(&now), Password::Typed).expect("script");
		assert_eq!(run, "ALTER LOGIN [app] WITH PASSWORD = N'N3w!pass' UNLOCK;\n");
		c.connect = false;
		c.credential = None;
		now.credential = Some("old".into());
		let run = login_script(&c, Some(&now), Password::Typed).expect("script");
		assert!(
			run.contains("UNLOCK, NO CREDENTIAL;\nDENY CONNECT SQL TO [app];\n"),
			"{run}"
		);
	}
}
