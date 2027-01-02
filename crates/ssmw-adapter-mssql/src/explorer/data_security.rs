//! The Data Masking and Row-Level Security pages' data: masked columns, the columns a mask can go on, `UNMASK`
//! grants; security policies, their predicates, and the functions and tables a predicate can use.

use ssmw_application::Result;
use ssmw_application::ports::{Rows, SqlSession};
use ssmw_domain::data_security::{
	BlockOperation, ColumnKind, MaskableColumn, MaskedColumn, MaskingForm, PolicyForm, PolicyPredicate, PolicyTable,
	PredicateFunction, PredicateKind, SecurityPolicy, UnmaskGrant, UnmaskScope,
};

use super::{Plan, Row, read_in_database};

/// Columns and table columns listed (the queries stop there too).
const MAX_LISTED: usize = 5_000;

fn rows(sets: &[Rows], i: usize) -> impl Iterator<Item = Row<'_>> {
	sets
		.get(i)
		.into_iter()
		.flat_map(|rows| rows.rows.iter().map(move |r| Row(rows, r)))
}

fn text(r: Row<'_>, name: &str) -> String {
	r.text(name).unwrap_or_default()
}

pub(super) async fn masking_form(session: &mut dyn SqlSession, database: &str) -> Result<MaskingForm> {
	let plan = Plan {
		sql: include_str!("../../sql/security/masking_form.sql"),
		declare: "",
		params: Vec::new(),
	};
	let sets = read_in_database(session, database, &plan, MAX_LISTED).await?;
	let masked = rows(&sets, 0)
		.map(|r| MaskedColumn {
			schema: text(r, "schema"),
			table: text(r, "table"),
			column: text(r, "column"),
			type_name: text(r, "type"),
			function: text(r, "function"),
			kind: ColumnKind::from_keyword(&text(r, "kind")),
		})
		.collect();
	let columns = rows(&sets, 1)
		.map(|r| MaskableColumn {
			schema: text(r, "schema"),
			table: text(r, "table"),
			column: text(r, "column"),
			type_name: text(r, "type"),
			kind: ColumnKind::from_keyword(&text(r, "kind")),
		})
		.collect();
	let grants = rows(&sets, 2)
		.filter_map(|r| {
			let scope = match text(r, "class").as_str() {
				"DATABASE" => UnmaskScope::Database,
				"SCHEMA" => UnmaskScope::Schema(r.text("schema")?),
				_ => match r.text("column") {
					Some(column) => UnmaskScope::Column {
						schema: r.text("schema")?,
						table: r.text("table")?,
						column,
					},
					None => UnmaskScope::Table {
						schema: r.text("schema")?,
						table: r.text("table")?,
					},
				},
			};
			Some(UnmaskGrant {
				principal: r.text("principal")?,
				scope,
				denied: text(r, "state") == "DENY",
				grantable: text(r, "state") == "GRANT_WITH_GRANT_OPTION",
			})
		})
		.collect();
	Ok(MaskingForm {
		masked,
		columns,
		grants,
		principals: rows(&sets, 3).filter_map(|r| r.text("name")).collect(),
		granular: rows(&sets, 4).next().is_some_and(|r| r.flag("granular")),
	})
}

pub(super) async fn policy_form(session: &mut dyn SqlSession, database: &str) -> Result<PolicyForm> {
	let plan = Plan {
		sql: include_str!("../../sql/security/policies_form.sql"),
		declare: "",
		params: Vec::new(),
	};
	let sets = read_in_database(session, database, &plan, MAX_LISTED).await?;
	let mut policies: Vec<SecurityPolicy> = rows(&sets, 0)
		.map(|r| SecurityPolicy {
			schema: text(r, "schema"),
			name: text(r, "name"),
			enabled: r.flag("enabled"),
			schema_bound: r.flag("schema_bound"),
			predicates: Vec::new(),
		})
		.collect();
	for r in rows(&sets, 1) {
		let kind = if text(r, "kind") == "FILTER" {
			PredicateKind::Filter
		} else {
			PredicateKind::Block(r.text("operation").and_then(|o| BlockOperation::from_keyword(&o)))
		};
		let (schema, name) = (text(r, "policy_schema"), text(r, "policy"));
		if let Some(policy) = policies.iter_mut().find(|p| p.schema == schema && p.name == name) {
			policy.predicates.push(PolicyPredicate {
				kind,
				table_schema: text(r, "table_schema"),
				table: text(r, "table"),
				definition: text(r, "definition"),
			});
		}
	}
	let mut functions: Vec<PredicateFunction> = Vec::new();
	for r in rows(&sets, 2) {
		let (schema, name) = (text(r, "schema"), text(r, "name"));
		if !functions.last().is_some_and(|f| f.schema == schema && f.name == name) {
			functions.push(PredicateFunction {
				schema_bound: r.flag("schema_bound"),
				schema,
				name,
				parameters: Vec::new(),
			});
		}
		if let (Some(parameter), Some(last)) = (r.text("parameter"), functions.last_mut()) {
			last.parameters.push((parameter, text(r, "type")));
		}
	}
	let mut tables: Vec<PolicyTable> = Vec::new();
	for r in rows(&sets, 3) {
		let (schema, name) = (text(r, "schema"), text(r, "table"));
		if !tables.last().is_some_and(|t| t.schema == schema && t.name == name) {
			tables.push(PolicyTable {
				schema,
				name,
				columns: Vec::new(),
			});
		}
		if let Some(last) = tables.last_mut() {
			last.columns.push((text(r, "column"), text(r, "type")));
		}
	}
	Ok(PolicyForm {
		policies,
		functions,
		tables,
		schemas: rows(&sets, 4).filter_map(|r| r.text("name")).collect(),
	})
}
