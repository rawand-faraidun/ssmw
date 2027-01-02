//! SQL Server showplan XML (`SET SHOWPLAN_XML` / `SET STATISTICS XML`, `.sqlplan` files) → an execution plan model:
//! statements, each with its tree of operators (estimated and, for actual plans, run-time counters), warnings and
//! missing index suggestions. The server parses; the browser only receives the model.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

/// Why a plan couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
	#[error("not a showplan: {0}")]
	Xml(String),
	#[error("not a showplan (no ShowPlanXML element)")]
	NotAPlan,
}

pub use ssmw_domain::plan::{MissingIndex, Operator, Plan, Statement};

fn attributes(e: &BytesStart<'_>) -> Vec<(String, String)> {
	e.attributes()
		.filter_map(Result::ok)
		.map(|a| {
			let key = a.key.as_ref().to_owned();
			let value = a
				.normalized_value(XmlVersion::Implicit1_0)
				.map_or_else(|_| a.value.clone().into_owned(), std::borrow::Cow::into_owned);
			(key, value)
		})
		.collect()
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
	attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn number(attrs: &[(String, String)], name: &str) -> f64 {
	attr(attrs, name).and_then(|v| v.parse().ok()).unwrap_or(0.0)
}

/// A readable warning from an element inside `<Warnings>` (and its attributes).
fn warning_text(name: &str, attrs: &[(String, String)]) -> String {
	match name {
		"PlanAffectingConvert" => format!(
			"Type conversion may affect {}: {}",
			attr(attrs, "ConvertIssue").unwrap_or("the plan").to_lowercase(),
			attr(attrs, "Expression").unwrap_or_default()
		),
		"SpillToTempDb" => format!("Spilled to tempdb (level {})", attr(attrs, "SpillLevel").unwrap_or("?")),
		"ColumnsWithNoStatistics" => "Columns with no statistics".to_owned(),
		"NoJoinPredicate" => "No join predicate".to_owned(),
		"MemoryGrantWarning" => format!(
			"Memory grant: {}",
			attr(attrs, "GrantWarningKind").unwrap_or("excessive or insufficient")
		),
		"UnmatchedIndexes" => "Unmatched filtered indexes".to_owned(),
		"HashSpillDetails" | "SortSpillDetails" | "ExchangeSpillDetails" => format!("{name}: spilled to tempdb"),
		_ => name.to_owned(),
	}
}

/// What is being built while walking the XML.
#[derive(Default)]
struct Walk {
	plan: Plan,
	statement: Option<Statement>,
	operators: Vec<Operator>,
	in_warnings: usize,
	missing: Option<MissingIndex>,
	column_group: Option<String>,
}

impl Walk {
	fn warning(&mut self, text: String) {
		if let Some(op) = self.operators.last_mut() {
			op.warnings.push(text);
		} else if let Some(st) = &mut self.statement {
			st.warnings.push(text);
		}
	}

	fn start(&mut self, name: &str, e: &BytesStart<'_>) {
		let attrs = attributes(e);
		if self.in_warnings > 0 {
			self.warning(warning_text(name, &attrs));
			return;
		}
		match name {
			n if n.starts_with("Stmt") && attr(&attrs, "StatementText").is_some() || n == "StmtSimple" => {
				self.finish_statement();
				self.statement = Some(Statement {
					text: attr(&attrs, "StatementText").unwrap_or_default().trim().to_owned(),
					kind: attr(&attrs, "StatementType").unwrap_or_default().to_owned(),
					cost: number(&attrs, "StatementSubTreeCost"),
					estimated_rows: number(&attrs, "StatementEstRows"),
					warnings: Vec::new(),
					missing_indexes: Vec::new(),
					properties: attrs,
					root: None,
				});
			}
			"QueryPlan" => {
				if let Some(st) = &mut self.statement {
					st.properties.extend(attrs);
				}
			}
			"RelOp" => self.operators.push(Operator {
				node_id: attr(&attrs, "NodeId").and_then(|v| v.parse().ok()).unwrap_or(0),
				physical: attr(&attrs, "PhysicalOp").unwrap_or_default().to_owned(),
				logical: attr(&attrs, "LogicalOp").unwrap_or_default().to_owned(),
				estimated_rows: number(&attrs, "EstimateRows"),
				subtree_cost: number(&attrs, "EstimatedTotalSubtreeCost"),
				own_cost: 0.0,
				parallel: attr(&attrs, "Parallel").is_some_and(|v| v == "1" || v == "true"),
				actual_rows: None,
				actual_executions: None,
				object: None,
				warnings: Vec::new(),
				properties: attrs,
				children: Vec::new(),
			}),
			"RunTimeCountersPerThread" => {
				self.plan.actual = true;
				if let Some(op) = self.operators.last_mut() {
					let n = |k: &str| attr(&attrs, k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
					op.actual_rows = Some(op.actual_rows.unwrap_or(0) + n("ActualRows"));
					op.actual_executions = Some(op.actual_executions.unwrap_or(0) + n("ActualExecutions"));
				}
			}
			"Object" => {
				if let Some(op) = self.operators.last_mut()
					&& op.object.is_none()
				{
					let parts: Vec<&str> = ["Database", "Schema", "Table", "Index"]
						.iter()
						.filter_map(|k| attr(&attrs, k))
						.collect();
					if !parts.is_empty() {
						op.object = Some(parts.join("."));
					}
				}
			}
			"Warnings" => {
				self.in_warnings += 1;
				// Some warnings are attributes of <Warnings> itself.
				for (k, v) in &attrs {
					if v == "1" || v == "true" {
						self.warning(warning_text(k, &[]));
					}
				}
			}
			"MissingIndexGroup" => {
				self.missing = Some(MissingIndex {
					impact: number(&attrs, "Impact"),
					database: String::new(),
					schema: String::new(),
					table: String::new(),
					equality: Vec::new(),
					inequality: Vec::new(),
					include: Vec::new(),
				});
			}
			"MissingIndex" => {
				if let Some(m) = &mut self.missing {
					attr(&attrs, "Database").unwrap_or_default().clone_into(&mut m.database);
					attr(&attrs, "Schema").unwrap_or_default().clone_into(&mut m.schema);
					attr(&attrs, "Table").unwrap_or_default().clone_into(&mut m.table);
				}
			}
			"ColumnGroup" => self.column_group = attr(&attrs, "Usage").map(str::to_owned),
			"Column" => {
				if let (Some(m), Some(usage), Some(col)) = (&mut self.missing, &self.column_group, attr(&attrs, "Name")) {
					let list = match usage.as_str() {
						"EQUALITY" => &mut m.equality,
						"INEQUALITY" => &mut m.inequality,
						_ => &mut m.include,
					};
					list.push(col.to_owned());
				}
			}
			_ => {}
		}
	}

	fn end(&mut self, name: &str) {
		match name {
			"Warnings" => self.in_warnings = self.in_warnings.saturating_sub(1),
			_ if self.in_warnings > 0 => {}
			"RelOp" => {
				let Some(mut op) = self.operators.pop() else {
					return;
				};
				let below: f64 = op.children.iter().map(|c| c.subtree_cost).sum();
				op.own_cost = (op.subtree_cost - below).max(0.0);
				match self.operators.last_mut() {
					Some(parent) => parent.children.push(op),
					None => {
						if let Some(st) = &mut self.statement
							&& st.root.is_none()
						{
							st.root = Some(op);
						}
					}
				}
			}
			"MissingIndexGroup" => {
				if let (Some(m), Some(st)) = (self.missing.take(), &mut self.statement) {
					st.missing_indexes.push(m);
				}
			}
			"ColumnGroup" => self.column_group = None,
			_ => {}
		}
	}

	fn finish_statement(&mut self) {
		if let Some(st) = self.statement.take() {
			self.plan.statements.push(st);
		}
	}
}

/// Parses showplan XML.
pub fn parse(xml: &str) -> Result<Plan, ParseError> {
	let mut reader = Reader::from_str(xml);
	reader.config_mut().trim_text(true);
	let mut walk = Walk::default();
	let mut seen_root = false;
	loop {
		match reader.read_event() {
			Ok(Event::Start(e)) => {
				let name = e.local_name().as_ref().to_owned();
				seen_root |= name == "ShowPlanXML";
				walk.start(&name, &e);
			}
			Ok(Event::Empty(e)) => {
				let name = e.local_name().as_ref().to_owned();
				walk.start(&name, &e);
				walk.end(&name);
			}
			Ok(Event::End(e)) => {
				let name = e.local_name().as_ref().to_owned();
				walk.end(&name);
			}
			Ok(Event::Eof) => break,
			Ok(_) => {}
			Err(e) => return Err(ParseError::Xml(e.to_string())),
		}
	}
	if !seen_root {
		return Err(ParseError::NotAPlan);
	}
	walk.finish_statement();
	xml.clone_into(&mut walk.plan.xml);
	Ok(walk.plan)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fixture(name: &str) -> String {
		std::fs::read_to_string(format!(
			"{}/../../tests/fixtures/plans/{name}",
			env!("CARGO_MANIFEST_DIR")
		))
		.expect("fixture")
	}

	fn walk(op: &Operator, f: &mut impl FnMut(&Operator)) {
		f(op);
		for c in &op.children {
			walk(c, f);
		}
	}

	#[test]
	fn estimated_plan_has_a_tree_with_costs() {
		let plan = parse(&fixture("estimated-join-group.sqlplan")).expect("plan");
		assert!(!plan.actual);
		let st = plan.statements.iter().find(|s| s.kind == "SELECT").expect("select");
		assert!(st.text.starts_with("SELECT c.Name"), "{}", st.text);
		assert!(st.cost > 0.0);
		let root = st.root.as_ref().expect("root");
		let (mut count, mut own) = (0, 0.0);
		let mut objects = Vec::new();
		walk(root, &mut |op| {
			count += 1;
			own += op.own_cost;
			objects.extend(op.object.clone());
		});
		assert!(count >= 3, "operators: {count}");
		// The operators' own costs add up to the statement's.
		assert!((own - root.subtree_cost).abs() < 1e-6, "{own} vs {}", root.subtree_cost);
		assert!(objects.iter().any(|o| o.contains("[Customer]")), "{objects:?}");
		assert!(root.properties.iter().any(|(k, _)| k == "PhysicalOp"));
	}

	#[test]
	fn actual_plan_has_run_time_counters() {
		let plan = parse(&fixture("actual-join-aggregate.sqlplan")).expect("plan");
		assert!(plan.actual);
		let root = plan.statements[0].root.as_ref().expect("root");
		let mut counted = 0;
		walk(root, &mut |op| {
			if op.actual_rows.is_some() {
				counted += 1;
			}
		});
		assert!(counted >= 3, "operators with actual rows: {counted}");
		assert!(root.actual_executions.is_some_and(|n| n >= 1));
	}

	#[test]
	fn warnings_and_missing_indexes() {
		let plan = parse(&fixture("estimated-batch-warnings.sqlplan")).expect("plan");
		let selects: Vec<&Statement> = plan.statements.iter().filter(|s| s.kind == "SELECT").collect();
		assert_eq!(selects.len(), 2);
		let missing = &selects[0].missing_indexes;
		assert!(!missing.is_empty(), "missing index suggestion");
		assert!(missing[0].impact > 0.0);
		assert_eq!(missing[0].table, "[SsmwPlanBig]");
		assert!(!missing[0].equality.is_empty() || !missing[0].inequality.is_empty());
		let warned: Vec<String> = selects[1].warnings.clone();
		assert!(
			warned
				.iter()
				.any(|w| w.starts_with("Type conversion may affect seek plan")),
			"{warned:?}"
		);
	}

	#[test]
	fn not_a_plan() {
		assert_eq!(parse("<x/>"), Err(ParseError::NotAPlan));
		assert!(matches!(
			parse("<ShowPlanXML><a></b></ShowPlanXML>"),
			Err(ParseError::Xml(_))
		));
	}
}
