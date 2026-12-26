//! The Schema page's change as T-SQL: `CREATE SCHEMA … AUTHORIZATION`, or `ALTER AUTHORIZATION ON SCHEMA::` for a
//! new owner. `CREATE SCHEMA` has to start its batch: the server runs the text as a batch of its own.

use ssmw_domain::metadata::SchemaDefinition;
use ssmw_domain::schemas::SchemaChange;
use ssmw_tsql::{QuoteError, quote_ident};

/// Why a schema change can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SchemaError {
	#[error("{}", .0.join(" "))]
	Invalid(Vec<String>),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

/// The statement for `change` (`current`: the schema as it is now; `None`: create it). Empty when nothing changes.
///
/// # Errors
/// [`SchemaError::Invalid`] with what stops the change ([`SchemaChange::problems`]); names that can't be quoted.
pub fn schema_script(change: &SchemaChange, current: Option<&SchemaDefinition>) -> Result<String, SchemaError> {
	let problems = change.problems(current);
	if !problems.is_empty() {
		return Err(SchemaError::Invalid(problems));
	}
	let name = quote_ident(change.name.trim())?;
	let owner = change.owner_name().map(quote_ident).transpose()?;
	Ok(match (current, owner) {
		(None, Some(o)) => format!("CREATE SCHEMA {name} AUTHORIZATION {o};\n"),
		(None, None) => format!("CREATE SCHEMA {name};\n"),
		(Some(now), Some(o)) if change.owner_name() != now.owner.as_deref() => {
			format!("ALTER AUTHORIZATION ON SCHEMA::{name} TO {o};\n")
		}
		(Some(_), _) => String::new(),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn new_schemas_and_new_owners() {
		let mut c = SchemaChange::new_in("Shop");
		c.name = "sa]les".into();
		assert_eq!(schema_script(&c, None).expect("script"), "CREATE SCHEMA [sa]]les];\n");
		c.owner = Some("ann".into());
		assert_eq!(
			schema_script(&c, None).expect("script"),
			"CREATE SCHEMA [sa]]les] AUTHORIZATION [ann];\n"
		);
		let now = SchemaDefinition {
			name: "sa]les".into(),
			owner: Some("ann".into()),
			built_in: false,
		};
		assert_eq!(schema_script(&c, Some(&now)).expect("script"), "");
		c.owner = Some("bob".into());
		assert_eq!(
			schema_script(&c, Some(&now)).expect("script"),
			"ALTER AUTHORIZATION ON SCHEMA::[sa]]les] TO [bob];\n"
		);
		c.name = "other".into();
		assert!(schema_script(&c, Some(&now)).is_err(), "no rename");
	}
}
