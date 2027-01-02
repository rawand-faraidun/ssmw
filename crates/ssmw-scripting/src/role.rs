//! The Role page's changes as T-SQL: `CREATE [SERVER] ROLE`, or the `ALTER … WITH NAME`, `ALTER AUTHORIZATION` and
//! `ADD` / `DROP MEMBER` statements that take a role from how it is now to how the page has it — in one transaction
//! when there is more than one. Database roles' statements run in their database.

use ssmw_domain::roles::{RoleChange, RoleDetails};
use ssmw_tsql::{QuoteError, quote_ident};

/// Why a role change can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RoleError {
	#[error("{}", .0.join(" "))]
	Invalid(Vec<String>),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

/// The statements for `change` (`current`: the role as it is now; `None`: create it). Empty when nothing changes.
///
/// # Errors
/// [`RoleError::Invalid`] with what stops the change ([`RoleChange::problems`]); names that can't be quoted.
pub fn role_script(change: &RoleChange, current: Option<&RoleDetails>) -> Result<String, RoleError> {
	let problems = change.problems(current);
	if !problems.is_empty() {
		return Err(RoleError::Invalid(problems));
	}
	let (role, class) = if change.server() {
		("SERVER ROLE", "SERVER ROLE")
	} else {
		("ROLE", "ROLE")
	};
	let name = quote_ident(change.name.trim())?;
	let mut statements = Vec::new();
	let (add, drop) = change.member_changes(current);
	let owner = change.owner_name().map(quote_ident).transpose()?;
	// The owner changes last: whoever may change the role only as its owner still can, up to there.
	let mut give_away = None;
	match current {
		None => match &owner {
			Some(o) if !add.is_empty() => {
				statements.push(format!("CREATE {role} {name};"));
				give_away = Some(o.clone());
			}
			Some(o) => statements.push(format!("CREATE {role} {name} AUTHORIZATION {o};")),
			None => statements.push(format!("CREATE {role} {name};")),
		},
		Some(now) => {
			let d = &now.definition;
			if change.name.trim() != d.name {
				statements.push(format!("ALTER {role} {} WITH NAME = {name};", quote_ident(&d.name)?));
			}
			if change.owner_name().is_some_and(|o| Some(o) != d.owner.as_deref()) {
				give_away.clone_from(&owner);
			}
		}
	}
	for m in drop {
		statements.push(format!("ALTER {role} {name} DROP MEMBER {};", quote_ident(m)?));
	}
	for m in add {
		statements.push(format!("ALTER {role} {name} ADD MEMBER {};", quote_ident(m)?));
	}
	if let Some(o) = give_away {
		statements.push(format!("ALTER AUTHORIZATION ON {class}::{name} TO {o};"));
	}
	Ok(in_transaction(&statements))
}

/// The statements, one per line; more than one go in a transaction that rolls back on any error.
pub(crate) fn in_transaction(statements: &[String]) -> String {
	match statements {
		[] => String::new(),
		[one] => format!("{one}\n"),
		many => {
			let mut out = String::from("SET XACT_ABORT ON;\nBEGIN TRY\nBEGIN TRANSACTION;\n");
			for s in many {
				out.push_str(s);
				out.push('\n');
			}
			out.push_str(
				"COMMIT TRANSACTION;\nEND TRY\nBEGIN CATCH\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n\tSET XACT_ABORT OFF;\n\
				 \tTHROW;\nEND CATCH;\nSET XACT_ABORT OFF;\n",
			);
			out
		}
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::RoleDefinition;

	use super::*;

	fn existing(members: &[&str]) -> RoleDetails {
		RoleDetails {
			definition: RoleDefinition {
				name: "readers".into(),
				owner: Some("dbo".into()),
				server: false,
				built_in: false,
			},
			public: false,
			members: members.iter().map(|m| (*m).to_owned()).collect(),
			pinned: Vec::new(),
		}
	}

	#[test]
	fn a_new_role_with_members_is_one_transaction() {
		let mut c = RoleChange::new_in(None);
		c.name = "ops]x".into();
		c.owner = Some("sa".into());
		assert_eq!(
			role_script(&c, None).expect("script"),
			"CREATE SERVER ROLE [ops]]x] AUTHORIZATION [sa];\n"
		);
		c.members = vec!["ann".into()];
		let script = role_script(&c, None).expect("script");
		assert!(
			script.contains(
				"CREATE SERVER ROLE [ops]]x];\nALTER SERVER ROLE [ops]]x] ADD MEMBER [ann];\n\
				 ALTER AUTHORIZATION ON SERVER ROLE::[ops]]x] TO [sa];\n"
			) && script.starts_with("SET XACT_ABORT ON;"),
			"{script}"
		);
	}

	#[test]
	fn an_existing_role_changes_by_difference() {
		let now = existing(&["ann", "bob"]);
		let mut c = RoleChange::from_role(Some("Shop"), &now);
		assert_eq!(role_script(&c, Some(&now)).expect("script"), "");
		c.name = "viewers".into();
		c.owner = Some("app".into());
		c.members = vec!["bob".into(), "cat".into()];
		let script = role_script(&c, Some(&now)).expect("script");
		assert!(
			script.contains(
				"ALTER ROLE [readers] WITH NAME = [viewers];\nALTER ROLE [viewers] DROP MEMBER [ann];\n\
				 ALTER ROLE [viewers] ADD MEMBER [cat];\nALTER AUTHORIZATION ON ROLE::[viewers] TO [app];\n"
			),
			"{script}"
		);
	}
}
