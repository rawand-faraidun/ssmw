//! Security: the Login page (new login, login properties), the User page (new database user, user properties) and
//! dropping either. Changes are audited, never with the password.

use std::sync::Arc;

use ssmw_domain::credential::{CredentialChange, CredentialDetails, CredentialForm};
use ssmw_domain::database_user::{UserChange, UserForm};
use ssmw_domain::identity::Permission;
use ssmw_domain::metadata::{SchemaDefinition, UserDefinition};
use ssmw_domain::permissions::{
	EffectivePermissions, PermissionState, PermissionsChange, PermissionsForm, Securable, Subject,
};
use ssmw_domain::roles::{RoleChange, RoleDetails, RoleForm, RoleMembership};
use ssmw_domain::schemas::{SchemaChange, SchemaContents, SchemaForm, SchemaMove};
use ssmw_domain::security::{LoginChange, LoginDetails, LoginForm, NAME_MAX};

use crate::audit::TARGET as AUDIT;
use crate::connections::ConnectionId;
use crate::ports::ServerSecurity;
use crate::scope::{CallScope, QUICK};
use crate::{Error, Result};

pub struct Security {
	logins: Arc<dyn ServerSecurity>,
}

impl std::fmt::Debug for Security {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Security")
	}
}

pub(crate) fn check_name(name: &str) -> Result<()> {
	if name.trim().is_empty() || name.encode_utf16().count() > NAME_MAX {
		return Err(Error::Invalid("not a name SQL Server takes".into()));
	}
	Ok(())
}

impl Security {
	pub fn new(logins: Arc<dyn ServerSecurity>) -> Self {
		Self { logins }
	}

	/// The Login dialog's data (`name`: the login; `None`: a new one).
	pub async fn login_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		name: Option<&str>,
	) -> Result<LoginForm> {
		if let Some(name) = name {
			check_name(name)?;
		}
		let mut session = scope.session(connection, Permission::Browse).await?;
		scope.run(QUICK, self.logins.login_form(&mut *session, name)).await
	}

	/// Creates a login or changes one (audited, refused or not: what it is set to, never the password).
	pub async fn save_login(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &LoginChange,
		seen: Option<&LoginDetails>,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			change.original.as_deref().map_or(Ok(()), check_name)?;
			let mut session = scope.session(connection, Permission::Operate).await?;
			scope
				.run(QUICK, self.logins.save_login(&mut *session, change, seen))
				.await
		}
		.await;
		let action = if change.original.is_some() {
			"login changed"
		} else {
			"login created"
		};
		let user = scope.user();
		let login = change.name.trim();
		let renamed_from = change.original.as_deref().filter(|o| *o != login).unwrap_or_default();
		let password = change.password.as_ref().is_some_and(|p| !p.expose().is_empty());
		let (database, language) = (
			change.default_database.as_deref().unwrap_or_default(),
			change.default_language.as_deref().unwrap_or_default(),
		);
		let credential = change.credential.as_deref().unwrap_or_default();
		// Which databases' users change: `"db":+"user"`, `"db":-"user"`, `"db":~"user"` (quoted, so names can't blur).
		let mappings = change
			.mappings
			.iter()
			.map(|m| match (&m.seen, &m.want) {
				(None, Some(w)) => format!("{:?}:+{:?}", m.database, w.name),
				(Some(s), None) => format!("{:?}:-{:?}", m.database, s.name),
				(_, w) => format!("{:?}:~{:?}", m.database, w.as_ref().map_or("", |w| w.name.as_str())),
			})
			.collect::<Vec<_>>()
			.join(",");
		let server_roles = memberships(&change.server_roles);
		match &result {
			Ok(()) => tracing::info!(
				target: AUDIT, user, connection, login, renamed_from, password, must_change = change.must_change,
				check_policy = change.check_policy, check_expiration = change.check_expiration, database, language,
				credential, enabled = change.enabled, connect = change.connect, unlock = change.unlock, mappings,
				server_roles, "{action}"
			),
			Err(e) => tracing::warn!(
				target: AUDIT, user, connection, login, renamed_from, password, mappings, server_roles, error = %e,
				"{action}: refused"
			),
		}
		result
	}

	/// Drops a login (audited, refused or not); its database users stay.
	pub async fn drop_login(&self, scope: &CallScope<'_>, connection: ConnectionId, name: &str) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			check_name(name)?;
			let mut session = scope.session(connection, Permission::Operate).await?;
			scope.run(QUICK, self.logins.drop_login(&mut *session, name)).await
		}
		.await;
		crate::scope::audit_outcome(
			"login dropped",
			scope.workspace,
			connection,
			name,
			result.as_ref().err(),
		);
		result
	}

	/// The User page's data (`name`: the user; `None`: a new one).
	pub async fn user_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		name: Option<&str>,
	) -> Result<UserForm> {
		check_name(database)?;
		if let Some(name) = name {
			check_name(name)?;
		}
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.logins.user_form(&mut *session, database, name))
			.await
	}

	/// Creates a database user or changes one (audited, refused or not: what it is set to, never the password).
	pub async fn save_user(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &UserChange,
		seen: Option<&UserDefinition>,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			check_name(&change.database)?;
			change.original.as_deref().map_or(Ok(()), check_name)?;
			let mut session = scope
				.session_in(connection, Permission::Operate, Some(&change.database))
				.await?;
			scope
				.run(QUICK, self.logins.save_user(&mut *session, change, seen))
				.await
		}
		.await;
		let action = if change.original.is_some() {
			"user changed"
		} else {
			"user created"
		};
		let user = scope.user();
		let (database, name) = (change.database.as_str(), change.name.trim());
		let renamed_from = change.original.as_deref().filter(|o| *o != name).unwrap_or_default();
		let password = change.password_text().is_some();
		let kind = format!("{:?}", change.kind);
		let (login, schema, language) = (
			change.login_name().unwrap_or_default(),
			change.schema().unwrap_or_default(),
			change.default_language.as_deref().unwrap_or_default(),
		);
		let roles = memberships(&change.roles);
		match &result {
			Ok(()) => tracing::info!(
				target: AUDIT, user, connection, database, name, renamed_from, kind, login, schema, language, password,
				roles, "{action}"
			),
			Err(e) => tracing::warn!(
				target: AUDIT, user, connection, database, name, renamed_from, kind, password, roles, error = %e,
				"{action}: refused"
			),
		}
		result
	}

	/// Drops a database user (audited, refused or not).
	pub async fn drop_user(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		name: &str,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			check_name(database)?;
			check_name(name)?;
			let mut session = scope
				.session_in(connection, Permission::Operate, Some(database))
				.await?;
			scope
				.run(QUICK, self.logins.drop_user(&mut *session, database, name))
				.await
		}
		.await;
		crate::scope::audit_outcome(
			"user dropped",
			scope.workspace,
			connection,
			&format!("{database}.{name}"),
			result.as_ref().err(),
		);
		result
	}

	/// The Role page's data (`database`: `None` for a server role; `name`: `None` for a new one).
	pub async fn role_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		name: Option<&str>,
	) -> Result<RoleForm> {
		database.map_or(Ok(()), check_name)?;
		name.map_or(Ok(()), check_name)?;
		let mut session = scope.session_in(connection, Permission::Browse, database).await?;
		scope
			.run(QUICK, self.logins.role_form(&mut *session, database, name))
			.await
	}

	/// Creates a role or changes it (audited, refused or not: its name, owner and members' changes).
	pub async fn save_role(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &RoleChange,
		seen: Option<&RoleDetails>,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			change.database.as_deref().map_or(Ok(()), check_name)?;
			change.original.as_deref().map_or(Ok(()), check_name)?;
			let mut session = scope
				.session_in(connection, Permission::Operate, change.database.as_deref())
				.await?;
			scope
				.run(QUICK, self.logins.save_role(&mut *session, change, seen))
				.await
		}
		.await;
		let action = match (change.original.is_some(), change.server()) {
			(true, true) => "server role changed",
			(false, true) => "server role created",
			(true, false) => "role changed",
			(false, false) => "role created",
		};
		let user = scope.user();
		let database = change.database.as_deref().unwrap_or_default();
		let name = change.name.trim();
		let renamed_from = change.original.as_deref().filter(|o| *o != name).unwrap_or_default();
		let owner = change.owner_name().unwrap_or_default();
		let (add, drop) = change.member_changes(seen);
		let quoted = |names: &[&str]| names.iter().map(|n| format!("{n:?}")).collect::<Vec<_>>().join(",");
		let (added, dropped) = (quoted(&add), quoted(&drop));
		match &result {
			Ok(()) => tracing::info!(
				target: AUDIT, user, connection, database, name, renamed_from, owner, added, dropped, "{action}"
			),
			Err(e) => tracing::warn!(
				target: AUDIT, user, connection, database, name, renamed_from, added, dropped, error = %e,
				"{action}: refused"
			),
		}
		result
	}

	/// Drops a role (audited, refused or not).
	pub async fn drop_role(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		name: &str,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			database.map_or(Ok(()), check_name)?;
			check_name(name)?;
			let mut session = scope.session_in(connection, Permission::Operate, database).await?;
			scope
				.run(QUICK, self.logins.drop_role(&mut *session, database, name))
				.await
		}
		.await;
		let what = database.map_or_else(|| name.to_owned(), |d| format!("{d}.{name}"));
		crate::scope::audit_outcome(
			if database.is_some() {
				"role dropped"
			} else {
				"server role dropped"
			},
			scope.workspace,
			connection,
			&what,
			result.as_ref().err(),
		);
		result
	}

	/// The Schema page's data (`name`: `None` for a new one).
	pub async fn schema_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		name: Option<&str>,
	) -> Result<SchemaForm> {
		check_name(database)?;
		name.map_or(Ok(()), check_name)?;
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.logins.schema_form(&mut *session, database, name))
			.await
	}

	/// Creates a schema or gives it another owner (audited, refused or not).
	pub async fn save_schema(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &SchemaChange,
		seen: Option<&SchemaDefinition>,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			check_name(&change.database)?;
			change.original.as_deref().map_or(Ok(()), check_name)?;
			let mut session = scope
				.session_in(connection, Permission::Operate, Some(&change.database))
				.await?;
			scope
				.run(QUICK, self.logins.save_schema(&mut *session, change, seen))
				.await
		}
		.await;
		let action = if change.original.is_some() {
			"schema changed"
		} else {
			"schema created"
		};
		let user = scope.user();
		let (database, name) = (change.database.as_str(), change.name.trim());
		let owner = change.owner_name().unwrap_or_default();
		match &result {
			Ok(()) => tracing::info!(target: AUDIT, user, connection, database, name, owner, "{action}"),
			Err(e) => tracing::warn!(
				target: AUDIT, user, connection, database, name, owner, error = %e, "{action}: refused"
			),
		}
		result
	}

	/// What a schema holds, and the schemas it can go to.
	pub async fn schema_contents(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		schema: &str,
	) -> Result<SchemaContents> {
		check_name(database)?;
		check_name(schema)?;
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.logins.schema_contents(&mut *session, database, schema))
			.await
	}

	/// Moves things to another schema (audited, refused or not).
	pub async fn move_objects(&self, scope: &CallScope<'_>, connection: ConnectionId, change: &SchemaMove) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			for name in [&change.database, &change.from, &change.to] {
				check_name(name)?;
			}
			for (_, name) in &change.items {
				check_name(name)?;
			}
			let mut session = scope
				.session_in(connection, Permission::Operate, Some(&change.database))
				.await?;
			scope.run(QUICK, self.logins.move_objects(&mut *session, change)).await
		}
		.await;
		let names: Vec<&str> = change.items.iter().map(|(_, n)| n.as_str()).collect();
		crate::scope::audit_outcome(
			"moved to another schema",
			scope.workspace,
			connection,
			&format!(
				"{}: {} to {}: {}",
				change.database,
				change.from,
				change.to,
				names.join(", ")
			),
			result.as_ref().err(),
		);
		result
	}

	/// Drops a schema (audited, refused or not).
	pub async fn drop_schema(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		name: &str,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			check_name(database)?;
			check_name(name)?;
			let mut session = scope
				.session_in(connection, Permission::Operate, Some(database))
				.await?;
			scope
				.run(QUICK, self.logins.drop_schema(&mut *session, database, name))
				.await
		}
		.await;
		crate::scope::audit_outcome(
			"schema dropped",
			scope.workspace,
			connection,
			&format!("{database}.{name}"),
			result.as_ref().err(),
		);
		result
	}

	/// The session for a credential: the server's, or in the database of a database scoped one.
	async fn credential_session(
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		permission: Permission,
	) -> Result<crate::pool::Pooled> {
		if let Some(db) = database {
			check_name(db)?;
			return scope.session_in(connection, permission, Some(db)).await;
		}
		let engine = scope.connection(connection, permission).await?.info.engine;
		if engine == ssmw_domain::server::Engine::AzureSqlDatabase {
			return Err(Error::Invalid("Azure SQL Database has no server credentials.".into()));
		}
		scope.session(connection, permission).await
	}

	/// The Credential page's data (`name` `None`: a new credential).
	pub async fn credential_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		name: Option<&str>,
	) -> Result<CredentialForm> {
		name.map_or(Ok(()), check_name)?;
		let mut session = Self::credential_session(scope, connection, database, Permission::Browse).await?;
		scope
			.run(QUICK, self.logins.credential_form(&mut *session, database, name))
			.await
	}

	/// Creates a credential or gives it a new identity / secret (audited, refused or not; never the secret).
	pub async fn save_credential(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &CredentialChange,
		seen: Option<&CredentialDetails>,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			change.original.as_deref().map_or(Ok(()), check_name)?;
			let mut session =
				Self::credential_session(scope, connection, change.database.as_deref(), Permission::Operate).await?;
			scope
				.run(QUICK, self.logins.save_credential(&mut *session, change, seen))
				.await
		}
		.await;
		let action = if change.original.is_some() {
			"credential changed"
		} else {
			"credential created"
		};
		let user = scope.user();
		let (database, name) = (change.database.as_deref().unwrap_or_default(), change.name.trim());
		let (secret_set, secret_erased) = (change.secret.is_some(), change.erase_secret);
		match &result {
			Ok(()) => tracing::info!(
				target: AUDIT, user, connection, database, name, secret_set, secret_erased, "{action}"
			),
			Err(e) => tracing::warn!(
				target: AUDIT, user, connection, database, name, secret_set, secret_erased, error = %e,
				"{action}: refused"
			),
		}
		result
	}

	/// Drops a credential (audited, refused or not).
	pub async fn drop_credential(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		name: &str,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			check_name(name)?;
			if name.starts_with("##") {
				return Err(Error::Invalid(
					"This credential is SQL Server's own and is not dropped.".into(),
				));
			}
			let mut session = Self::credential_session(scope, connection, database, Permission::Operate).await?;
			scope
				.run(QUICK, self.logins.drop_credential(&mut *session, database, name))
				.await
		}
		.await;
		let what = database.map_or_else(|| name.to_owned(), |d| format!("{d}.{name}"));
		crate::scope::audit_outcome(
			"credential dropped",
			scope.workspace,
			connection,
			&what,
			result.as_ref().err(),
		);
		result
	}

	/// The Key Properties page's data: a certificate's or key's in `database`.
	pub async fn key_properties(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		kind: ssmw_domain::keys::KeyKind,
		name: &str,
	) -> Result<ssmw_domain::keys::KeyProperties> {
		check_name(database)?;
		check_name(name)?;
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.logins.key_properties(&mut *session, database, kind, name))
			.await
	}

	/// The Data Masking page's data in `database` (changes run as a script in a query window).
	pub async fn masking_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<ssmw_domain::data_security::MaskingForm> {
		check_name(database)?;
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.logins.masking_form(&mut *session, database))
			.await
	}

	/// The Row-Level Security page's data in `database` (changes run as a script in a query window).
	pub async fn policy_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<ssmw_domain::data_security::PolicyForm> {
		check_name(database)?;
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope.run(QUICK, self.logins.policy_form(&mut *session, database)).await
	}

	/// The Database Encryption page's data: `database`'s TDE state.
	pub async fn database_encryption(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<ssmw_domain::keys::DatabaseEncryption> {
		check_name(database)?;
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.logins.database_encryption(&mut *session, database))
			.await
	}

	/// The explicit permissions of a principal, or on a securable, in `database` (`None`: the server's).
	pub async fn permissions_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		subject: &Subject,
	) -> Result<PermissionsForm> {
		database.map_or(Ok(()), check_name)?;
		match subject {
			Subject::Grantee(name) => check_name(name)?,
			Subject::Securable(s) => check_securable(s, database)?,
		}
		let mut session = scope.session_in(connection, Permission::Browse, database).await?;
		scope
			.run(QUICK, self.logins.permissions_form(&mut *session, database, subject))
			.await
	}

	/// What user or login `grantee` ends up with on `securable`, as SQL Server works it out (acting as `grantee` for
	/// the read: audited, and the session closed after any error rather than handed back).
	pub async fn effective_permissions(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		grantee: &str,
		securable: &Securable,
	) -> Result<EffectivePermissions> {
		database.map_or(Ok(()), check_name)?;
		check_name(grantee)?;
		check_securable(securable, database)?;
		let mut session = scope.session_in(connection, Permission::Browse, database).await?;
		let result = scope
			.run(
				QUICK,
				self
					.logins
					.effective_permissions(&mut *session, database, grantee, securable),
			)
			.await;
		if matches!(&result, Err(e) if !matches!(e, Error::NotFound)) {
			session.discard();
		}
		crate::scope::audit_outcome(
			"effective permissions read",
			scope.workspace,
			connection,
			&format!("{}.{grantee} {}", database.unwrap_or("(server)"), securable.display()),
			result.as_ref().err(),
		);
		result
	}

	/// Grants, denies and revokes permissions (audited, refused or not: each change).
	pub async fn save_permissions(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &PermissionsChange,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			change.database.as_deref().map_or(Ok(()), check_name)?;
			for c in &change.changes {
				check_name(&c.grantee)?;
				check_securable(&c.securable, change.database.as_deref())?;
			}
			let mut session = scope
				.session_in(connection, Permission::Operate, change.database.as_deref())
				.await?;
			scope
				.run(QUICK, self.logins.save_permissions(&mut *session, change))
				.await
		}
		.await;
		let user = scope.user();
		let database = change.database.as_deref().unwrap_or("(server)");
		// `DENY "SELECT" OBJECT "dbo.t" ("column") TO "app"`, quoted so names can't blur.
		let changes = change
			.changes
			.iter()
			.map(|c| {
				let how = match c.to {
					PermissionState::None | PermissionState::ColumnRevoke => "REVOKE",
					PermissionState::Grant => "GRANT",
					PermissionState::WithGrant => "GRANT+",
					PermissionState::Deny => "DENY",
				};
				let column = c.column.as_ref().map(|n| format!(" ({n:?})")).unwrap_or_default();
				format!(
					"{how} {:?} {} {:?}{column} TO {:?}",
					c.permission,
					c.securable.kind.class(),
					c.securable.display(),
					c.grantee
				)
			})
			.collect::<Vec<_>>()
			.join(",");
		match &result {
			Ok(()) => tracing::info!(target: AUDIT, user, connection, database, changes, "permissions changed"),
			Err(e) => tracing::warn!(
				target: AUDIT, user, connection, database, changes, error = %e, "permissions changed: refused"
			),
		}
		result
	}
}

/// A securable of the server, or of a database when there is one.
fn check_securable(s: &Securable, database: Option<&str>) -> Result<()> {
	if s.is_well_formed() && s.kind.on_server() == database.is_none() {
		Ok(())
	} else {
		Err(Error::Invalid("That isn't a securable name.".into()))
	}
}

/// Roles joined and left, quoted so names can't blur: `+"db_datareader",-"ops"`.
fn memberships(changes: &[RoleMembership]) -> String {
	changes
		.iter()
		.map(|m| format!("{}{:?}", if m.member { '+' } else { '-' }, m.role))
		.collect::<Vec<_>>()
		.join(",")
}
