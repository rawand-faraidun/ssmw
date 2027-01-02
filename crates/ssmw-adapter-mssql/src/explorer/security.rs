//! Logins and database users: the Login and User pages' data, saving one (the statements from
//! `ssmw_scripting::login` / `ssmw_scripting::user`, with the password, sent as a plain batch and wiped afterwards)
//! and dropping one.

use async_trait::async_trait;
use ssmw_application::ports::{Rows, ServerSecurity, SqlParam, SqlSession};
use ssmw_application::{Error, Result};
use ssmw_domain::credential::{CredentialChange, CredentialDetails, CredentialForm};
use ssmw_domain::database_user::{UserChange, UserForm};
use ssmw_domain::keys::{
	DatabaseEncryption, EncryptionKey, KeyDetails, KeyEncryption, KeyKind, KeyProperties, Protector,
};
use ssmw_domain::metadata::{RoleDefinition, SchemaDefinition, UserDefinition};
use ssmw_domain::permissions::{
	ClassPermissions, EffectivePermission, EffectivePermissions, PermissionEntry, PermissionState, PermissionsChange,
	PermissionsForm, Principal, PrincipalKind, Refusal, Securable, SecurableKind, Subject,
};
use ssmw_domain::roles::{RoleChange, RoleDetails, RoleForm, RoleMembership};
use ssmw_domain::schemas::{Movable, MovableClass, SchemaChange, SchemaContents, SchemaForm, SchemaMove};
use ssmw_domain::security::{DbUser, LoginChange, LoginDetails, LoginForm, MappingNote, MappingRow};
use ssmw_scripting::login::{Password, login_script};
use ssmw_scripting::permission::permissions_script;
use ssmw_scripting::role::role_script;
use ssmw_scripting::schema::{move_script, schema_script};
use ssmw_scripting::user::user_script;
use ssmw_tsql::quote_ident;

use super::{MssqlBrowser, Plan, Row, first_row, int32, login_row, read_in_database, run_in_database, user_row};

/// Databases, languages or credentials listed.
const MAX_LISTED: usize = 5_000;

/// Things of one schema, or securables of one database, listed.
const MAX_CONTENTS: usize = 50_000;

/// Runs a generated script as a batch of its own in `database`.
async fn run_script_in(session: &mut dyn SqlSession, database: &str, sql: String) -> Result<()> {
	let proc = if session.database() == database {
		"sys.sp_executesql".to_owned()
	} else {
		format!(
			"{}.sys.sp_executesql",
			quote_ident(database).map_err(|e| Error::Invalid(e.to_string()))?
		)
	};
	session
		.query(
			&format!("{LOCK_TIMEOUT}EXEC {proc} @stmt;"),
			&[("stmt", SqlParam::Text(sql))],
			0,
		)
		.await?;
	Ok(())
}

/// What a row of the permission queries is about.
fn securable(row: Row<'_>) -> Option<Securable> {
	let kind = row.text("type");
	let kind = kind.as_deref().map(str::trim).unwrap_or_default();
	let kind = match super::int_of(row, "class")? {
		0 => return Some(Securable::database()),
		100 => return Some(Securable::server()),
		1 => SecurableKind::of_object(kind),
		3 => SecurableKind::Schema,
		4 => match kind {
			"R" => SecurableKind::Role,
			"A" => SecurableKind::ApplicationRole,
			_ => SecurableKind::User,
		},
		5 => SecurableKind::Assembly,
		6 => SecurableKind::Type,
		10 => SecurableKind::XmlSchemaCollection,
		24 => SecurableKind::SymmetricKey,
		25 => SecurableKind::Certificate,
		26 => SecurableKind::AsymmetricKey,
		101 if kind == "R" => SecurableKind::ServerRole,
		101 => SecurableKind::Login,
		105 => SecurableKind::Endpoint,
		108 => SecurableKind::AvailabilityGroup,
		_ => return None,
	};
	let name = row.text("name")?;
	Some(match row.text("schema_name") {
		Some(schema) => Securable::object(kind, &schema, &name),
		None => Securable::named(kind, &name),
	})
}

/// The sets of the permission queries.
fn permissions_form(sets: &[Rows]) -> Result<PermissionsForm> {
	let rows = |i: usize| {
		sets
			.get(i)
			.into_iter()
			.flat_map(|rows| rows.rows.iter().map(move |r| Row(rows, r)))
	};
	let head = rows(4).next().ok_or(Error::NotFound)?;
	if !head.flag("found") {
		return Err(Error::NotFound);
	}
	let mut form = PermissionsForm {
		sees_all: head.flag("sees_all"),
		others: super::int_of(head, "others")
			.and_then(|n| u32::try_from(n).ok())
			.unwrap_or_default(),
		..PermissionsForm::default()
	};
	form.on = securable(head);
	form.columns = names(sets.get(5));
	form.entries = rows(0)
		.filter_map(|r| {
			Some(PermissionEntry {
				grantee: r.text("grantee")?,
				securable: securable(r)?,
				column: r.text("column_name"),
				permission: r.text("permission_name")?,
				state: PermissionState::of(&r.text("state")?),
				grantor: r.text("grantor").unwrap_or_default(),
			})
		})
		.collect();
	let on_server = rows(3).any(|r| r.text("class_desc").as_deref() == Some("SERVER"));
	form.principals = rows(1)
		.filter_map(|r| {
			Some(Principal {
				name: r.text("name")?,
				kind: match (r.text("type")?.trim(), on_server) {
					("R", true) => PrincipalKind::ServerRole,
					("R", false) => PrincipalKind::Role,
					("A", _) => PrincipalKind::ApplicationRole,
					(_, true) => PrincipalKind::Login,
					_ => PrincipalKind::User,
				},
				refused: match super::int_of(r, "refused") {
					Some(1) => Some(Refusal::FixedRole),
					Some(2) => Some(Refusal::Special),
					Some(3) => Some(Refusal::Yourself),
					_ => None,
				},
				owner: r.flag("owner"),
				impersonable: r.flag("impersonable"),
			})
		})
		.collect();
	// What the grantee owns isn't offered: SQL Server takes no permissions for an owner.
	for r in rows(2) {
		let Some(s) = securable(r) else { continue };
		if r.flag("owned") {
			form.owned.push(s);
		} else {
			form.securables.push(s);
		}
	}
	for r in rows(3) {
		let (Some(class), Some(name)) = (r.text("class_desc"), r.text("permission_name")) else {
			continue;
		};
		match form.permissions.last_mut().filter(|c| c.class == class) {
			Some(c) => c.names.push(name),
			None => form.permissions.push(ClassPermissions {
				class,
				names: vec![name],
			}),
		}
	}
	Ok(form)
}

fn names(set: Option<&Rows>) -> Vec<String> {
	set.map_or_else(Vec::new, |rows| {
		rows.rows.iter().filter_map(|r| Row(rows, r).text("name")).collect()
	})
}

/// Server Roles or Membership: every role, and whether the principal is in it.
fn memberships(set: Option<&Rows>) -> Vec<RoleMembership> {
	set.map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.filter_map(|r| {
				let row = Row(rows, r);
				Some(RoleMembership {
					role: row.text("name")?,
					member: row.flag("member"),
				})
			})
			.collect()
	})
}

fn details(row: Row<'_>) -> Option<LoginDetails> {
	Some(LoginDetails {
		definition: login_row(row)?,
		must_change: row.flag("must_change"),
		locked: row.flag("locked"),
		connect_granted: row.flag("connect_granted"),
		connect_denied: row.flag("connect_denied"),
		credential: row.text("credential"),
	})
}

pub(super) fn form(sets: &[Rows]) -> LoginForm {
	LoginForm {
		login: first_row(sets).and_then(details),
		databases: names(sets.get(1)),
		languages: names(sets.get(2)),
		credentials: names(sets.get(3)),
		mappings: sets.get(4).map_or_else(Vec::new, |rows| {
			rows
				.rows
				.iter()
				.filter_map(|r| {
					let row = Row(rows, r);
					Some(MappingRow {
						database: row.text("database")?,
						user: row.text("user_name").map(|name| DbUser {
							name,
							default_schema: row.text("default_schema"),
						}),
						note: match super::int_of(row, "note") {
							Some(0) => None,
							Some(1) => Some(MappingNote::ReadOnly),
							Some(2) => Some(MappingNote::SingleUser),
							Some(3) => Some(MappingNote::NoPermission),
							_ => Some(MappingNote::Unreadable),
						},
					})
				})
				.collect()
		}),
		server_roles: memberships(sets.get(5)),
	}
}

/// The form, with User Mapping for every database (`only` NULL) or those named as `|name|name|`.
async fn read(session: &mut dyn SqlSession, name: Option<&str>, only: SqlParam) -> Result<LoginForm> {
	let name = name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()));
	let sets = session
		.query(
			include_str!("../../sql/security/login_form.sql"),
			&[("name", name), ("only", only)],
			MAX_LISTED,
		)
		.await?;
	Ok(form(&sets))
}

/// Behind an open transaction on the catalog, a clean error (1222) instead of waiting out the call.
const LOCK_TIMEOUT: &str = "SET LOCK_TIMEOUT 5000;\n";

/// `statement` as a plain batch in `database`, back in `home` afterwards — also after an error — in one buffer
/// (the caller wipes it). Not the `sp_executesql` hop: a password inside its literal isn't masked in traces.
fn in_database_batch(database: &str, home: &str, statement: &str) -> Result<zeroize::Zeroizing<String>> {
	let quote = |name: &str| quote_ident(name).map_err(|e| Error::Invalid(e.to_string()));
	let db = quote(database)?;
	// Without a database to go back to, the session would be left in this one.
	if home.is_empty() {
		return Err(Error::Invalid("The session's database is unknown.".into()));
	}
	let back = format!("USE {};\n", quote(home)?);
	let mut out = zeroize::Zeroizing::new(String::with_capacity(
		statement.len() + db.len() + back.len() * 2 + LOCK_TIMEOUT.len() + 64,
	));
	out.push_str(LOCK_TIMEOUT);
	out.push_str("USE ");
	out.push_str(&db);
	out.push_str(";\nBEGIN TRY\n");
	out.push_str(statement);
	out.push_str("END TRY\nBEGIN CATCH\n");
	out.push_str(&back);
	out.push_str("THROW;\nEND CATCH;\n");
	out.push_str(&back);
	Ok(out)
}

/// SQL Server's errors quote the batch near a syntax error: one that could hold the password is told without it.
pub(super) fn scrub(error: Error, password: Option<&str>) -> Error {
	let password = password.filter(|p| !p.is_empty());
	// As typed, or quoted in a literal (`'` doubled).
	let quoted = password.map(|p| p.replace('\'', "''"));
	let quotes = |message: &str| {
		password.is_some_and(|p| message.contains(p)) || quoted.as_deref().is_some_and(|q| message.contains(q))
	};
	match error {
		Error::Sql {
			number,
			class,
			line,
			message,
		} if matches!(number, 102 | 103 | 105) || quotes(&message) => Error::Sql {
			number,
			class,
			line,
			message: format!("SQL Server refused the statement (error {number})."),
		},
		other => other,
	}
}

#[async_trait]
impl ServerSecurity for MssqlBrowser {
	async fn login_form(&self, session: &mut dyn SqlSession, name: Option<&str>) -> Result<LoginForm> {
		read(session, name, SqlParam::Null).await
	}

	async fn save_login(
		&self,
		session: &mut dyn SqlSession,
		change: &LoginChange,
		seen: Option<&LoginDetails>,
	) -> Result<()> {
		// Only the databases whose user changes are read again.
		let only = change.mappings.iter().fold(String::from("|"), |mut only, m| {
			only.push_str(&m.database);
			only.push('|');
			only
		});
		let now = read(session, change.original.as_deref(), SqlParam::Text(only)).await?;
		let current = match change.original {
			Some(_) => Some(now.login.ok_or(Error::NotFound)?),
			None => None,
		};
		// What the page shows is what the change is made against: someone else's change in between isn't undone.
		let mut moved = current.as_ref() != seen;
		for m in &change.mappings {
			let Some(row) = now.mappings.iter().find(|row| row.database == m.database) else {
				return Err(Error::Invalid(format!("{} can't be opened now.", m.database)));
			};
			if row.note.is_some() {
				return Err(Error::Invalid(format!(
					"{}: its users can't be changed now.",
					m.database
				)));
			}
			moved |= row.user != m.seen;
		}
		if moved {
			return Err(Error::Conflict(
				"The login changed since this page loaded it: reload it and make the change again.".into(),
			));
		}
		let sql = zeroize::Zeroizing::new(
			login_script(change, current.as_ref(), Password::Typed).map_err(|e| Error::Invalid(e.to_string()))?,
		);
		if sql.is_empty() {
			return Ok(());
		}
		session
			.query(&sql, &[], 0)
			.await
			.map(drop)
			.map_err(|e| scrub(e, change.password.as_ref().map(ssmw_domain::Secret::expose)))
	}

	async fn drop_login(&self, session: &mut dyn SqlSession, name: &str) -> Result<()> {
		session
			.query(
				include_str!("../../sql/security/drop_login.sql"),
				&[("name", SqlParam::Text(name.to_owned()))],
				0,
			)
			.await?;
		Ok(())
	}

	async fn user_form(&self, session: &mut dyn SqlSession, database: &str, name: Option<&str>) -> Result<UserForm> {
		let name = name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()));
		let plan = Plan {
			sql: include_str!("../../sql/security/user_form.sql"),
			declare: "@name sysname",
			params: vec![("name", name)],
		};
		let sets = read_in_database(session, database, &plan, MAX_LISTED).await?;
		Ok(UserForm {
			user: first_row(&sets).and_then(user_row),
			logins: names(sets.get(1)),
			schemas: names(sets.get(2)),
			languages: names(sets.get(3)),
			contained: sets
				.get(4)
				.and_then(|rows| rows.rows.first().map(|r| Row(rows, r).flag("contained")))
				.unwrap_or(false),
			owned_schemas: names(sets.get(5)),
			roles: memberships(sets.get(6)),
		})
	}

	async fn save_user(
		&self,
		session: &mut dyn SqlSession,
		change: &UserChange,
		seen: Option<&UserDefinition>,
	) -> Result<()> {
		let now = self
			.user_form(session, &change.database, change.original.as_deref())
			.await?;
		let current = match change.original {
			Some(_) => Some(now.user.ok_or(Error::NotFound)?),
			None => None,
		};
		if current.as_ref() != seen {
			return Err(Error::Conflict(
				"The user changed since this page loaded it: reload it and make the change again.".into(),
			));
		}
		let sql = zeroize::Zeroizing::new(
			user_script(change, current.as_ref(), now.contained, Password::Typed)
				.map_err(|e| Error::Invalid(e.to_string()))?,
		);
		if sql.is_empty() {
			return Ok(());
		}
		let password = change.password_text();
		// A plain batch in the user's database (SQL Server masks it in traces), the session put back afterwards.
		// Exact: a case-sensitive server may have both Shop and shop.
		let batch = if session.database() == change.database {
			let mut direct = zeroize::Zeroizing::new(String::with_capacity(sql.len() + LOCK_TIMEOUT.len()));
			direct.push_str(LOCK_TIMEOUT);
			direct.push_str(&sql);
			direct
		} else {
			in_database_batch(&change.database, &session.database(), &sql)?
		};
		session
			.query(&batch, &[], 0)
			.await
			.map(drop)
			.map_err(|e| scrub(e, password))
	}

	async fn drop_user(&self, session: &mut dyn SqlSession, database: &str, name: &str) -> Result<()> {
		let plan = Plan {
			sql: include_str!("../../sql/security/drop_user.sql"),
			declare: "@name sysname",
			params: vec![("name", SqlParam::Text(name.to_owned()))],
		};
		run_in_database(session, database, &plan, 0).await?;
		Ok(())
	}

	async fn role_form(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		name: Option<&str>,
	) -> Result<RoleForm> {
		let name = name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()));
		let sets = match database {
			None => {
				session
					.query(
						include_str!("../../sql/security/server_role_form.sql"),
						&[("name", name)],
						MAX_LISTED,
					)
					.await?
			}
			Some(db) => {
				let plan = Plan {
					sql: include_str!("../../sql/security/database_role_form.sql"),
					declare: "@name sysname",
					params: vec![("name", name)],
				};
				read_in_database(session, db, &plan, MAX_LISTED).await?
			}
		};
		Ok(RoleForm {
			role: first_row(&sets).and_then(|row| {
				Some(RoleDetails {
					definition: RoleDefinition {
						name: row.text("name")?,
						owner: row.text("owner"),
						server: database.is_none(),
						built_in: row.flag("built_in"),
					},
					public: row.flag("public"),
					members: names(sets.get(1)),
					pinned: sets.get(1).map_or_else(Vec::new, |rows| {
						rows
							.rows
							.iter()
							.map(|r| Row(rows, r))
							.filter(|r| r.flag("pinned"))
							.filter_map(|r| r.text("name"))
							.collect()
					}),
				})
			}),
			principals: names(sets.get(2)),
			owners: names(sets.get(3)),
			owned_schemas: names(sets.get(4)),
		})
	}

	async fn save_role(
		&self,
		session: &mut dyn SqlSession,
		change: &RoleChange,
		seen: Option<&RoleDetails>,
	) -> Result<()> {
		let now = self
			.role_form(session, change.database.as_deref(), change.original.as_deref())
			.await?;
		let current = match change.original {
			Some(_) => Some(now.role.ok_or(Error::NotFound)?),
			None => None,
		};
		if current.as_ref() != seen {
			return Err(Error::Conflict(
				"The role changed since this page loaded it: reload it and make the change again.".into(),
			));
		}
		let sql = role_script(change, current.as_ref()).map_err(|e| Error::Invalid(e.to_string()))?;
		if sql.is_empty() {
			return Ok(());
		}
		let sql = format!("{LOCK_TIMEOUT}{sql}");
		match change.database.as_deref() {
			Some(db) if session.database() != db => {
				// No secret here: the database's sp_executesql, the batch as a parameter.
				let hop = format!(
					"EXEC {}.sys.sp_executesql @stmt;",
					quote_ident(db).map_err(|e| Error::Invalid(e.to_string()))?
				);
				session.query(&hop, &[("stmt", SqlParam::Text(sql))], 0).await?;
			}
			_ => {
				session.query(&sql, &[], 0).await?;
			}
		}
		Ok(())
	}

	async fn drop_role(&self, session: &mut dyn SqlSession, database: Option<&str>, name: &str) -> Result<()> {
		let name = SqlParam::Text(name.to_owned());
		match database {
			None => {
				session
					.query(
						include_str!("../../sql/security/drop_server_role.sql"),
						&[("name", name)],
						0,
					)
					.await?;
			}
			Some(db) => {
				let plan = Plan {
					sql: include_str!("../../sql/security/drop_database_role.sql"),
					declare: "@name sysname",
					params: vec![("name", name)],
				};
				run_in_database(session, db, &plan, 0).await?;
			}
		}
		Ok(())
	}

	async fn schema_form(&self, session: &mut dyn SqlSession, database: &str, name: Option<&str>) -> Result<SchemaForm> {
		let name = name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()));
		let plan = Plan {
			sql: include_str!("../../sql/security/schema_form.sql"),
			declare: "@name sysname",
			params: vec![("name", name)],
		};
		let sets = read_in_database(session, database, &plan, MAX_LISTED).await?;
		let count = |column: &str| {
			sets
				.get(2)
				.and_then(|rows| rows.rows.first().and_then(|r| super::int_of(Row(rows, r), column)))
				.and_then(|n| u32::try_from(n).ok())
				.unwrap_or(0)
		};
		Ok(SchemaForm {
			schema: first_row(&sets).and_then(|row| {
				Some(SchemaDefinition {
					name: row.text("name")?,
					owner: row.text("owner"),
					built_in: row.flag("built_in"),
				})
			}),
			owners: names(sets.get(1)),
			objects: count("objects"),
			grants: count("grants"),
		})
	}

	async fn save_schema(
		&self,
		session: &mut dyn SqlSession,
		change: &SchemaChange,
		seen: Option<&SchemaDefinition>,
	) -> Result<()> {
		let now = self
			.schema_form(session, &change.database, change.original.as_deref())
			.await?;
		let current = match change.original {
			Some(_) => Some(now.schema.ok_or(Error::NotFound)?),
			None => None,
		};
		if current.as_ref() != seen {
			return Err(Error::Conflict(
				"The schema changed since this page loaded it: reload it and make the change again.".into(),
			));
		}
		let sql = schema_script(change, current.as_ref()).map_err(|e| Error::Invalid(e.to_string()))?;
		if sql.is_empty() {
			return Ok(());
		}
		// CREATE SCHEMA starts a batch: sp_executesql makes the statement one, in the schema's database.
		run_script_in(session, &change.database, sql).await
	}

	async fn permissions_form(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		subject: &Subject,
	) -> Result<PermissionsForm> {
		let text = |v: Option<&String>| v.map_or(SqlParam::Null, |s| SqlParam::Text(s.clone()));
		let (grantee, on) = match subject {
			Subject::Grantee(name) => (Some(name), None),
			Subject::Securable(s) => (None, Some(s)),
		};
		let plan = Plan {
			sql: match database {
				Some(_) => include_str!("../../sql/security/database_permissions.sql"),
				None => include_str!("../../sql/security/server_permissions.sql"),
			},
			declare: "@grantee sysname, @class nvarchar(60), @schema sysname, @name sysname",
			params: vec![
				("grantee", text(grantee)),
				(
					"class",
					on.map_or(SqlParam::Null, |s| SqlParam::Text(s.kind.class().to_owned())),
				),
				("schema", text(on.and_then(|s| s.schema.as_ref()))),
				("name", text(on.and_then(|s| s.name.as_ref()))),
			],
		};
		let sets = read_in_database(session, database.unwrap_or("master"), &plan, MAX_CONTENTS).await?;
		permissions_form(&sets)
	}

	async fn save_permissions(&self, session: &mut dyn SqlSession, change: &PermissionsChange) -> Result<()> {
		let now = self
			.permissions_form(session, change.database.as_deref(), &change.subject)
			.await?;
		if !change.changes.iter().all(|c| now.is_as_seen_by(c)) {
			return Err(Error::Conflict(
				"The permissions changed since this page loaded them: reload it and make the change again.".into(),
			));
		}
		let sql = permissions_script(change, &now).map_err(|e| Error::Invalid(e.to_string()))?;
		if sql.is_empty() {
			return Ok(());
		}
		// SQL Server changes the server's permissions only from master.
		run_script_in(session, change.database.as_deref().unwrap_or("master"), sql).await
	}

	async fn effective_permissions(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		grantee: &str,
		securable: &Securable,
	) -> Result<EffectivePermissions> {
		let text = |v: Option<&String>| v.map_or(SqlParam::Null, |s| SqlParam::Text(s.clone()));
		let plan = Plan {
			sql: match database {
				Some(_) => include_str!("../../sql/security/effective_permissions.sql"),
				None => include_str!("../../sql/security/effective_server_permissions.sql"),
			},
			declare: "@grantee sysname, @class nvarchar(60), @schema sysname, @name sysname",
			params: vec![
				("grantee", SqlParam::Text(grantee.to_owned())),
				("class", SqlParam::Text(securable.kind.class().to_owned())),
				("schema", text(securable.schema.as_ref())),
				("name", text(securable.name.as_ref())),
			],
		};
		let sets = read_in_database(session, database.unwrap_or("master"), &plan, MAX_LISTED).await?;
		let Some(head) = sets.get(1).and_then(|rows| rows.rows.first().map(|r| Row(rows, r))) else {
			return Err(Error::NotFound);
		};
		if !head.flag("found") {
			return Err(Error::NotFound);
		}
		let permissions = sets
			.first()
			.map(|rows| {
				rows
					.rows
					.iter()
					.map(|r| Row(rows, r))
					.filter_map(|r| {
						Some(EffectivePermission {
							permission: r.text("permission_name")?,
							column: r.text("column_name"),
						})
					})
					.collect()
			})
			.unwrap_or_default();
		Ok(EffectivePermissions {
			total: super::int_of(head, "total")
				.and_then(|n| u32::try_from(n).ok())
				.unwrap_or_default(),
			permissions,
			impersonated: head.flag("impersonated"),
			windows_unresolved: super::int_of(head, "reason") == Some(15_404),
		})
	}

	async fn schema_contents(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		schema: &str,
	) -> Result<SchemaContents> {
		let plan = Plan {
			sql: include_str!("../../sql/security/schema_contents.sql"),
			declare: "@schema sysname",
			params: vec![("schema", SqlParam::Text(schema.to_owned()))],
		};
		let sets = read_in_database(session, database, &plan, MAX_CONTENTS).await?;
		let schemas = names(sets.get(1));
		// Every database has other schemas: none to go to means this one isn't there.
		if schemas.is_empty() {
			return Err(Error::NotFound);
		}
		let number = |row, column| {
			super::int_of(row, column)
				.and_then(|n| u32::try_from(n).ok())
				.unwrap_or(0)
		};
		let items = sets.first().map_or_else(Vec::new, |rows| {
			rows
				.rows
				.iter()
				.map(|r| Row(rows, r))
				.filter_map(|row| {
					Some(Movable {
						class: match super::int_of(row, "class")? {
							6 => MovableClass::Type,
							10 => MovableClass::XmlSchemaCollection,
							_ => MovableClass::Object,
						},
						kind: row.text("type")?,
						name: row.text("name")?,
						grants: number(row, "grants"),
						used_by: number(row, "used_by"),
						bound: row.flag("bound"),
					})
				})
				.collect()
		});
		Ok(SchemaContents { items, schemas })
	}

	async fn move_objects(&self, session: &mut dyn SqlSession, change: &SchemaMove) -> Result<()> {
		let now = self.schema_contents(session, &change.database, &change.from).await?;
		let sql = move_script(change, &now).map_err(|e| Error::Invalid(e.to_string()))?;
		run_script_in(session, &change.database, sql).await
	}

	async fn drop_schema(&self, session: &mut dyn SqlSession, database: &str, name: &str) -> Result<()> {
		let plan = Plan {
			sql: include_str!("../../sql/security/drop_schema.sql"),
			declare: "@name sysname",
			params: vec![("name", SqlParam::Text(name.to_owned()))],
		};
		run_in_database(session, database, &plan, 0).await?;
		Ok(())
	}

	async fn credential_form(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		name: Option<&str>,
	) -> Result<CredentialForm> {
		let name = name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()));
		let sets = match database {
			Some(db) => {
				let plan = Plan {
					sql: include_str!("../../sql/security/scoped_credential_form.sql"),
					declare: "@name sysname",
					params: vec![("name", name)],
				};
				read_in_database(session, db, &plan, MAX_LISTED).await?
			}
			None => {
				session
					.query(
						include_str!("../../sql/security/credential_form.sql"),
						&[("name", name)],
						MAX_LISTED,
					)
					.await?
			}
		};
		let rows = |i: usize| sets.get(i).map(|rows| rows.rows.iter().map(move |r| Row(rows, r)));
		let names = |i: usize| {
			rows(i)
				.into_iter()
				.flatten()
				.filter_map(|r| r.text("name"))
				.collect::<Vec<_>>()
		};
		let credential = rows(0).into_iter().flatten().next().map(|r| CredentialDetails {
			name: r.text("name").unwrap_or_default(),
			identity: r.text("identity").unwrap_or_default(),
			created: r.text("created").unwrap_or_default(),
			modified: r.text("modified").unwrap_or_default(),
			provider: r.text("provider"),
		});
		if database.is_some() {
			let head = sets.get(2).and_then(|rows| rows.rows.first().map(|r| Row(rows, r)));
			return Ok(CredentialForm {
				credential,
				sources: names(1),
				master_key: head.is_some_and(|r| r.flag("master_key")),
				makes_master_key: head.is_some_and(|r| r.flag("makes_master_key")),
				sees_all: head.is_some_and(|r| r.flag("sees_all")),
				proxies: Some(Vec::new()),
				..CredentialForm::default()
			});
		}
		let head = sets.get(4).and_then(|rows| rows.rows.first().map(|r| Row(rows, r)));
		let proxies_read = head.is_some_and(|r| r.flag("proxies_read"));
		Ok(CredentialForm {
			credential,
			providers: names(1),
			logins: names(2),
			proxies: proxies_read.then(|| names(3)),
			sees_all: head.is_some_and(|r| r.flag("sees_all")),
			..CredentialForm::default()
		})
	}

	async fn save_credential(
		&self,
		session: &mut dyn SqlSession,
		change: &CredentialChange,
		seen: Option<&CredentialDetails>,
	) -> Result<()> {
		let database = change.database.as_deref();
		let current = if let Some(original) = change.original.as_deref() {
			let now = self.credential_form(session, database, Some(original)).await?;
			let Some(current) = now.credential else {
				return Err(Error::NotFound);
			};
			if seen.is_some_and(|s| *s != current) {
				return Err(Error::Conflict(
					"The credential changed since this page loaded it: reload it and make the change again.".into(),
				));
			}
			Some(current)
		} else {
			let taken = self
				.credential_form(session, database, Some(change.name.trim()))
				.await?;
			if taken.credential.is_some() {
				return Err(Error::Conflict("A credential with this name exists already.".into()));
			}
			None
		};
		// A plain batch, not sp_executesql: SQL Server masks credential statements in traces, while RPC parameters
		// would show (and could sit in cached plans). The text is wiped from memory afterwards.
		let statement = zeroize::Zeroizing::new(
			ssmw_scripting::credential::credential_change_statement(change, current.as_ref(), true)
				.map_err(|e| Error::Invalid(e.to_string()))?,
		);
		if statement.is_empty() {
			return Ok(());
		}
		// A database scoped one runs in its database, the session put back afterwards (exact: a case-sensitive
		// server may have both Shop and shop).
		let sql = match database {
			Some(db) if session.database() != db => in_database_batch(db, &session.database(), &statement)?,
			_ => {
				let mut direct = zeroize::Zeroizing::new(String::with_capacity(LOCK_TIMEOUT.len() + statement.len()));
				direct.push_str(LOCK_TIMEOUT);
				direct.push_str(&statement);
				direct
			}
		};
		// A refusal that quotes the batch (or the secret) goes no further: it would reach the audit trail and the page.
		let secret = change.secret.as_ref().map(ssmw_domain::Secret::expose);
		session.query(&sql, &[], 0).await.map_err(|e| scrub(e, secret))?;
		Ok(())
	}

	async fn drop_credential(&self, session: &mut dyn SqlSession, database: Option<&str>, name: &str) -> Result<()> {
		if let Some(db) = database {
			let plan = Plan {
				sql: include_str!("../../sql/security/drop_scoped_credential.sql"),
				declare: "@name sysname",
				params: vec![("name", SqlParam::Text(name.to_owned()))],
			};
			run_in_database(session, db, &plan, 0).await?;
			return Ok(());
		}
		session
			.query(
				include_str!("../../sql/security/drop_credential.sql"),
				&[("name", SqlParam::Text(name.to_owned()))],
				0,
			)
			.await?;
		Ok(())
	}

	async fn key_properties(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		kind: KeyKind,
		name: &str,
	) -> Result<KeyProperties> {
		let code = match kind {
			KeyKind::Certificate => 1,
			KeyKind::AsymmetricKey => 2,
			KeyKind::SymmetricKey => 3,
		};
		let plan = Plan {
			sql: include_str!("../../sql/security/key_properties.sql"),
			declare: "@kind int, @name sysname",
			params: vec![("kind", SqlParam::Int(code)), ("name", SqlParam::Text(name.to_owned()))],
		};
		let sets = read_in_database(session, database, &plan, MAX_LISTED).await?;
		let encrypted_by = sets
			.get(1)
			.map(|rows| {
				rows
					.rows
					.iter()
					.filter_map(|r| {
						let r = Row(rows, r);
						Some(KeyEncryption {
							how: r.text("how")?,
							by: r.text("by"),
							hidden: r.flag("hidden"),
						})
					})
					.collect()
			})
			.unwrap_or_default();
		let key = first_row(&sets).and_then(|r| {
			Some(KeyDetails {
				name: r.text("name")?,
				owner: r.text("owner"),
				algorithm: r.text("algorithm"),
				key_length: int32(r, "key_length"),
				thumbprint: r.text("thumbprint"),
				private_key: r.text("private_key"),
				provider: r.text("provider"),
				created: r.text("created"),
				modified: r.text("modified"),
				subject: r.text("subject"),
				issuer: r.text("issuer"),
				serial: r.text("serial"),
				starts: r.text("starts"),
				expires: r.text("expires"),
				expired: r.flag("expired"),
				expires_soon: r.flag("expires_soon"),
				not_yet_valid: r.flag("not_yet_valid"),
				private_key_backup: r.text("private_key_backup"),
				begin_dialog: r.maybe("begin_dialog"),
				key_guid: r.text("key_guid"),
				encrypted_by,
			})
		});
		let head = sets.get(2).and_then(|rows| rows.rows.first().map(|r| Row(rows, r)));
		Ok(KeyProperties {
			key,
			master_key: head.and_then(|r| r.maybe("master_key")),
			master_key_by_server: head.is_some_and(|r| r.flag("master_key_by_server")),
			sees_all: head.is_some_and(|r| r.flag("sees_all")),
			backups: head.is_some_and(|r| r.flag("backups")),
		})
	}

	async fn masking_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::data_security::MaskingForm> {
		super::data_security::masking_form(session, database).await
	}

	async fn policy_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::data_security::PolicyForm> {
		super::data_security::policy_form(session, database).await
	}

	async fn database_encryption(&self, session: &mut dyn SqlSession, database: &str) -> Result<DatabaseEncryption> {
		let plan = Plan {
			sql: include_str!("../../sql/security/database_encryption.sql"),
			declare: "",
			params: Vec::new(),
		};
		let sets = read_in_database(session, database, &plan, MAX_LISTED).await?;
		let Some(r) = first_row(&sets) else {
			return Err(Error::NotFound);
		};
		let key = r.flag("has_key").then(|| EncryptionKey {
			state: int32(r, "state").unwrap_or_default(),
			percent: r.text("percent"),
			algorithm: r.text("key_algorithm"),
			key_length: int32(r, "key_length"),
			encryptor_type: r.text("encryptor_type"),
			thumbprint: r.text("thumbprint"),
			created: r.text("created"),
			regenerated: r.text("regenerated"),
			set: r.text("set"),
			opened: r.text("opened"),
			modified: r.text("modified"),
			scan: r.text("scan"),
			scan_modified: r.text("scan_modified"),
		});
		let protector = sets
			.get(1)
			.and_then(|rows| rows.rows.first().map(|p| Row(rows, p)))
			.and_then(|p| {
				Some(Protector {
					name: p.text("name")?,
					kind: p.text("kind").unwrap_or_default(),
					expires: p.text("expires"),
					expired: p.flag("expired"),
					expires_soon: p.flag("expires_soon"),
					private_key_backup: p.text("private_key_backup"),
				})
			});
		Ok(DatabaseEncryption {
			encrypted: r.flag("encrypted"),
			details: r.flag("details"),
			key,
			protector,
			tempdb: r.flag("tempdb"),
			azure: r.flag("azure"),
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_users_batch_runs_in_its_database_and_goes_back() {
		let batch = in_database_batch("Sh]op", "master", "ALTER USER [a] WITH PASSWORD = N'it''s';\n").expect("batch");
		assert_eq!(
			batch.as_str(),
			"SET LOCK_TIMEOUT 5000;\nUSE [Sh]]op];\nBEGIN TRY\nALTER USER [a] WITH PASSWORD = N'it''s';\nEND TRY\nBEGIN CATCH\nUSE [master];\n\
			 THROW;\nEND CATCH;\nUSE [master];\n"
		);
		let refused = Error::Sql {
			number: 15118,
			class: 16,
			line: Some(1),
			message: "near N'it''s'".into(),
		};
		assert!(
			matches!(scrub(refused, Some("it's")), Error::Sql { message, .. } if message.starts_with("SQL Server refused"))
		);
	}
}
