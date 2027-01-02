//! Script As CREATE / DROP for the objects SSMW scripts on the server's side: logins and users (see
//! [`crate::principal`]), schemas, synonyms, sequences, types, roles and Agent jobs — written like SSMS's
//! Script As.

use std::fmt::Write as _;

use ssmw_domain::metadata::{
	RoleDefinition, SchemaDefinition, ScriptAction, ScriptFacts, SequenceDefinition, SynonymDefinition, TypeDefinition,
};
use ssmw_tsql::{quote_ident, quote_string};

use crate::maintenance::use_database;
pub use crate::principal::ObjectScriptError;
use crate::principal::{login_script, user_script};

/// The script for one object, after `USE [database]` when given (leave it out on Azure SQL Database).
///
/// # Errors
/// [`ObjectScriptError::Unsupported`] for built-in objects and what SSMW can't script faithfully yet; bad names.
pub fn script_object(
	facts: &ScriptFacts,
	action: ScriptAction,
	database: Option<&str>,
) -> Result<String, ObjectScriptError> {
	let mut out = database.map(use_database).transpose()?.unwrap_or_default();
	let uses = match facts {
		ScriptFacts::Columns(c) => Some(crate::dml::rows(c, action)?),
		ScriptFacts::Procedure(p) if action == ScriptAction::Execute => Some(crate::dml::execute(p)?),
		_ if action.uses() => {
			return Err(ObjectScriptError::Unsupported(
				"this script for this kind of object".into(),
			));
		}
		_ => None,
	};
	if let Some(statement) = uses {
		let _ = write!(
			out,
			"{statement}
GO
"
		);
		return Ok(out);
	}
	let (drop, create) = match facts {
		ScriptFacts::Job(j) => {
			out.push_str(&crate::job_script::job(j, action)?);
			return Ok(out);
		}
		ScriptFacts::Login(l) => return login_script(l, action, database),
		ScriptFacts::User(u) => return user_script(u, action, database),
		ScriptFacts::Schema(s) => schema(s)?,
		ScriptFacts::Synonym(s) => synonym(s)?,
		ScriptFacts::Sequence(s) => sequence(s)?,
		ScriptFacts::Type(t) => user_type(t)?,
		ScriptFacts::Role(r) => role(r)?,
		ScriptFacts::Columns(_) | ScriptFacts::Procedure(_) => {
			return Err(ObjectScriptError::Unsupported(
				"this script for this kind of object".into(),
			));
		}
	};
	if action.drops() {
		let _ = write!(out, "{drop}\nGO\n");
	}
	if action.creates() {
		let _ = write!(out, "{create}\nGO\n");
	}
	Ok(out)
}

fn built_in(what: &str, name: &str) -> ObjectScriptError {
	ObjectScriptError::Unsupported(format!("{what} {name}: it comes with SQL Server"))
}

fn two_part(schema: &str, name: &str) -> Result<String, ObjectScriptError> {
	Ok(format!("{}.{}", quote_ident(schema)?, quote_ident(name)?))
}

/// `AUTHORIZATION [owner]` when there is one.
fn authorization(owner: Option<&String>) -> Result<String, ObjectScriptError> {
	Ok(match owner {
		Some(owner) => format!(" AUTHORIZATION {}", quote_ident(owner)?),
		None => String::new(),
	})
}

type DropCreate = (String, String);

fn schema(s: &SchemaDefinition) -> Result<DropCreate, ObjectScriptError> {
	if s.built_in {
		return Err(built_in("schema", &s.name));
	}
	let name = quote_ident(&s.name)?;
	Ok((
		format!("DROP SCHEMA IF EXISTS {name};"),
		format!("CREATE SCHEMA {name}{};", authorization(s.owner.as_ref())?),
	))
}

fn synonym(s: &SynonymDefinition) -> Result<DropCreate, ObjectScriptError> {
	if s.target.last().is_none_or(String::is_empty) {
		return Err(ObjectScriptError::Unsupported(format!(
			"synonym {}: its target's name couldn't be read",
			s.name
		)));
	}
	let name = two_part(&s.schema, &s.name)?;
	let target = s
		.target
		.iter()
		.map(|p| {
			if p.is_empty() {
				Ok(String::new())
			} else {
				quote_ident(p)
			}
		})
		.collect::<Result<Vec<_>, _>>()?
		.join(".");
	Ok((
		format!("DROP SYNONYM IF EXISTS {name};"),
		format!("CREATE SYNONYM {name} FOR {target};"),
	))
}

/// A number as the catalog printed it: digits, a sign, a decimal point.
fn number(text: &str) -> Result<&str, ObjectScriptError> {
	let digits = text.strip_prefix('-').unwrap_or(text);
	if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '.') {
		Ok(text)
	} else {
		Err(ObjectScriptError::Unsupported(format!("the sequence value {text}")))
	}
}

/// A type as the catalog describes it: a system type with its size, or a bracketed alias type.
pub(crate) fn type_text(text: &str) -> Result<&str, ObjectScriptError> {
	let system = text
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || matches!(c, '(' | ')' | ',' | ' '));
	if system || text.starts_with('[') {
		Ok(text)
	} else {
		Err(ObjectScriptError::Unsupported(format!("the type {text}")))
	}
}

fn sequence(s: &SequenceDefinition) -> Result<DropCreate, ObjectScriptError> {
	let name = two_part(&s.schema, &s.name)?;
	let mut create = format!(
		"CREATE SEQUENCE {name}\n\tAS {}\n\tSTART WITH {}\n\tINCREMENT BY {}\n\tMINVALUE {}\n\tMAXVALUE {}\n\t{}",
		type_text(&s.type_sql)?,
		number(&s.start)?,
		number(&s.increment)?,
		number(&s.minimum)?,
		number(&s.maximum)?,
		if s.cycle { "CYCLE" } else { "NO CYCLE" }
	);
	match &s.cache {
		None => create.push_str("\n\tNO CACHE"),
		Some(None) => create.push_str("\n\tCACHE"),
		Some(Some(n)) => {
			let _ = write!(create, "\n\tCACHE {}", number(n)?);
		}
	}
	create.push(';');
	Ok((format!("DROP SEQUENCE IF EXISTS {name};"), create))
}

fn user_type(t: &TypeDefinition) -> Result<DropCreate, ObjectScriptError> {
	if let (Some(table), None) = (&t.table, &t.unsupported) {
		return Ok((
			format!("DROP TYPE IF EXISTS {};", two_part(&t.schema, &t.name)?),
			crate::table::create_table_type(&t.schema, &t.name, table)?,
		));
	}
	let (Some(base), None) = (&t.base, &t.unsupported) else {
		return Err(ObjectScriptError::Unsupported(
			t.unsupported.clone().unwrap_or_else(|| format!("the type {}", t.name)),
		));
	};
	let name = two_part(&t.schema, &t.name)?;
	Ok((
		format!("DROP TYPE IF EXISTS {name};"),
		format!(
			"CREATE TYPE {name} FROM {} {};",
			type_text(base)?,
			if t.nullable { "NULL" } else { "NOT NULL" }
		),
	))
}

fn role(r: &RoleDefinition) -> Result<DropCreate, ObjectScriptError> {
	if r.built_in {
		return Err(built_in("role", &r.name));
	}
	let name = quote_ident(&r.name)?;
	let owner = authorization(r.owner.as_ref())?;
	Ok(if r.server {
		(
			format!(
				"IF EXISTS (SELECT 1 FROM sys.server_principals WHERE name = {} AND type = 'R')\n\tDROP SERVER ROLE {name};",
				quote_string(&r.name)
			),
			format!("CREATE SERVER ROLE {name}{owner};"),
		)
	} else {
		(
			format!("DROP ROLE IF EXISTS {name};"),
			format!("CREATE ROLE {name}{owner};"),
		)
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn both(facts: &ScriptFacts) -> String {
		script_object(facts, ScriptAction::DropAndCreate, Some("Shop")).expect("script")
	}

	#[test]
	fn schemas_synonyms_sequences_types_and_roles() {
		let schema = ScriptFacts::Schema(SchemaDefinition {
			name: "sa]les".into(),
			owner: Some("dbo".into()),
			built_in: false,
		});
		assert_eq!(
			both(&schema),
			"USE [Shop];\nGO\nDROP SCHEMA IF EXISTS [sa]]les];\nGO\nCREATE SCHEMA [sa]]les] AUTHORIZATION [dbo];\nGO\n"
		);
		let synonym = ScriptFacts::Synonym(SynonymDefinition {
			schema: "dbo".into(),
			name: "Remote".into(),
			target: vec!["Archive".into(), String::new(), "Invoice".into()],
		});
		assert!(both(&synonym).contains("CREATE SYNONYM [dbo].[Remote] FOR [Archive]..[Invoice];\nGO\n"));
		let unread = ScriptFacts::Synonym(SynonymDefinition {
			target: Vec::new(),
			..match synonym {
				ScriptFacts::Synonym(s) => s,
				_ => unreachable!(),
			}
		});
		assert!(script_object(&unread, ScriptAction::Create, None).is_err());
		let sequence = ScriptFacts::Sequence(SequenceDefinition {
			schema: "sales".into(),
			name: "InvoiceNumber".into(),
			type_sql: "bigint".into(),
			start: "1000".into(),
			increment: "1".into(),
			minimum: "-9223372036854775808".into(),
			maximum: "9223372036854775807".into(),
			cycle: false,
			cache: Some(Some("50".into())),
		});
		assert_eq!(
			script_object(&sequence, ScriptAction::Create, None).expect("sequence"),
			"CREATE SEQUENCE [sales].[InvoiceNumber]\n\tAS bigint\n\tSTART WITH 1000\n\tINCREMENT BY 1\n\
			 \tMINVALUE -9223372036854775808\n\tMAXVALUE 9223372036854775807\n\tNO CYCLE\n\tCACHE 50;\nGO\n"
		);
		let email = ScriptFacts::Type(TypeDefinition {
			schema: "dbo".into(),
			name: "Email".into(),
			base: Some("nvarchar(320)".into()),
			nullable: true,
			table: None,
			unsupported: None,
		});
		assert_eq!(
			script_object(&email, ScriptAction::Create, None).expect("type"),
			"CREATE TYPE [dbo].[Email] FROM nvarchar(320) NULL;\nGO\n"
		);
		let clr = ScriptFacts::Type(TypeDefinition {
			base: None,
			unsupported: Some("CLR types (they come from an assembly)".into()),
			..match email {
				ScriptFacts::Type(t) => t,
				_ => unreachable!(),
			}
		});
		assert_eq!(
			script_object(&clr, ScriptAction::Create, None).map_err(|e| e.to_string()),
			Err("SSMW can't script CLR types (they come from an assembly).".to_owned())
		);
		let role = RoleDefinition {
			name: "auditors".into(),
			owner: Some("dbo".into()),
			server: false,
			built_in: false,
		};
		assert!(
			both(&ScriptFacts::Role(role.clone()))
				.ends_with("DROP ROLE IF EXISTS [auditors];\nGO\nCREATE ROLE [auditors] AUTHORIZATION [dbo];\nGO\n")
		);
		let server = ScriptFacts::Role(RoleDefinition {
			server: true,
			owner: Some("sa".into()),
			..role.clone()
		});
		assert_eq!(
			script_object(&server, ScriptAction::DropAndCreate, None).expect("server role"),
			"IF EXISTS (SELECT 1 FROM sys.server_principals WHERE name = N'auditors' AND type = 'R')\n\
			 \tDROP SERVER ROLE [auditors];\nGO\nCREATE SERVER ROLE [auditors] AUTHORIZATION [sa];\nGO\n"
		);
		let fixed = ScriptFacts::Role(RoleDefinition { built_in: true, ..role });
		assert!(script_object(&fixed, ScriptAction::Create, None).is_err());
		// Values from the catalog are checked before they go into a script.
		assert!(number("1; DROP TABLE x").is_err());
		assert!(type_text("int; --").is_err());
	}
}
