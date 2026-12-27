//! The Schema page's change as T-SQL: `CREATE SCHEMA … AUTHORIZATION`, or `ALTER AUTHORIZATION ON SCHEMA::` for a
//! new owner. `CREATE SCHEMA` has to start its batch: the server runs the text as a batch of its own. Moving things to
//! another schema is `ALTER SCHEMA … TRANSFER`, one statement each, in one transaction.

use ssmw_domain::metadata::SchemaDefinition;
use ssmw_domain::schemas::{MovableClass, SchemaChange, SchemaContents, SchemaMove};
use ssmw_tsql::{QuoteError, quote_ident};

use crate::role::in_transaction;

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

/// The statements that move `change.items` (`now`: what the schema holds).
///
/// # Errors
/// [`SchemaError::Invalid`] with what stops the move ([`SchemaMove::problems`]); names that can't be quoted.
pub fn move_script(change: &SchemaMove, now: &SchemaContents) -> Result<String, SchemaError> {
	let problems = change.problems(now);
	if !problems.is_empty() {
		return Err(SchemaError::Invalid(problems));
	}
	let (from, to) = (quote_ident(&change.from)?, quote_ident(&change.to)?);
	let statements = change
		.items
		.iter()
		.map(|(class, name)| {
			let class = match class {
				MovableClass::Object => "OBJECT",
				MovableClass::Type => "TYPE",
				MovableClass::XmlSchemaCollection => "XML SCHEMA COLLECTION",
			};
			Ok(format!(
				"ALTER SCHEMA {to} TRANSFER {class}::{from}.{};",
				quote_ident(name)?
			))
		})
		.collect::<Result<Vec<_>, QuoteError>>()?;
	Ok(in_transaction(&statements))
}

#[cfg(test)]
mod tests {
	use ssmw_domain::schemas::Movable;

	use super::*;

	#[test]
	fn things_move_together() {
		let item = |class, kind: &str, name: &str, bound| Movable {
			class,
			kind: kind.into(),
			name: name.into(),
			grants: 0,
			used_by: 0,
			bound,
		};
		let now = SchemaContents {
			items: vec![
				item(MovableClass::Object, "U", "a]b", false),
				item(MovableClass::Type, "T", "Phone", false),
				item(MovableClass::XmlSchemaCollection, "XS", "Order", false),
				item(MovableClass::Object, "U", "Bound", true),
			],
			schemas: vec!["dbo".into()],
		};
		let mut c = SchemaMove {
			database: "Shop".into(),
			from: "sales".into(),
			to: "dbo".into(),
			items: vec![(MovableClass::Object, "a]b".into())],
		};
		assert_eq!(
			move_script(&c, &now).expect("script"),
			"ALTER SCHEMA [dbo] TRANSFER OBJECT::[sales].[a]]b];\n"
		);
		c.items.push((MovableClass::Type, "Phone".into()));
		c.items.push((MovableClass::XmlSchemaCollection, "Order".into()));
		let script = move_script(&c, &now).expect("script");
		assert!(script.contains("TRANSFER TYPE::[sales].[Phone];"), "{script}");
		assert!(
			script.contains("TRANSFER XML SCHEMA COLLECTION::[sales].[Order];"),
			"{script}"
		);
		assert!(script.contains("BEGIN TRANSACTION"), "{script}");
		c.items = vec![
			(MovableClass::Object, "Bound".into()),
			(MovableClass::Object, "gone".into()),
		];
		c.to = "nowhere".into();
		assert_eq!(c.problems(&now).len(), 3);
		c.items.clear();
		c.to = String::new();
		assert_eq!(
			c.problems(&now),
			["Tick what to move.", "Choose the schema to move to."]
		);
	}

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
