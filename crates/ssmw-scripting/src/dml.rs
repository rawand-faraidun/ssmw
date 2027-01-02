//! Script As INSERT / UPDATE / DELETE for tables and views and Script As EXECUTE for procedures: statements to fill
//! in, values as template parameters (`<name, type,>`) like SSMS's.

use std::fmt::Write as _;

use ssmw_domain::metadata::{ColumnsDefinition, ProcedureDefinition, ScriptAction};
use ssmw_tsql::quote_ident;

use crate::principal::ObjectScriptError;

/// A template parameter's name for a column: what a name can't hold becomes `_`, it starts with a letter or `_`, and
/// names that would be the same (any case) get a number.
fn placeholder_name(column: &str, taken: &mut Vec<String>) -> String {
	let mut name = column
		.trim()
		.chars()
		.take(120)
		.map(|c| {
			if matches!(c, '<' | '>' | ',' | '\'' | '"' | '=' | ';' | '(' | ')') || c.is_control() {
				'_'
			} else {
				c
			}
		})
		.collect::<String>();
	if !name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '@') {
		name.insert(0, '_');
	}
	let base = name.clone();
	let mut n = 1;
	while taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
		n += 1;
		name = format!("{base}_{n}");
	}
	taken.push(name.clone());
	name
}

/// `<name, type,>`.
fn placeholder(name: &str, type_sql: &str) -> String {
	format!(
		"<{name}, {},>",
		type_sql.replace(['<', '>'], "_").replace(char::is_control, " ")
	)
}

const SEARCH: &str = "<Search Conditions,,>";

/// INSERT, UPDATE or DELETE for a table or view.
pub(crate) fn rows(t: &ColumnsDefinition, action: ScriptAction) -> Result<String, ObjectScriptError> {
	let target = format!("{}.{}", quote_ident(&t.schema)?, quote_ident(&t.name)?);
	if t.append_only && matches!(action, ScriptAction::Update | ScriptAction::Delete) {
		return Err(ObjectScriptError::Unsupported(format!(
			"UPDATE or DELETE for {}: it is an append-only ledger table",
			t.name
		)));
	}
	// A graph edge's `$from_id` / `$to_id` are set when the row is added, and can't be quoted.
	let writable = t
		.columns
		.iter()
		.filter(|c| c.writable && (!c.pseudo || action == ScriptAction::Insert))
		.collect::<Vec<_>>();
	let names = writable
		.iter()
		.map(|c| match c.name.as_str() {
			"$from_id" | "$to_id" if c.pseudo => Ok(c.name.clone()),
			name => quote_ident(name),
		})
		.collect::<Result<Vec<_>, _>>()?;
	let mut taken = Vec::new();
	let values = writable
		.iter()
		.map(|c| placeholder(&placeholder_name(&c.name, &mut taken), &c.type_sql))
		.collect::<Vec<_>>();
	Ok(match action {
		ScriptAction::Insert if names.is_empty() => format!("INSERT INTO {target}\nDEFAULT VALUES;"),
		ScriptAction::Insert => format!(
			"INSERT INTO {target} (\n\t{}\n)\nVALUES (\n\t{}\n);",
			names.join(",\n\t"),
			values.join(",\n\t")
		),
		ScriptAction::Update if names.is_empty() => {
			return Err(ObjectScriptError::Unsupported(format!(
				"UPDATE for {}: it has no column to set",
				t.name
			)));
		}
		ScriptAction::Update => format!(
			"UPDATE {target}\nSET {}\nWHERE {SEARCH};",
			names
				.iter()
				.zip(values)
				.map(|(n, v)| format!("{n} = {v}"))
				.collect::<Vec<_>>()
				.join(",\n\t")
		),
		ScriptAction::Delete => format!("DELETE FROM {target}\nWHERE {SEARCH};"),
		_ => return Err(ObjectScriptError::Unsupported("this script for a table or view".into())),
	})
}

/// A parameter's name as a declaration can take it: `@` and regular identifier characters.
fn parameter_name(name: &str) -> Result<&str, ObjectScriptError> {
	let rest = name.strip_prefix('@').unwrap_or_default();
	if !rest.is_empty()
		&& rest
			.chars()
			.all(|c| c.is_alphanumeric() || matches!(c, '_' | '@' | '#' | '$'))
	{
		Ok(name)
	} else {
		Err(ObjectScriptError::Unsupported(format!("the parameter {name}")))
	}
}

/// EXECUTE for a procedure: a variable per parameter, then the call with the return value.
pub(crate) fn execute(p: &ProcedureDefinition) -> Result<String, ObjectScriptError> {
	let target = format!("{}.{}", quote_ident(&p.schema)?, quote_ident(&p.name)?);
	let mut result = "@ReturnValue".to_owned();
	while p.parameters.iter().any(|x| x.name.eq_ignore_ascii_case(&result)) {
		result.push('_');
	}
	let mut out = format!("DECLARE {result} int;\n");
	for x in &p.parameters {
		let _ = writeln!(
			out,
			"DECLARE {} {}{};",
			parameter_name(&x.name)?,
			crate::object::type_text(&x.type_sql)?,
			// The call below passes it: without a value it would get NULL instead.
			x.default_sql.as_ref().map(|d| format!(" = {d}")).unwrap_or_default()
		);
	}
	if p.parameters.iter().any(|x| !x.table_type) {
		out.push_str("\n-- Set the parameters' values here.\n");
	}
	let _ = write!(out, "\nEXECUTE {result} = {target}");
	for (i, x) in p.parameters.iter().enumerate() {
		let _ = write!(
			out,
			"{}{} = {}{}",
			if i == 0 { "\n\t" } else { ",\n\t" },
			x.name,
			x.name,
			if x.output { " OUTPUT" } else { "" }
		);
	}
	out.push(';');
	Ok(out)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::{ProcedureParameter, ScriptColumn};

	use super::*;

	fn customer() -> ColumnsDefinition {
		let column = |name: &str, type_sql: &str, writable| ScriptColumn {
			name: name.into(),
			type_sql: type_sql.into(),
			writable,
			pseudo: false,
		};
		ColumnsDefinition {
			schema: "dbo".into(),
			name: "Customer".into(),
			append_only: false,
			columns: vec![
				column("Id", "int", false),
				column("Name", "nvarchar(100)", true),
				column("Price, <net>", "decimal(10, 2)", true),
			],
		}
	}

	#[test]
	fn insert_update_and_delete_leave_values_to_fill_in() {
		assert_eq!(
			rows(&customer(), ScriptAction::Insert).expect("insert"),
			"INSERT INTO [dbo].[Customer] (\n\t[Name],\n\t[Price, <net>]\n)\nVALUES (\n\t<Name, nvarchar(100),>,\n\
			 \t<Price_ _net_, decimal(10, 2),>\n);"
		);
		assert_eq!(
			rows(&customer(), ScriptAction::Update).expect("update"),
			"UPDATE [dbo].[Customer]\nSET [Name] = <Name, nvarchar(100),>,\n\t[Price, <net>] = <Price_ _net_, decimal(10, 2),>\n\
			 WHERE <Search Conditions,,>;"
		);
		assert_eq!(
			rows(&customer(), ScriptAction::Delete).expect("delete"),
			"DELETE FROM [dbo].[Customer]\nWHERE <Search Conditions,,>;"
		);
		let identity_only = ColumnsDefinition {
			columns: customer().columns.into_iter().take(1).collect(),
			..customer()
		};
		assert_eq!(
			rows(&identity_only, ScriptAction::Insert).expect("insert"),
			"INSERT INTO [dbo].[Customer]\nDEFAULT VALUES;"
		);
		assert!(rows(&identity_only, ScriptAction::Update).is_err());
		// Every value is a placeholder Specify Values finds, one per column, even for awkward names.
		let awkward = ColumnsDefinition {
			columns: ["O'Brien", "name", "Name", "1st (x)", "a=b;c"]
				.into_iter()
				.map(|n| ScriptColumn {
					name: n.into(),
					type_sql: "int".into(),
					writable: true,
					pseudo: false,
				})
				.collect(),
			..customer()
		};
		let insert = rows(&awkward, ScriptAction::Insert).expect("insert");
		let names = ssmw_tsql::template::template_parameters(&insert)
			.into_iter()
			.map(|p| p.name)
			.collect::<Vec<_>>();
		assert_eq!(names, ["O_Brien", "name", "Name_2", "_1st _x_", "a_b_c"], "{insert}");
		let edge = ColumnsDefinition {
			columns: vec![ScriptColumn {
				name: "$from_id".into(),
				type_sql: "nvarchar(1000)".into(),
				writable: true,
				pseudo: true,
			}],
			..customer()
		};
		assert!(
			rows(&edge, ScriptAction::Insert)
				.expect("edge")
				.contains("(\n\t$from_id\n)")
		);
		assert!(rows(&edge, ScriptAction::Update).is_err());
		let ledger = ColumnsDefinition {
			append_only: true,
			..customer()
		};
		assert!(rows(&ledger, ScriptAction::Delete).is_err() && rows(&ledger, ScriptAction::Insert).is_ok());
		assert!(rows(&customer(), ScriptAction::Create).is_err());
	}

	#[test]
	fn execute_declares_a_variable_per_parameter() {
		let parameter = |name: &str, type_sql: &str, output, table_type| ProcedureParameter {
			name: name.into(),
			type_sql: type_sql.into(),
			output,
			table_type,
			default_sql: output.then(|| "-1".to_owned()),
		};
		let p = ProcedureDefinition {
			schema: "sales".into(),
			name: "Place Order".into(),
			parameters: vec![
				parameter("@ReturnValue", "int", false, false),
				parameter("@Lines", "[sales].[OrderLines]", false, true),
				parameter("@OrderId", "bigint", true, false),
			],
		};
		assert_eq!(
			execute(&p).expect("execute"),
			"DECLARE @ReturnValue_ int;\nDECLARE @ReturnValue int;\nDECLARE @Lines [sales].[OrderLines];\n\
			 DECLARE @OrderId bigint = -1;\n\n-- Set the parameters' values here.\n\n\
			 EXECUTE @ReturnValue_ = [sales].[Place Order]\n\t@ReturnValue = @ReturnValue,\n\t@Lines = @Lines,\n\
			 \t@OrderId = @OrderId OUTPUT;"
		);
		let bad = ProcedureDefinition {
			parameters: vec![parameter("@x; DROP TABLE t", "int", false, false)],
			..p
		};
		assert!(execute(&bad).is_err());
		let none = ProcedureDefinition {
			parameters: Vec::new(),
			..bad
		};
		assert_eq!(
			execute(&none).expect("no parameters"),
			"DECLARE @ReturnValue int;\n\nEXECUTE @ReturnValue = [sales].[Place Order];"
		);
	}
}
