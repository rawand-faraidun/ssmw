//! Dynamic data masking (`ALTER COLUMN … ADD MASKED`, `GRANT UNMASK`) and row-level security
//! (`CREATE` / `ALTER` / `DROP SECURITY POLICY`) for the Data Masking and Row-Level Security pages.

use std::fmt::Write as _;

use ssmw_domain::data_security::{MaskingChange, NewPredicate, PolicyChange, PredicateKind, UnmaskScope};
use ssmw_tsql::{QuoteError, quote_ident, quote_string};

fn two_part(schema: &str, name: &str) -> Result<String, QuoteError> {
	Ok(format!("{}.{}", quote_ident(schema)?, quote_ident(name)?))
}

/// `ON …` for `UNMASK` (nothing for the database).
fn unmask_on(scope: &UnmaskScope) -> Result<String, QuoteError> {
	Ok(match scope {
		UnmaskScope::Database => String::new(),
		UnmaskScope::Schema(s) => format!(" ON SCHEMA::{}", quote_ident(s)?),
		UnmaskScope::Table { schema, table } => format!(" ON {}", two_part(schema, table)?),
		UnmaskScope::Column { schema, table, column } => {
			format!(" ON {}({})", two_part(schema, table)?, quote_ident(column)?)
		}
	})
}

/// The Data Masking page's changes in one transaction (a changed mask is dropped and added again, so the column's
/// type, nullability and collation stay as they are). Empty when nothing changed. Check every function's
/// [`problems`](ssmw_domain::data_security::MaskFunction::problems) first.
pub fn masking_script(change: &MaskingChange) -> Result<String, QuoteError> {
	if change.masks.is_empty() && change.unmask.is_empty() {
		return Ok(String::new());
	}
	let mut out = String::from("SET XACT_ABORT ON;\nBEGIN TRANSACTION;\n");
	for m in &change.masks {
		let table = two_part(&m.schema, &m.table)?;
		let column = quote_ident(&m.column)?;
		if m.masked {
			let _ = writeln!(out, "ALTER TABLE {table} ALTER COLUMN {column} DROP MASKED;");
		}
		if let Some(f) = &m.function {
			let _ = writeln!(
				out,
				"ALTER TABLE {table} ALTER COLUMN {column} ADD MASKED WITH (FUNCTION = {});",
				quote_string(&f.expression())
			);
		}
	}
	for u in &change.unmask {
		let on = unmask_on(&u.scope)?;
		let who = quote_ident(&u.principal)?;
		if u.grant {
			let _ = writeln!(out, "GRANT UNMASK{on} TO {who};");
		} else {
			let cascade = if u.cascade { " CASCADE" } else { "" };
			let _ = writeln!(out, "REVOKE UNMASK{on} FROM {who}{cascade};");
		}
	}
	// The query window's session goes on as before.
	out.push_str("COMMIT;\nSET XACT_ABORT OFF;\n");
	Ok(out)
}

/// `FILTER PREDICATE [s].[f]([a], [b]) ON [s].[t]` (and a block predicate's operation).
fn predicate(kind: PredicateKind, p: &NewPredicate) -> Result<String, QuoteError> {
	let (word, op) = kind.keyword();
	let args = p
		.arguments
		.iter()
		.map(|a| quote_ident(a))
		.collect::<Result<Vec<_>, _>>()?
		.join(", ");
	let mut out = format!(
		"{word} PREDICATE {}({args}) ON {}",
		two_part(&p.function_schema, &p.function)?,
		two_part(&p.table_schema, &p.table)?
	);
	if let Some(op) = op {
		let _ = write!(out, " {op}");
	}
	Ok(out)
}

/// A Row-Level Security page change. Call [`PolicyChange::problems`] first.
pub fn policy_script(change: &PolicyChange) -> Result<String, QuoteError> {
	Ok(match change {
		PolicyChange::Create {
			schema,
			name,
			predicates,
			enabled,
			schema_binding,
		} => {
			let adds = predicates
				.iter()
				.map(|(kind, p)| predicate(*kind, p).map(|text| format!("\tADD {text}")))
				.collect::<Result<Vec<_>, _>>()?
				.join(",\n");
			format!(
				"CREATE SECURITY POLICY {}\n{adds}\nWITH (STATE = {}, SCHEMABINDING = {});\n",
				two_part(schema, name)?,
				if *enabled { "ON" } else { "OFF" },
				if *schema_binding { "ON" } else { "OFF" }
			)
		}
		PolicyChange::State { schema, name, enabled } => format!(
			"ALTER SECURITY POLICY {} WITH (STATE = {});\n",
			two_part(schema, name)?,
			if *enabled { "ON" } else { "OFF" }
		),
		PolicyChange::AddPredicate {
			schema,
			name,
			kind,
			predicate: p,
		} => format!(
			"ALTER SECURITY POLICY {} ADD {};\n",
			two_part(schema, name)?,
			predicate(*kind, p)?
		),
		PolicyChange::DropPredicate {
			schema,
			name,
			kind,
			table_schema,
			table,
		} => {
			let (word, op) = kind.keyword();
			let mut out = format!(
				"ALTER SECURITY POLICY {} DROP {word} PREDICATE ON {}",
				two_part(schema, name)?,
				two_part(table_schema, table)?
			);
			if let Some(op) = op {
				let _ = write!(out, " {op}");
			}
			out.push_str(";\n");
			out
		}
		PolicyChange::Drop { schema, name } => format!("DROP SECURITY POLICY {};\n", two_part(schema, name)?),
	})
}

#[cfg(test)]
mod tests {
	use ssmw_domain::data_security::{BlockOperation, MaskChange, MaskFunction, UnmaskChange};

	use super::*;

	#[test]
	fn masks_and_unmask_script_in_one_transaction() {
		let change = MaskingChange {
			database: "d".into(),
			masks: vec![
				MaskChange {
					schema: "dbo".into(),
					table: "Peo]ple".into(),
					column: "Phone".into(),
					function: Some(MaskFunction::Partial {
						prefix: 1,
						padding: "ﾘﾘ".into(),
						suffix: 2,
					}),
					masked: true,
				},
				MaskChange {
					schema: "dbo".into(),
					table: "Peo]ple".into(),
					column: "Email".into(),
					function: None,
					masked: true,
				},
			],
			unmask: vec![
				UnmaskChange {
					principal: "app".into(),
					scope: UnmaskScope::Column {
						schema: "dbo".into(),
						table: "Peo]ple".into(),
						column: "Email".into(),
					},
					grant: true,
					cascade: false,
				},
				UnmaskChange {
					principal: "app".into(),
					scope: UnmaskScope::Database,
					grant: false,
					cascade: true,
				},
			],
		};
		assert_eq!(
			masking_script(&change).expect("script"),
			"SET XACT_ABORT ON;\nBEGIN TRANSACTION;\nALTER TABLE [dbo].[Peo]]ple] ALTER COLUMN [Phone] DROP MASKED;\nALTER \
			 TABLE [dbo].[Peo]]ple] ALTER COLUMN [Phone] ADD MASKED WITH (FUNCTION = N'partial(1, \"ﾘﾘ\", 2)');\nALTER \
			 TABLE [dbo].[Peo]]ple] ALTER COLUMN [Email] DROP MASKED;\nGRANT UNMASK ON [dbo].[Peo]]ple]([Email]) TO \
			 [app];\nREVOKE UNMASK FROM [app] CASCADE;\nCOMMIT;\nSET XACT_ABORT OFF;\n"
		);
		assert_eq!(masking_script(&MaskingChange::default()).expect("nothing"), "");
	}

	#[test]
	fn policies_script_like_their_statements() {
		let p = NewPredicate {
			function_schema: "rls".into(),
			function: "fn_tenant".into(),
			arguments: vec!["TenantId".into()],
			table_schema: "dbo".into(),
			table: "Sales".into(),
		};
		let create = PolicyChange::Create {
			schema: "rls".into(),
			name: "tenant".into(),
			predicates: vec![
				(PredicateKind::Filter, p.clone()),
				(PredicateKind::Block(Some(BlockOperation::AfterInsert)), p.clone()),
			],
			enabled: true,
			schema_binding: true,
		};
		assert_eq!(
			policy_script(&create).expect("create"),
			"CREATE SECURITY POLICY [rls].[tenant]\n\tADD FILTER PREDICATE [rls].[fn_tenant]([TenantId]) ON [dbo].[Sales],\n\tADD \
			 BLOCK PREDICATE [rls].[fn_tenant]([TenantId]) ON [dbo].[Sales] AFTER INSERT\nWITH (STATE = ON, SCHEMABINDING = \
			 ON);\n"
		);
		let drop = PolicyChange::DropPredicate {
			schema: "rls".into(),
			name: "tenant".into(),
			kind: PredicateKind::Block(Some(BlockOperation::AfterInsert)),
			table_schema: "dbo".into(),
			table: "Sales".into(),
		};
		assert_eq!(
			policy_script(&drop).expect("drop"),
			"ALTER SECURITY POLICY [rls].[tenant] DROP BLOCK PREDICATE ON [dbo].[Sales] AFTER INSERT;\n"
		);
	}
}
