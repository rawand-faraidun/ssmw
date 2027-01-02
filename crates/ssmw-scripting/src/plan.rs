//! Scripts from execution plans: the index a missing index suggestion asks for.

use ssmw_domain::plan::MissingIndex;

/// `CREATE NONCLUSTERED INDEX` for a missing index suggestion (names are already bracketed in plans).
pub fn missing_index_script(m: &MissingIndex) -> String {
	let keys: Vec<&str> = m.equality.iter().chain(&m.inequality).map(String::as_str).collect();
	let plain = |s: &str| s.trim_matches(['[', ']']).replace("]]", "]");
	let name = format!(
		"IX_{}_{}",
		plain(&m.table),
		keys.iter().map(|k| plain(k)).collect::<Vec<_>>().join("_")
	);
	let name: String = name
		.chars()
		.filter(|c| c.is_alphanumeric() || *c == '_')
		.take(120)
		.collect();
	let mut out = format!(
		"-- Estimated improvement: {:.1} %. Check existing indexes before creating it.\nCREATE NONCLUSTERED INDEX [{name}]\nON {}.{}.{} ({})",
		m.impact,
		m.database,
		m.schema,
		m.table,
		keys.join(", ")
	);
	if !m.include.is_empty() {
		out.push_str("\nINCLUDE (");
		out.push_str(&m.include.join(", "));
		out.push(')');
	}
	out.push_str(";\n");
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn missing_index_becomes_a_create_index() {
		let m = MissingIndex {
			impact: 42.58,
			database: "[tempdb]".into(),
			schema: "[dbo]".into(),
			table: "[Big]".into(),
			equality: vec!["[Code]".into()],
			inequality: vec!["[Amount]".into()],
			include: vec!["[Id]".into()],
		};
		assert_eq!(
			missing_index_script(&m),
			"-- Estimated improvement: 42.6 %. Check existing indexes before creating it.\nCREATE NONCLUSTERED INDEX [IX_Big_Code_Amount]\nON [tempdb].[dbo].[Big] ([Code], [Amount])\nINCLUDE ([Id]);\n"
		);
	}
}
