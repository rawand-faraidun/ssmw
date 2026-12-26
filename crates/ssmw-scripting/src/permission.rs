//! The Securables page's changes as T-SQL: `GRANT`, `GRANT … WITH GRANT OPTION`, `DENY` and `REVOKE` for each
//! permission that changes, then a check that each took — all in one transaction. Run in the grantee's database.
//!
//! Taking back a grant option needs `CASCADE`, which also takes back what the grantee granted on. An existing entry
//! is changed `AS` its grantor: SQL Server records a change under whoever makes it, so without `AS` the entry could be
//! left as it was (with no error). The check at the end turns that, or anything else that didn't land, into an error
//! that rolls the whole save back.

use std::fmt::Write as _;

use ssmw_domain::permissions::{PermissionChange, PermissionState, PermissionsChange, SecurableKind, SecurablesForm};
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
pub fn permissions_script(change: &PermissionsChange, form: &SecurablesForm) -> Result<String, PermissionError> {
	let problems = change.problems(form);
	if !problems.is_empty() {
		return Err(PermissionError::Invalid(problems));
	}
	if change.changes.is_empty() {
		return Ok(String::new());
	}
	let grantee = change.grantee.trim();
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
		let (statement, check) = one(c, grantee)?;
		statements.push(statement);
		checks.push(check);
	}
	statements.extend(checks);
	Ok(in_transaction(&statements))
}

/// The statement for one change, and the check that it took.
fn one(c: &PermissionChange, grantee: &str) -> Result<(String, String), PermissionError> {
	let s = &c.securable;
	let (schema, name) = (
		s.schema.as_deref().unwrap_or_default(),
		s.name.as_deref().unwrap_or_default(),
	);
	let (on, which) = match s.kind {
		SecurableKind::Database => (String::new(), "class = 0".to_owned()),
		SecurableKind::Schema => (
			format!(" ON SCHEMA::{}", quote_ident(name)?),
			format!("class = 3 AND major_id = SCHEMA_ID({})", quote_string(name)),
		),
		_ => {
			let object = format!("{}.{}", quote_ident(schema)?, quote_ident(name)?);
			let check = format!(
				"class = 1 AND major_id = OBJECT_ID({}) AND minor_id = 0",
				quote_string(&object)
			);
			(format!(" ON OBJECT::{object}"), check)
		}
	};
	let what = format!("{}{on}", c.permission);
	let who = quote_ident(grantee)?;
	let grantor = c.grantor.as_deref().map(str::trim).filter(|g| !g.is_empty());
	let by = match grantor {
		Some(g) => format!(" AS {}", quote_ident(g)?),
		None => String::new(),
	};
	let cascade = if c.cascades() { " CASCADE" } else { "" };
	let statement = match c.to {
		PermissionState::Grant if c.from == PermissionState::WithGrant => {
			format!("REVOKE GRANT OPTION FOR {what} FROM {who} CASCADE{by};")
		}
		PermissionState::Grant => format!("GRANT {what} TO {who}{by};"),
		PermissionState::WithGrant => format!("GRANT {what} TO {who} WITH GRANT OPTION{by};"),
		PermissionState::Deny => format!("DENY {what} TO {who}{cascade}{by};"),
		PermissionState::None | PermissionState::ColumnRevoke => format!("REVOKE {what} FROM {who}{cascade}{by};"),
	};
	let mut entry = format!(
		"SELECT 1 FROM sys.database_permissions WHERE {which} AND grantee_principal_id = DATABASE_PRINCIPAL_ID({}) AND \
		 permission_name = {}",
		quote_string(grantee),
		quote_string(&c.permission)
	);
	if let Some(g) = grantor {
		let _ = write!(
			entry,
			" AND grantor_principal_id = DATABASE_PRINCIPAL_ID({})",
			quote_string(g)
		);
	}
	let state = match c.to {
		PermissionState::Grant => Some('G'),
		PermissionState::WithGrant => Some('W'),
		PermissionState::Deny => Some('D'),
		PermissionState::None | PermissionState::ColumnRevoke => None,
	};
	let failed = quote_string(&format!(
		"{} for {grantee}: SQL Server didn't record the change.",
		statement.trim_end_matches(';')
	));
	let check = match state {
		Some(code) => format!("IF NOT EXISTS ({entry} AND state = '{code}') THROW 50000, {failed}, 1;"),
		None => format!("IF EXISTS ({entry}) THROW 50000, {failed}, 1;"),
	};
	Ok((statement, check))
}

#[cfg(test)]
mod tests {
	use ssmw_domain::permissions::Securable;

	use super::*;

	fn form() -> SecurablesForm {
		SecurablesForm {
			database_permissions: vec!["CREATE TABLE".into()],
			schema_permissions: vec!["SELECT".into()],
			object_permissions: vec!["SELECT".into(), "EXECUTE".into()],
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
			securable,
			permission: permission.into(),
			grantor: grantor.map(Into::into),
			from,
			to,
		}
	}

	fn script(changes: Vec<PermissionChange>) -> String {
		permissions_script(
			&PermissionsChange {
				database: "Shop".into(),
				grantee: "app".into(),
				changes,
			},
			&form(),
		)
		.expect("script")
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
		assert!(
			permissions_script(
				&PermissionsChange {
					database: "Shop".into(),
					grantee: "app".into(),
					changes: vec![bad],
				},
				&form(),
			)
			.is_err()
		);
	}
}
