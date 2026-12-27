//! The permission pages' changes as T-SQL: `GRANT`, `GRANT … WITH GRANT OPTION`, `DENY` and `REVOKE` for each
//! permission that changes, then a check that each took — all in one transaction. Run in the securables' database
//! (master for the server's).
//!
//! Taking back a grant option needs `CASCADE`, which also takes back what the grantee granted on. An existing entry
//! is changed `AS` its grantor: SQL Server records a change under whoever makes it, so without `AS` the entry could be
//! left as it was (with no error). The check at the end turns that, or anything else that didn't land, into an error
//! that rolls the whole save back.
//!
//! A column keeps an entry only where it differs from the whole object: making it the same again (its own entry gone)
//! is the object's own statement on the column, and `REVOKE` on a column of a granted object leaves an entry of its own.

use std::fmt::Write as _;

use ssmw_domain::permissions::{
	PermissionChange, PermissionState, PermissionsChange, PermissionsForm, Securable, SecurableKind,
};
use ssmw_tsql::{QuoteError, quote_ident, quote_string};

use crate::role::in_transaction;

/// Why a permissions change can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PermissionError {
	#[error("{}", .0.join(" "))]
	Invalid(Vec<String>),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

/// The statements for `change`, checked against `form` (the permission names this server has). Empty when nothing
/// changes.
///
/// # Errors
/// [`PermissionError::Invalid`] with what stops the change ([`PermissionsChange::problems`]); names that can't be
/// quoted.
pub fn permissions_script(change: &PermissionsChange, form: &PermissionsForm) -> Result<String, PermissionError> {
	let problems = change.problems(form);
	if !problems.is_empty() {
		return Err(PermissionError::Invalid(problems));
	}
	let mut statements = Vec::new();
	let mut checks = Vec::new();
	for c in &change.changes {
		// Only the server's own names (checked above), which are words and spaces.
		if !c.permission.chars().all(|ch| ch.is_ascii_uppercase() || ch == ' ') {
			return Err(PermissionError::Invalid(vec![format!(
				"{} isn't a permission name.",
				c.permission
			)]));
		}
		let (statement, check) = one(c)?;
		statements.push(statement);
		checks.push(check);
	}
	statements.extend(checks);
	Ok(in_transaction(&statements))
}

/// The `ON` clause's name for `s` (none for the database and the server), and how the catalog finds its entries.
fn located(s: &Securable) -> Result<(Option<String>, String), QuoteError> {
	let name = s.name.as_deref().unwrap_or_default();
	let full = match &s.schema {
		Some(schema) => format!("{}.{}", quote_ident(schema)?, quote_ident(name)?),
		None if s.name.is_some() => quote_ident(name)?,
		None => String::new(),
	};
	let (text, named) = (quote_string(name), quote_string(&full));
	let id = match s.kind {
		SecurableKind::Database => return Ok((None, "class = 0".to_owned())),
		SecurableKind::Server => return Ok((None, "class = 100".to_owned())),
		SecurableKind::Schema => format!("class = 3 AND major_id = SCHEMA_ID({text})"),
		SecurableKind::User | SecurableKind::Role | SecurableKind::ApplicationRole => {
			format!("class = 4 AND major_id = DATABASE_PRINCIPAL_ID({text})")
		}
		SecurableKind::Assembly => {
			format!("class = 5 AND major_id = (SELECT assembly_id FROM sys.assemblies WHERE name = {text})")
		}
		SecurableKind::Type => format!("class = 6 AND major_id = TYPE_ID({named})"),
		SecurableKind::XmlSchemaCollection => format!(
			"class = 10 AND major_id = (SELECT xml_collection_id FROM sys.xml_schema_collections WHERE schema_id = \
			 SCHEMA_ID({}) AND name = {text})",
			quote_string(s.schema.as_deref().unwrap_or_default())
		),
		SecurableKind::SymmetricKey => {
			format!("class = 24 AND major_id = (SELECT symmetric_key_id FROM sys.symmetric_keys WHERE name = {text})")
		}
		SecurableKind::Certificate => {
			format!("class = 25 AND major_id = (SELECT certificate_id FROM sys.certificates WHERE name = {text})")
		}
		SecurableKind::AsymmetricKey => {
			format!("class = 26 AND major_id = (SELECT asymmetric_key_id FROM sys.asymmetric_keys WHERE name = {text})")
		}
		SecurableKind::Login | SecurableKind::ServerRole => format!("class = 101 AND major_id = {}", server_id(name)),
		SecurableKind::Endpoint => {
			format!("class = 105 AND major_id = (SELECT endpoint_id FROM sys.endpoints WHERE name = {text})")
		}
		SecurableKind::AvailabilityGroup => format!(
			"class = 108 AND major_id IN (SELECT r.replica_metadata_id FROM sys.availability_replicas AS r JOIN \
			 sys.availability_groups AS g ON g.group_id = r.group_id WHERE g.name = {text})"
		),
		_ => format!("class = 1 AND major_id = OBJECT_ID({named})"),
	};
	Ok((Some(format!("{}::{full}", s.kind.class())), id))
}

/// A login's or server role's id.
fn server_id(name: &str) -> String {
	format!(
		"(SELECT principal_id FROM sys.server_principals WHERE name = {})",
		quote_string(name)
	)
}

/// The statement for one change, and the check that it took.
fn one(c: &PermissionChange) -> Result<(String, String), PermissionError> {
	let server = c.securable.kind.on_server();
	let (named, mut which) = located(&c.securable)?;
	let mut on = named.as_ref().map(|n| format!(" ON {n}")).unwrap_or_default();
	if let Some(column) = &c.column {
		let _ = write!(on, " ({})", quote_ident(column)?);
		let _ = write!(
			which,
			" AND minor_id = (SELECT column_id FROM sys.columns WHERE object_id = major_id AND name = {})",
			quote_string(column)
		);
	} else if c.securable.kind.in_schema() {
		which.push_str(" AND minor_id = 0");
	}
	let what = format!("{}{on}", c.permission);
	let who = quote_ident(&c.grantee)?;
	let grantor = c.grantor.as_deref().map(str::trim).filter(|g| !g.is_empty());
	let by = match grantor {
		Some(g) => format!(" AS {}", quote_ident(g)?),
		None => String::new(),
	};
	let cascade = if c.cascades() { " CASCADE" } else { "" };
	// A column going back to what its object has gets the object's own state, which SQL Server then drops the entry for.
	let goal = if c.to == PermissionState::None { c.whole } else { c.to };
	let statement = match goal {
		PermissionState::Grant if c.before() == PermissionState::WithGrant => {
			format!("REVOKE GRANT OPTION FOR {what} FROM {who} CASCADE{by};")
		}
		PermissionState::Grant => format!("GRANT {what} TO {who}{by};"),
		PermissionState::WithGrant => format!("GRANT {what} TO {who} WITH GRANT OPTION{by};"),
		PermissionState::Deny => format!("DENY {what} TO {who}{cascade}{by};"),
		PermissionState::None | PermissionState::ColumnRevoke => format!("REVOKE {what} FROM {who}{cascade}{by};"),
	};
	let (entries, principal): (_, fn(&str) -> String) = if server {
		("sys.server_permissions", server_id)
	} else {
		("sys.database_permissions", |n| {
			format!("DATABASE_PRINCIPAL_ID({})", quote_string(n))
		})
	};
	let mut entry = format!(
		"SELECT 1 FROM {entries} WHERE {which} AND grantee_principal_id = {} AND permission_name = {}",
		principal(&c.grantee),
		quote_string(&c.permission)
	);
	if let Some(g) = grantor {
		let _ = write!(entry, " AND grantor_principal_id = {}", principal(g));
	}
	let state = match c.to {
		PermissionState::Grant => Some('G'),
		PermissionState::WithGrant => Some('W'),
		PermissionState::Deny => Some('D'),
		PermissionState::ColumnRevoke => Some('R'),
		PermissionState::None => None,
	};
	let failed = quote_string(&format!(
		"{} for {}: SQL Server didn't record the change.",
		statement.trim_end_matches(';'),
		c.grantee
	));
	let check = match state {
		Some(code) => format!("IF NOT EXISTS ({entry} AND state = '{code}') THROW 50000, {failed}, 1;"),
		None => format!("IF EXISTS ({entry}) THROW 50000, {failed}, 1;"),
	};
	Ok((statement, check))
}

#[cfg(test)]
mod tests {
	use ssmw_domain::permissions::{ClassPermissions, Principal, PrincipalKind, Subject};

	use super::*;

	fn form() -> PermissionsForm {
		let class = |class: &str, names: &[&str]| ClassPermissions {
			class: class.into(),
			names: names.iter().map(|n| (*n).to_owned()).collect(),
		};
		PermissionsForm {
			principals: vec![Principal {
				name: "app".into(),
				kind: PrincipalKind::User,
				refused: None,
				owner: false,
				impersonable: true,
			}],
			permissions: vec![
				class("DATABASE", &["CREATE TABLE"]),
				class("SCHEMA", &["SELECT"]),
				class("OBJECT", &["SELECT", "EXECUTE"]),
				class("TYPE", &["EXECUTE"]),
				class("XML SCHEMA COLLECTION", &["EXECUTE"]),
				class("CERTIFICATE", &["CONTROL"]),
				class("ROLE", &["ALTER"]),
				class("SERVER", &["VIEW SERVER STATE"]),
				class("LOGIN", &["IMPERSONATE"]),
				class("SERVER ROLE", &["ALTER"]),
				class("ENDPOINT", &["CONNECT"]),
				class("AVAILABILITY GROUP", &["CONTROL"]),
			],
			sees_all: true,
			..Default::default()
		}
	}

	fn change(
		securable: Securable,
		permission: &str,
		grantor: Option<&str>,
		from: PermissionState,
		to: PermissionState,
	) -> PermissionChange {
		PermissionChange {
			grantee: "app".into(),
			securable,
			column: None,
			permission: permission.into(),
			grantor: grantor.map(Into::into),
			whole: PermissionState::None,
			from,
			to,
		}
	}

	fn save(changes: Vec<PermissionChange>) -> PermissionsChange {
		let server = changes.iter().any(|c| c.securable.kind.on_server());
		PermissionsChange {
			database: (!server).then(|| "Shop".into()),
			subject: Subject::Grantee("app".into()),
			changes,
		}
	}

	fn script(changes: Vec<PermissionChange>) -> String {
		permissions_script(&save(changes), &form()).expect("script")
	}

	#[test]
	fn each_transition_has_its_statement() {
		use PermissionState::{Deny, Grant, WithGrant};
		let gone = PermissionState::None;
		let t = || Securable::object(SecurableKind::Table, "dbo", "t]x");
		let cases = [
			(
				change(t(), "SELECT", None, gone, Grant),
				"GRANT SELECT ON OBJECT::[dbo].[t]]x] TO [app];",
			),
			(
				change(t(), "SELECT", Some("dbo"), Grant, WithGrant),
				"GRANT SELECT ON OBJECT::[dbo].[t]]x] TO [app] WITH GRANT OPTION AS [dbo];",
			),
			(
				change(t(), "SELECT", Some("dbo"), WithGrant, Grant),
				"REVOKE GRANT OPTION FOR SELECT ON OBJECT::[dbo].[t]]x] FROM [app] CASCADE AS [dbo];",
			),
			(
				change(t(), "SELECT", Some("dbo"), WithGrant, Deny),
				"DENY SELECT ON OBJECT::[dbo].[t]]x] TO [app] CASCADE AS [dbo];",
			),
			(
				change(t(), "SELECT", Some("ann"), Grant, gone),
				"REVOKE SELECT ON OBJECT::[dbo].[t]]x] FROM [app] AS [ann];",
			),
			(
				change(t(), "SELECT", Some("dbo"), WithGrant, gone),
				"REVOKE SELECT ON OBJECT::[dbo].[t]]x] FROM [app] CASCADE AS [dbo];",
			),
			(
				change(Securable::schema("sales"), "SELECT", None, gone, Deny),
				"DENY SELECT ON SCHEMA::[sales] TO [app];",
			),
			(
				change(Securable::database(), "CREATE TABLE", Some("dbo"), Deny, Grant),
				"GRANT CREATE TABLE TO [app] AS [dbo];",
			),
		];
		for (c, statement) in cases {
			let text = script(vec![c]);
			assert!(text.contains(&format!("\n{statement}\n")), "{text}");
		}
	}

	#[test]
	fn each_change_is_checked_before_the_commit() {
		let text = script(vec![
			change(
				Securable::database(),
				"CREATE TABLE",
				None,
				PermissionState::None,
				PermissionState::Grant,
			),
			change(
				Securable::object(SecurableKind::Procedure, "dbo", "p'q"),
				"EXECUTE",
				Some("ann"),
				PermissionState::Grant,
				PermissionState::None,
			),
		]);
		assert!(
			text.contains(
				"BEGIN TRANSACTION;\nGRANT CREATE TABLE TO [app];\nREVOKE EXECUTE ON OBJECT::[dbo].[p'q] FROM [app] AS [ann];\n\
				 IF NOT EXISTS (SELECT 1 FROM sys.database_permissions WHERE class = 0 AND grantee_principal_id = \
				 DATABASE_PRINCIPAL_ID(N'app') AND permission_name = N'CREATE TABLE' AND state = 'G') THROW 50000, "
			),
			"{text}"
		);
		assert!(
			text.contains(
				"IF EXISTS (SELECT 1 FROM sys.database_permissions WHERE class = 1 AND major_id = OBJECT_ID(N'[dbo].[p''q]') \
				 AND minor_id = 0 AND grantee_principal_id = DATABASE_PRINCIPAL_ID(N'app') AND permission_name = N'EXECUTE' AND \
				 grantor_principal_id = DATABASE_PRINCIPAL_ID(N'ann')) THROW 50000, "
			),
			"{text}"
		);
		let mut bad = change(
			Securable::database(),
			"CREATE TABLE",
			None,
			PermissionState::None,
			PermissionState::Grant,
		);
		bad.permission = "CREATE TABLE; DROP".into();
		assert!(permissions_script(&save(vec![bad]), &form()).is_err());
	}

	#[test]
	fn a_column_follows_its_table_again_through_the_table_s_own_statement() {
		use PermissionState as S;
		let on_column = |whole, from, to| PermissionChange {
			column: Some("sec]ret".into()),
			whole,
			..change(
				Securable::object(SecurableKind::Table, "dbo", "t"),
				"SELECT",
				Some("dbo"),
				from,
				to,
			)
		};
		let on = "ON OBJECT::[dbo].[t] ([sec]]ret])";
		let cases = [
			(
				S::None,
				S::None,
				S::Grant,
				format!("GRANT SELECT {on} TO [app] AS [dbo];"),
			),
			(
				S::None,
				S::Grant,
				S::None,
				format!("REVOKE SELECT {on} FROM [app] AS [dbo];"),
			),
			(
				S::Grant,
				S::None,
				S::ColumnRevoke,
				format!("REVOKE SELECT {on} FROM [app] AS [dbo];"),
			),
			(
				S::Grant,
				S::ColumnRevoke,
				S::None,
				format!("GRANT SELECT {on} TO [app] AS [dbo];"),
			),
			(
				S::Deny,
				S::Grant,
				S::None,
				format!("DENY SELECT {on} TO [app] AS [dbo];"),
			),
			(
				S::WithGrant,
				S::None,
				S::Grant,
				format!("REVOKE GRANT OPTION FOR SELECT {on} FROM [app] CASCADE AS [dbo];"),
			),
			(
				S::WithGrant,
				S::Deny,
				S::None,
				format!("GRANT SELECT {on} TO [app] WITH GRANT OPTION AS [dbo];"),
			),
		];
		for (whole, from, to, statement) in cases {
			let text = script(vec![on_column(whole, from, to)]);
			assert!(text.contains(&format!("\n{statement}\n")), "{statement} in {text}");
			assert!(text.contains("AND name = N'sec]ret')"), "{text}");
		}
		let revoked = script(vec![on_column(S::Grant, S::None, S::ColumnRevoke)]);
		assert!(revoked.contains("AND state = 'R') THROW"), "{revoked}");
	}

	#[test]
	fn every_kind_is_named_and_found_its_own_way() {
		use PermissionState::{Grant, None as Gone};
		let cases = [
			(
				Securable::server(),
				"VIEW SERVER STATE",
				"GRANT VIEW SERVER STATE TO [app];",
				"class = 100",
			),
			(
				Securable::named(SecurableKind::Login, "o'k"),
				"IMPERSONATE",
				"GRANT IMPERSONATE ON LOGIN::[o'k] TO [app];",
				"class = 101 AND major_id = (SELECT principal_id FROM sys.server_principals WHERE name = N'o''k')",
			),
			(
				Securable::named(SecurableKind::ServerRole, "ops"),
				"ALTER",
				"GRANT ALTER ON SERVER ROLE::[ops] TO [app];",
				"class = 101",
			),
			(
				Securable::named(SecurableKind::Endpoint, "Mirror"),
				"CONNECT",
				"GRANT CONNECT ON ENDPOINT::[Mirror] TO [app];",
				"class = 105",
			),
			(
				Securable::named(SecurableKind::AvailabilityGroup, "ag"),
				"CONTROL",
				"GRANT CONTROL ON AVAILABILITY GROUP::[ag] TO [app];",
				"class = 108",
			),
			(
				Securable::object(SecurableKind::Type, "dbo", "Lines"),
				"EXECUTE",
				"GRANT EXECUTE ON TYPE::[dbo].[Lines] TO [app];",
				"class = 6 AND major_id = TYPE_ID(N'[dbo].[Lines]') AND minor_id = 0",
			),
			(
				Securable::object(SecurableKind::XmlSchemaCollection, "dbo", "Order"),
				"EXECUTE",
				"GRANT EXECUTE ON XML SCHEMA COLLECTION::[dbo].[Order] TO [app];",
				"class = 10",
			),
			(
				Securable::named(SecurableKind::Certificate, "cert"),
				"CONTROL",
				"GRANT CONTROL ON CERTIFICATE::[cert] TO [app];",
				"class = 25",
			),
			(
				Securable::named(SecurableKind::Role, "readers"),
				"ALTER",
				"GRANT ALTER ON ROLE::[readers] TO [app];",
				"class = 4 AND major_id = DATABASE_PRINCIPAL_ID(N'readers')",
			),
		];
		for (securable, permission, statement, which) in cases {
			let text = script(vec![change(securable.clone(), permission, None, Gone, Grant)]);
			assert!(text.contains(&format!("\n{statement}\n")), "{statement} in {text}");
			assert!(text.contains(which), "{which} in {text}");
			let entries = if securable.kind.on_server() {
				"FROM sys.server_permissions"
			} else {
				"FROM sys.database_permissions"
			};
			assert!(text.contains(entries), "{text}");
		}
	}
}
