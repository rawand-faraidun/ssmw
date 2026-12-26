//! An execution plan as SSMW shows it (parsed from showplan XML by `ssmw-showplan`): statements, each with its tree of
//! operators, warnings and missing index suggestions.

use serde::{Deserialize, Serialize};

/// One operator of a plan (`RelOp`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operator {
	pub node_id: u32,
	/// e.g. `Clustered Index Scan`, `Hash Match`.
	pub physical: String,
	/// e.g. `Clustered Index Scan`, `Aggregate`.
	pub logical: String,
	pub estimated_rows: f64,
	/// Estimated cost of this operator and everything below it.
	pub subtree_cost: f64,
	/// Estimated cost of this operator alone (its subtree minus its children's).
	pub own_cost: f64,
	pub parallel: bool,
	/// Actual plans: rows and executions summed over threads.
	pub actual_rows: Option<u64>,
	pub actual_executions: Option<u64>,
	/// `[Database].[Schema].[Table].[Index]` it reads or writes.
	pub object: Option<String>,
	pub warnings: Vec<String>,
	/// Every attribute of the `RelOp`, for the properties pane.
	pub properties: Vec<(String, String)>,
	pub children: Vec<Operator>,
}

impl Operator {
	/// Rows the optimizer expected over all executions (at least one).
	#[allow(clippy::cast_precision_loss, reason = "row counts, shown rounded")]
	#[must_use]
	pub fn expected_rows(&self) -> f64 {
		self.estimated_rows.max(1.0) * self.actual_executions.unwrap_or(1).max(1) as f64
	}

	/// Whether the estimate was far off what came: tenfold, or double where many rows are involved.
	#[allow(clippy::cast_precision_loss, reason = "compared roughly")]
	#[must_use]
	pub fn estimate_is_off(&self) -> bool {
		let Some(actual) = self.actual_rows.map(|n| n as f64) else {
			return false;
		};
		let expected = self.expected_rows();
		let ratio = actual / expected;
		let most = expected.max(actual);
		!(0.1..=10.0).contains(&ratio) && most >= 100.0 || !(0.5..=2.0).contains(&ratio) && most >= 1_000.0
	}
}

/// An index SQL Server would have liked (`MissingIndexGroup`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MissingIndex {
	/// Estimated improvement of the statement's cost, in percent.
	pub impact: f64,
	pub database: String,
	pub schema: String,
	pub table: String,
	pub equality: Vec<String>,
	pub inequality: Vec<String>,
	pub include: Vec<String>,
}

/// One statement of the batch with its plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Statement {
	pub text: String,
	/// `SELECT`, `INSERT`, `COND`, …
	pub kind: String,
	/// Estimated cost of the whole statement.
	pub cost: f64,
	pub estimated_rows: f64,
	/// Plan-level warnings (spills, conversions, memory grants, …).
	pub warnings: Vec<String>,
	pub missing_indexes: Vec<MissingIndex>,
	/// Statement-level and query plan attributes (degree of parallelism, cardinality estimation model, …).
	pub properties: Vec<(String, String)>,
	/// `None` for statements without a plan (`SET`, `DECLARE`, …).
	pub root: Option<Operator>,
}

/// A whole showplan: its statements in order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
	pub statements: Vec<Statement>,
	/// Actual (run-time) plan rather than estimated.
	pub actual: bool,
	/// The showplan XML it came from (saved as `.sqlplan`).
	pub xml: String,
}

/// A property of two compared statements: its value in each (`None` where that plan doesn't have it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyPair {
	pub name: String,
	pub left: Option<String>,
	pub right: Option<String>,
}

impl PropertyPair {
	#[must_use]
	pub fn differs(&self) -> bool {
		self.left != self.right
	}
}

/// How often an operator doing the same thing to the same object occurs in each of two plans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorCount {
	pub physical: String,
	pub object: Option<String>,
	pub left: usize,
	pub right: usize,
}

/// Two statements' plans side by side: their properties (left's order, then right's own) and the operators whose
/// counts differ (by physical operator and object), most different first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Comparison {
	pub properties: Vec<PropertyPair>,
	pub operators: Vec<OperatorCount>,
}

/// What tells operators apart when plans are compared: what they do and to what.
#[must_use]
pub fn operator_key(op: &Operator) -> (String, Option<String>) {
	(op.physical.clone(), op.object.clone())
}

fn count_operators(op: &Operator, counts: &mut Vec<((String, Option<String>), usize)>) {
	let key = operator_key(op);
	match counts.iter_mut().find(|(k, _)| *k == key) {
		Some((_, n)) => *n += 1,
		None => counts.push((key, 1)),
	}
	for child in &op.children {
		count_operators(child, counts);
	}
}

/// Every operator of a statement's plan with how often it occurs, in tree order.
#[must_use]
pub fn operator_counts(statement: &Statement) -> Vec<((String, Option<String>), usize)> {
	let mut counts = Vec::new();
	if let Some(root) = &statement.root {
		count_operators(root, &mut counts);
	}
	counts
}

/// Compares two statements' plans (SSMS's Compare Showplan, as properties and operator counts).
#[must_use]
pub fn compare(left: &Statement, right: &Statement) -> Comparison {
	let mut properties: Vec<PropertyPair> = left
		.properties
		.iter()
		.map(|(name, value)| PropertyPair {
			name: name.clone(),
			left: Some(value.clone()),
			right: right.properties.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()),
		})
		.collect();
	properties.extend(
		right
			.properties
			.iter()
			.filter(|(name, _)| !left.properties.iter().any(|(n, _)| n == name))
			.map(|(name, value)| PropertyPair {
				name: name.clone(),
				left: None,
				right: Some(value.clone()),
			}),
	);
	let (l, r) = (operator_counts(left), operator_counts(right));
	let mut operators: Vec<OperatorCount> = l
		.iter()
		.map(|(key, n)| (key, *n, r.iter().find(|(k, _)| k == key).map_or(0, |(_, m)| *m)))
		.chain(
			r.iter()
				.filter(|(key, _)| !l.iter().any(|(k, _)| k == key))
				.map(|(key, m)| (key, 0, *m)),
		)
		.filter(|(_, a, b)| a != b)
		.map(|((physical, object), a, b)| OperatorCount {
			physical: physical.clone(),
			object: object.clone(),
			left: a,
			right: b,
		})
		.collect();
	operators.sort_by_key(|o| std::cmp::Reverse(o.left.abs_diff(o.right)));
	Comparison { properties, operators }
}

#[cfg(test)]
mod compare_tests {
	use super::*;

	fn op(physical: &str, object: Option<&str>, children: Vec<Operator>) -> Operator {
		Operator {
			node_id: 0,
			physical: physical.into(),
			logical: physical.into(),
			estimated_rows: 1.0,
			subtree_cost: 1.0,
			own_cost: 1.0,
			parallel: false,
			actual_rows: None,
			actual_executions: None,
			object: object.map(Into::into),
			warnings: Vec::new(),
			properties: Vec::new(),
			children,
		}
	}

	fn statement(properties: &[(&str, &str)], root: Operator) -> Statement {
		Statement {
			text: String::new(),
			kind: "SELECT".into(),
			cost: 1.0,
			estimated_rows: 1.0,
			warnings: Vec::new(),
			missing_indexes: Vec::new(),
			properties: properties.iter().map(|(n, v)| ((*n).into(), (*v).into())).collect(),
			root: Some(root),
		}
	}

	#[test]
	fn a_seek_turned_scan_and_changed_properties_show() {
		let left = statement(
			&[
				("DegreeOfParallelism", "1"),
				("CardinalityEstimationModelVersion", "160"),
			],
			op(
				"Nested Loops",
				None,
				vec![
					op("Index Seek", Some("[T].[IX]"), vec![]),
					op("Key Lookup", Some("[T].[PK]"), vec![]),
				],
			),
		);
		let right = statement(
			&[("DegreeOfParallelism", "4"), ("MemoryGrant", "1024")],
			op(
				"Hash Match",
				None,
				vec![
					op("Index Scan", Some("[T].[IX]"), vec![]),
					op("Key Lookup", Some("[T].[PK]"), vec![]),
				],
			),
		);
		let c = compare(&left, &right);
		let names: Vec<_> = c.properties.iter().map(|p| (p.name.as_str(), p.differs())).collect();
		assert_eq!(
			names,
			[
				("DegreeOfParallelism", true),
				("CardinalityEstimationModelVersion", true),
				("MemoryGrant", true)
			]
		);
		assert_eq!(c.properties[1].right, None);
		let ops: Vec<_> = c
			.operators
			.iter()
			.map(|o| (o.physical.as_str(), o.left, o.right))
			.collect();
		assert_eq!(ops.len(), 4, "{ops:?}");
		assert!(ops.contains(&("Index Seek", 1, 0)) && ops.contains(&("Index Scan", 0, 1)));
		assert!(!ops.iter().any(|o| o.0 == "Key Lookup"));
		assert_eq!(compare(&left, &left).operators, Vec::new());
		assert!(compare(&left, &left).properties.iter().all(|p| !p.differs()));
	}
}
