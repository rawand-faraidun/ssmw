//! Script As CREATE / ALTER / DROP for views, procedures, functions and triggers.

use std::fmt::Write as _;

use ssmw_domain::metadata::ModuleDefinition;
use ssmw_tsql::{QuoteError, TokenKind, quote_ident, tokenize};

/// What kind of module (for `DROP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleKind {
	View,
	Procedure,
	Function,
	/// A DML trigger, named in its table's schema.
	Trigger,
	/// A `ON DATABASE` DDL trigger (no schema).
	DatabaseTrigger,
}

/// Which script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptAs {
	Create,
	Alter,
	Drop,
}

/// Why a module can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScriptError {
	#[error("the definition is encrypted or you lack VIEW DEFINITION on it")]
	NoDefinition,
	#[error("it is a CLR module: its code is in an assembly, there is no T-SQL to script")]
	Clr,
	#[error("the definition doesn't start with CREATE")]
	NotCreate,
	#[error(transparent)]
	Name(#[from] QuoteError),
}

/// The definition with its leading `CREATE` (or `CREATE OR ALTER`) turned into `ALTER`; comments before it stay.
pub fn to_alter(definition: &str) -> Option<String> {
	let words: Vec<_> = tokenize(definition).filter(|t| !t.kind.is_trivia()).take(3).collect();
	let first = words
		.first()
		.filter(|t| t.kind == TokenKind::Word && t.text(definition).eq_ignore_ascii_case("CREATE"))?;
	let is = |i: usize, w: &str| words.get(i).is_some_and(|t| t.text(definition).eq_ignore_ascii_case(w));
	let end = if is(1, "OR") && is(2, "ALTER") {
		words[2].span.end
	} else {
		first.span.end
	};
	Some(format!(
		"{}ALTER{}",
		&definition[..first.span.start],
		&definition[end..]
	))
}

/// The definition with the object name in its header replaced by `current` (after `sp_rename` the stored text
/// still has the old name). Leaves it unchanged when the header can't be read.
pub fn with_current_name(definition: &str, current: &str) -> String {
	let tokens: Vec<_> = tokenize(definition).filter(|t| !t.kind.is_trivia()).collect();
	let is = |i: usize, words: &[&str]| {
		tokens
			.get(i)
			.is_some_and(|t| t.kind == TokenKind::Word && words.iter().any(|w| t.text(definition).eq_ignore_ascii_case(w)))
	};
	if !is(0, &["CREATE", "ALTER"]) {
		return definition.to_owned();
	}
	let mut i = 1;
	if is(1, &["OR"]) && is(2, &["ALTER"]) {
		i = 3;
	}
	if !is(i, &["PROC", "PROCEDURE", "VIEW", "FUNCTION", "TRIGGER"]) {
		return definition.to_owned();
	}
	i += 1;
	// The name: parts separated by dots.
	let start = i;
	while tokens
		.get(i)
		.is_some_and(|t| matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent { terminated: true }))
	{
		i += 1;
		if tokens.get(i).is_some_and(|t| t.text(definition) == ".") {
			i += 1;
		} else {
			break;
		}
	}
	if i == start {
		return definition.to_owned();
	}
	let (from, to) = (tokens[start].span.start, tokens[i - 1].span.end);
	format!("{}{current}{}", &definition[..from], &definition[to..])
}

fn name(kind: ModuleKind, schema: &str, name: &str) -> Result<String, QuoteError> {
	Ok(match kind {
		ModuleKind::DatabaseTrigger => quote_ident(name)?,
		_ => format!("{}.{}", quote_ident(schema)?, quote_ident(name)?),
	})
}

/// A script like SSMS's Script As: `USE`, the `SET` options the module was created with, then the statement.
pub fn script_module(
	how: ScriptAs,
	kind: ModuleKind,
	database: &str,
	schema: &str,
	object: &str,
	stored: Option<&ModuleDefinition>,
) -> Result<String, ScriptError> {
	let mut out = format!("USE {};\nGO\n", quote_ident(database)?);
	let target = name(kind, schema, object)?;
	if how == ScriptAs::Drop {
		let (what, on) = match kind {
			ModuleKind::View => ("VIEW", ""),
			ModuleKind::Procedure => ("PROCEDURE", ""),
			ModuleKind::Function => ("FUNCTION", ""),
			ModuleKind::Trigger => ("TRIGGER", ""),
			ModuleKind::DatabaseTrigger => ("TRIGGER", " ON DATABASE"),
		};
		let _ = writeln!(out, "DROP {what} IF EXISTS {target}{on};\nGO");
		return Ok(out);
	}
	let stored = stored.ok_or(ScriptError::NoDefinition)?;
	if stored.clr {
		return Err(ScriptError::Clr);
	}
	let definition = with_current_name(stored.definition.as_deref().ok_or(ScriptError::NoDefinition)?, &target);
	let body = match how {
		ScriptAs::Alter => to_alter(&definition).ok_or(ScriptError::NotCreate)?,
		_ => definition,
	};
	let on_off = |b: bool| if b { "ON" } else { "OFF" };
	let _ = writeln!(
		out,
		"SET ANSI_NULLS {};\nGO\nSET QUOTED_IDENTIFIER {};\nGO\n{}\nGO",
		on_off(stored.ansi_nulls),
		on_off(stored.quoted_identifier),
		body.trim_end()
	);
	// A disabled trigger is created enabled: turn it off again, like SSMS's script.
	if stored.disabled {
		match (kind, &stored.parent) {
			(ModuleKind::DatabaseTrigger, _) => {
				let _ = writeln!(out, "DISABLE TRIGGER {target} ON DATABASE;\nGO");
			}
			(ModuleKind::Trigger, Some((parent_schema, parent))) => {
				let _ = writeln!(
					out,
					"ALTER TABLE {}.{} DISABLE TRIGGER {};\nGO",
					quote_ident(parent_schema)?,
					quote_ident(parent)?,
					quote_ident(object)?
				);
			}
			_ => {}
		}
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn stored(text: &str) -> ModuleDefinition {
		ModuleDefinition {
			definition: Some(text.to_owned()),
			ansi_nulls: true,
			quoted_identifier: false,
			clr: false,
			disabled: false,
			parent: None,
		}
	}

	#[test]
	fn create_keeps_the_definition_and_its_set_options() {
		let def = stored("CREATE VIEW sales.v AS SELECT 1 AS x\n");
		assert_eq!(
			script_module(ScriptAs::Create, ModuleKind::View, "Shop", "sales", "v", Some(&def)).expect("script"),
			"USE [Shop];\nGO\nSET ANSI_NULLS ON;\nGO\nSET QUOTED_IDENTIFIER OFF;\nGO\nCREATE VIEW [sales].[v] AS SELECT 1 AS x\nGO\n"
		);
	}

	#[test]
	fn alter_rewrites_only_the_leading_create() {
		assert_eq!(
			to_alter("-- CREATE here is a comment\ncreate procedure dbo.p AS SELECT 'CREATE'").as_deref(),
			Some("-- CREATE here is a comment\nALTER procedure dbo.p AS SELECT 'CREATE'")
		);
		assert_eq!(
			to_alter("CREATE OR ALTER VIEW v AS SELECT 1").as_deref(),
			Some("ALTER VIEW v AS SELECT 1")
		);
		assert_eq!(to_alter("SELECT 1"), None);
	}

	#[test]
	fn renamed_modules_get_their_current_name() {
		assert_eq!(
			with_current_name(
				"/* c */ CREATE OR ALTER PROC dbo . old_name @x int AS SELECT 1",
				"[dbo].[new_name]"
			),
			"/* c */ CREATE OR ALTER PROC [dbo].[new_name] @x int AS SELECT 1"
		);
		assert_eq!(
			with_current_name("create trigger [t1] on dbo.t after insert as select 1", "[sales].[t2]"),
			"create trigger [sales].[t2] on dbo.t after insert as select 1"
		);
		assert_eq!(with_current_name("SELECT 1", "[x]"), "SELECT 1");
	}

	#[test]
	fn disabled_triggers_stay_disabled_and_clr_is_explained() {
		let trigger = ModuleDefinition {
			disabled: true,
			parent: Some(("sales".into(), "Customer".into())),
			..stored("CREATE TRIGGER sales.trg ON sales.Customer AFTER INSERT AS SELECT 1")
		};
		let script = script_module(
			ScriptAs::Create,
			ModuleKind::Trigger,
			"Shop",
			"sales",
			"trg",
			Some(&trigger),
		)
		.expect("script");
		assert!(
			script.ends_with("ALTER TABLE [sales].[Customer] DISABLE TRIGGER [trg];\nGO\n"),
			"{script}"
		);
		let ddl = ModuleDefinition {
			disabled: true,
			..stored("CREATE TRIGGER ddl_log ON DATABASE FOR CREATE_TABLE AS SELECT 1")
		};
		let script = script_module(
			ScriptAs::Create,
			ModuleKind::DatabaseTrigger,
			"Shop",
			"",
			"ddl_log",
			Some(&ddl),
		)
		.expect("script");
		assert!(script.contains("CREATE TRIGGER [ddl_log] ON DATABASE"));
		assert!(script.ends_with("DISABLE TRIGGER [ddl_log] ON DATABASE;\nGO\n"));
		let clr = ModuleDefinition {
			clr: true,
			definition: None,
			..stored("")
		};
		assert_eq!(
			script_module(ScriptAs::Create, ModuleKind::Procedure, "Shop", "dbo", "p", Some(&clr)),
			Err(ScriptError::Clr)
		);
	}

	#[test]
	fn drop_and_missing_definitions() {
		assert_eq!(
			script_module(ScriptAs::Drop, ModuleKind::DatabaseTrigger, "Shop", "", "ddl_log", None).expect("drop"),
			"USE [Shop];\nGO\nDROP TRIGGER IF EXISTS [ddl_log] ON DATABASE;\nGO\n"
		);
		assert!(
			script_module(ScriptAs::Drop, ModuleKind::Procedure, "Shop", "dbo", "p", None)
				.expect("drop")
				.contains("DROP PROCEDURE IF EXISTS [dbo].[p];")
		);
		let encrypted = ModuleDefinition {
			definition: None,
			..stored("")
		};
		assert_eq!(
			script_module(
				ScriptAs::Alter,
				ModuleKind::Procedure,
				"Shop",
				"dbo",
				"p",
				Some(&encrypted)
			),
			Err(ScriptError::NoDefinition)
		);
	}
}
