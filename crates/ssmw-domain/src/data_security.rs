//! Dynamic data masking and row-level security in a database: the masked columns and who may see through them
//! (`UNMASK`), and the security policies whose predicate functions filter or block rows. The Data Masking and
//! Row-Level Security pages read these and script the changes.

use serde::{Deserialize, Serialize};

/// A masking function (`MASKED WITH (FUNCTION = …)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskFunction {
	/// `default()`: a fixed value for the type (`xxxx`, 0, 1900-01-01).
	Default,
	/// `email()`: `aXXX@XXXX.com`.
	Email,
	/// `partial(prefix, "padding", suffix)`: the first and last characters, padding between (strings).
	Partial { prefix: u32, padding: String, suffix: u32 },
	/// `random(low, high)`: a number in the range (numbers), as typed.
	Random { low: String, high: String },
	/// `datetime("Y")`: one part of a date or time shown, the rest masked (SQL Server 2022+): Y, M, D, h, m or s.
	Datetime(char),
}

/// What a column's type takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ColumnKind {
	String,
	/// A whole-number type, with the range `random()` takes (tinyint, smallint, int, bigint, bit).
	Integer {
		min: i64,
		max: i64,
	},
	Number,
	Date,
	Time,
	DateTime,
	#[default]
	Other,
}

impl ColumnKind {
	pub fn from_keyword(keyword: &str) -> Self {
		match keyword {
			"string" => Self::String,
			"tinyint" => Self::Integer { min: 0, max: 255 },
			"smallint" => Self::Integer {
				min: i64::from(i16::MIN),
				max: i64::from(i16::MAX),
			},
			"int" => Self::Integer {
				min: i64::from(i32::MIN),
				max: i64::from(i32::MAX),
			},
			"bigint" => Self::Integer {
				min: i64::MIN,
				max: i64::MAX,
			},
			"bit" => Self::Integer { min: 0, max: 1 },
			"number" => Self::Number,
			"date" => Self::Date,
			"time" => Self::Time,
			"datetime" => Self::DateTime,
			_ => Self::Other,
		}
	}
}

/// A plain decimal number, as `random()` takes it.
fn is_number(text: &str) -> bool {
	let text = text.trim();
	let digits = text.strip_prefix('-').unwrap_or(text);
	!digits.is_empty()
		&& digits.chars().all(|c| c.is_ascii_digit() || c == '.')
		&& digits.chars().filter(|c| *c == '.').count() <= 1
		&& digits.chars().any(|c| c.is_ascii_digit())
}

impl MaskFunction {
	/// The function as SQL Server takes it, e.g. `partial(1, "XXX", 2)`. Call [`Self::problems`] first.
	pub fn expression(&self) -> String {
		match self {
			Self::Default => "default()".to_owned(),
			Self::Email => "email()".to_owned(),
			Self::Partial {
				prefix,
				padding,
				suffix,
			} => format!("partial({prefix}, \"{padding}\", {suffix})"),
			Self::Random { low, high } => format!("random({}, {})", low.trim(), high.trim()),
			Self::Datetime(part) => format!("datetime(\"{part}\")"),
		}
	}

	/// Reads SQL Server's `masking_function` back (`None`: one SSMW doesn't know).
	pub fn parse(text: &str) -> Option<Self> {
		let text = text.trim();
		let (name, rest) = text.split_once('(')?;
		let args = rest.strip_suffix(')')?.trim();
		match name.trim().to_lowercase().as_str() {
			"default" if args.is_empty() => Some(Self::Default),
			"email" if args.is_empty() => Some(Self::Email),
			"partial" => {
				let (prefix, rest) = args.split_once(',')?;
				let (padding, suffix) = rest.rsplit_once(',')?;
				let padding = padding.trim().strip_prefix('"')?.strip_suffix('"')?;
				Some(Self::Partial {
					prefix: prefix.trim().parse().ok()?,
					padding: padding.to_owned(),
					suffix: suffix.trim().parse().ok()?,
				})
			}
			"random" => {
				let (low, high) = args.split_once(',')?;
				Some(Self::Random {
					low: low.trim().to_owned(),
					high: high.trim().to_owned(),
				})
			}
			"datetime" => {
				let part = args.strip_prefix('"')?.strip_suffix('"')?;
				let mut chars = part.chars();
				let c = chars.next()?;
				chars.next().is_none().then_some(Self::Datetime(c))
			}
			_ => None,
		}
	}

	/// What has to be fixed for a column of `kind`; `datetime`: the server has `datetime()` (2022+).
	pub fn problems(&self, kind: ColumnKind, datetime: bool) -> Vec<String> {
		let mut out = Vec::new();
		match self {
			Self::Email | Self::Partial { .. } if kind != ColumnKind::String => {
				out.push("email() and partial() mask text columns.".to_owned());
			}
			Self::Partial { padding, .. } if padding.contains(['"', '\'']) || padding.chars().any(char::is_control) => {
				out.push("The padding can't hold quotes.".to_owned());
			}
			Self::Random { .. } if !matches!(kind, ColumnKind::Number | ColumnKind::Integer { .. }) => {
				out.push("random() masks number columns.".to_owned());
			}
			Self::Random { low, high } => {
				if !is_number(low) || !is_number(high) {
					out.push("random() takes two numbers.".to_owned());
				} else if low.trim().parse::<f64>().ok() > high.trim().parse::<f64>().ok() {
					out.push("random()'s low end is above its high end.".to_owned());
				} else if let ColumnKind::Integer { min, max } = kind {
					let fits = |n: &str| n.trim().parse::<i64>().is_ok_and(|n| (min..=max).contains(&n));
					if !fits(low) || !fits(high) {
						out.push("random() on this column takes whole numbers within its type's range.".to_owned());
					}
				}
			}
			Self::Datetime(_) if !datetime => {
				out.push("datetime() needs SQL Server 2022 or later.".to_owned());
			}
			Self::Datetime(part) => {
				let parts: &[char] = match kind {
					ColumnKind::Date => &['Y', 'M', 'D'],
					ColumnKind::Time => &['h', 'm', 's'],
					ColumnKind::DateTime => &['Y', 'M', 'D', 'h', 'm', 's'],
					_ => &[],
				};
				if parts.is_empty() {
					out.push("datetime() masks date and time columns.".to_owned());
				} else if !parts.contains(part) {
					out.push("Pick a part this column has.".to_owned());
				}
			}
			Self::Default | Self::Email | Self::Partial { .. } => {}
		}
		out
	}
}

/// A masked column.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MaskedColumn {
	pub schema: String,
	pub table: String,
	pub column: String,
	pub type_name: String,
	/// As SQL Server has it.
	pub function: String,
	pub kind: ColumnKind,
}

/// A column a mask can go on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MaskableColumn {
	pub schema: String,
	pub table: String,
	pub column: String,
	pub type_name: String,
	pub kind: ColumnKind,
}

/// Where `UNMASK` applies.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnmaskScope {
	Database,
	/// SQL Server 2022+.
	Schema(String),
	/// SQL Server 2022+.
	Table {
		schema: String,
		table: String,
	},
	/// SQL Server 2022+.
	Column {
		schema: String,
		table: String,
		column: String,
	},
}

/// Someone who sees through masks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnmaskGrant {
	pub principal: String,
	pub scope: UnmaskScope,
	/// `DENY` (else `GRANT`).
	pub denied: bool,
	/// `WITH GRANT OPTION`: taking it back needs `CASCADE`.
	pub grantable: bool,
}

/// What the Data Masking page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MaskingForm {
	pub masked: Vec<MaskedColumn>,
	pub columns: Vec<MaskableColumn>,
	pub grants: Vec<UnmaskGrant>,
	pub principals: Vec<String>,
	/// `UNMASK` on a schema, table or column, and `datetime()` (SQL Server 2022+, Azure).
	pub granular: bool,
}

/// A mask to put on, change or take off (`function: None`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaskChange {
	pub schema: String,
	pub table: String,
	pub column: String,
	pub function: Option<MaskFunction>,
	/// The column has a mask now (a new function replaces it).
	pub masked: bool,
}

/// `UNMASK` granted or revoked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnmaskChange {
	pub principal: String,
	pub scope: UnmaskScope,
	pub grant: bool,
	/// Revoking one granted `WITH GRANT OPTION` (it takes back what that principal granted on too).
	pub cascade: bool,
}

/// The Data Masking page's changes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MaskingChange {
	pub database: String,
	pub masks: Vec<MaskChange>,
	pub unmask: Vec<UnmaskChange>,
}

/// What a predicate does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PredicateKind {
	/// Rows the function returns nothing for are left out of reads.
	Filter,
	/// Writes the function returns nothing for are refused; `None`: every write.
	Block(Option<BlockOperation>),
}

/// The write a block predicate checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockOperation {
	AfterInsert,
	AfterUpdate,
	BeforeUpdate,
	BeforeDelete,
}

impl BlockOperation {
	pub const ALL: [Self; 4] = [
		Self::AfterInsert,
		Self::AfterUpdate,
		Self::BeforeUpdate,
		Self::BeforeDelete,
	];

	pub const fn keyword(self) -> &'static str {
		match self {
			Self::AfterInsert => "AFTER INSERT",
			Self::AfterUpdate => "AFTER UPDATE",
			Self::BeforeUpdate => "BEFORE UPDATE",
			Self::BeforeDelete => "BEFORE DELETE",
		}
	}

	/// From `sys.security_predicates.operation_desc`.
	pub fn from_keyword(keyword: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|o| o.keyword() == keyword)
	}
}

impl PredicateKind {
	/// `FILTER PREDICATE` / `BLOCK PREDICATE`, and the operation after the table.
	pub fn keyword(self) -> (&'static str, Option<&'static str>) {
		match self {
			Self::Filter => ("FILTER", None),
			Self::Block(op) => ("BLOCK", op.map(BlockOperation::keyword)),
		}
	}
}

/// A predicate as a policy has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyPredicate {
	pub kind: PredicateKind,
	pub table_schema: String,
	pub table: String,
	/// `([rls].[fn_tenant]([TenantId]))`.
	pub definition: String,
}

/// A security policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityPolicy {
	pub schema: String,
	pub name: String,
	pub enabled: bool,
	pub schema_bound: bool,
	pub predicates: Vec<PolicyPredicate>,
}

/// An inline table-valued function a predicate can call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredicateFunction {
	pub schema: String,
	pub name: String,
	/// `WITH SCHEMABINDING`: a schema-bound policy needs it.
	pub schema_bound: bool,
	/// `(name, type)` in order.
	pub parameters: Vec<(String, String)>,
}

/// A table a predicate can go on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyTable {
	pub schema: String,
	pub name: String,
	/// `(name, type)`.
	pub columns: Vec<(String, String)>,
}

/// What the Row-Level Security page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PolicyForm {
	pub policies: Vec<SecurityPolicy>,
	pub functions: Vec<PredicateFunction>,
	pub tables: Vec<PolicyTable>,
	pub schemas: Vec<String>,
}

/// A predicate to add: `function(arguments…)` on a table.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NewPredicate {
	pub function_schema: String,
	pub function: String,
	/// The table's columns, one per parameter.
	pub arguments: Vec<String>,
	pub table_schema: String,
	pub table: String,
}

/// A change on the Row-Level Security page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyChange {
	Create {
		schema: String,
		name: String,
		predicates: Vec<(PredicateKind, NewPredicate)>,
		enabled: bool,
		schema_binding: bool,
	},
	/// Turn it on or off.
	State {
		schema: String,
		name: String,
		enabled: bool,
	},
	AddPredicate {
		schema: String,
		name: String,
		kind: PredicateKind,
		predicate: NewPredicate,
	},
	DropPredicate {
		schema: String,
		name: String,
		kind: PredicateKind,
		table_schema: String,
		table: String,
	},
	/// Drop the policy (its functions stay).
	Drop { schema: String, name: String },
}

impl PolicyChange {
	/// What has to be fixed before it can be scripted; `form`: the functions' parameters to count arguments by.
	pub fn problems(&self, form: &PolicyForm) -> Vec<String> {
		let mut out = Vec::new();
		let check = |out: &mut Vec<String>, p: &NewPredicate| {
			if p.function.is_empty() || p.table.is_empty() {
				out.push("Pick the predicate's function and table.".to_owned());
				return;
			}
			let wanted = form
				.functions
				.iter()
				.find(|f| f.schema == p.function_schema && f.name == p.function)
				.map_or(0, |f| f.parameters.len());
			if p.arguments.len() != wanted || p.arguments.iter().any(String::is_empty) {
				out.push(format!("{}: give a column for each of its parameters.", p.function));
			}
		};
		match self {
			Self::Create { name, predicates, .. } => {
				if name.trim().is_empty() {
					out.push("Give the policy a name.".to_owned());
				}
				if predicates.is_empty() {
					out.push("A policy needs at least one predicate.".to_owned());
				}
				let mut seen: Vec<(PredicateKind, &str, &str)> = Vec::new();
				for (kind, p) in predicates {
					check(&mut out, p);
					// A block on every write takes the place of the per-operation ones (33262).
					let clash = seen.iter().any(|(k, s, t)| {
						*s == p.table_schema
							&& *t == p.table
							&& (*k == *kind
								|| matches!(
									(k, kind),
									(PredicateKind::Block(None), PredicateKind::Block(_))
										| (PredicateKind::Block(_), PredicateKind::Block(None))
								))
					});
					if clash {
						out.push(format!("{}: one predicate of each kind per table.", p.table));
					}
					seen.push((*kind, &p.table_schema, &p.table));
				}
				if let Self::Create {
					schema_binding: true, ..
				} = self
				{
					for (_, p) in predicates {
						if form
							.functions
							.iter()
							.any(|f| f.schema == p.function_schema && f.name == p.function && !f.schema_bound)
						{
							out.push(format!(
								"{}: a schema-bound policy needs a function made WITH SCHEMABINDING.",
								p.function
							));
						}
					}
				}
			}
			Self::AddPredicate { predicate, .. } => check(&mut out, predicate),
			Self::State { .. } | Self::DropPredicate { .. } | Self::Drop { .. } => {}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn mask_functions_round_trip_and_fit_their_columns() {
		for text in [
			"default()",
			"email()",
			"partial(1, \"XXX\", 2)",
			"random(1, 100)",
			"datetime(\"Y\")",
		] {
			let f = MaskFunction::parse(text).expect(text);
			assert_eq!(f.expression(), text);
		}
		assert_eq!(MaskFunction::parse("custom()"), None);
		let partial = MaskFunction::Partial {
			prefix: 1,
			padding: "x\"y".into(),
			suffix: 0,
		};
		assert_eq!(
			partial.problems(ColumnKind::String, true),
			["The padding can't hold quotes."]
		);
		assert_eq!(MaskFunction::Email.problems(ColumnKind::Number, true).len(), 1);
		let random = MaskFunction::Random {
			low: "10".into(),
			high: "1; DROP".into(),
		};
		assert_eq!(
			random.problems(ColumnKind::Number, true),
			["random() takes two numbers."]
		);
		assert_eq!(
			MaskFunction::Datetime('h').problems(ColumnKind::Date, true),
			["Pick a part this column has."]
		);
		assert_eq!(MaskFunction::Datetime('Y').problems(ColumnKind::Date, false).len(), 1);
	}
}
