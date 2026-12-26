//! Template parameters: `<name, type, value>` placeholders in a script (templates, Script As INSERT / UPDATE), filled
//! in by "Specify Values for Template Parameters" (Ctrl+Shift+M). A placeholder sits on one line and has two commas
//! outside parentheses (`<Price, decimal(10, 2), 0>`), no space just inside its brackets, balanced parentheses, and a
//! name (up to 128 characters) that starts with a letter, `_` or `@` and has no quotes, parentheses, `=` or `;` — so
//! comparisons in code (`IIF(a < 10, 1, 0) … > 0`) aren't taken for one. The same name anywhere takes the same value.

/// One parameter, as its first placeholder writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateParameter {
	pub name: String,
	pub type_name: String,
	/// The value the template suggests.
	pub value: String,
}

/// A placeholder at `start..end` (bytes, `<` to `>` included).
struct Placeholder {
	start: usize,
	end: usize,
	parameter: TemplateParameter,
}

/// The placeholder `inner` (between `<` and `>`) describes, if it is one.
fn parse(inner: &str) -> Option<TemplateParameter> {
	if inner.contains(['<', '\n', '\r']) || inner.starts_with(char::is_whitespace) || inner.ends_with(char::is_whitespace)
	{
		return None;
	}
	let mut depth = 0_i32;
	let mut commas = Vec::new();
	for (i, c) in inner.char_indices() {
		match c {
			'(' => depth += 1,
			')' if depth == 0 => return None,
			')' => depth -= 1,
			',' if depth == 0 && commas.len() < 2 => commas.push(i),
			_ => {}
		}
	}
	let [first, second] = commas[..] else {
		return None;
	};
	if depth != 0 {
		return None;
	}
	let name = inner[..first].trim();
	let named = name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '@')
		&& name.chars().count() <= 128
		&& !name.contains(['\'', '"', '=', ';', '(', ')']);
	named.then(|| TemplateParameter {
		name: name.to_owned(),
		type_name: inner[first + 1..second].trim().to_owned(),
		value: inner[second + 1..].trim().to_owned(),
	})
}

fn placeholders(text: &str) -> Vec<Placeholder> {
	let mut found = Vec::new();
	let mut from = 0;
	while let Some(open) = text[from..].find('<').map(|i| from + i) {
		let Some(close) = text[open + 1..].find(['>', '<', '\n']).map(|i| open + 1 + i) else {
			break;
		};
		if text.as_bytes()[close] == b'>'
			&& let Some(parameter) = parse(&text[open + 1..close])
		{
			found.push(Placeholder {
				start: open,
				end: close + 1,
				parameter,
			});
			from = close + 1;
		} else {
			from = open + 1;
		}
	}
	found
}

/// The script's parameters in order of first appearance, one per name (names compare ignoring case).
pub fn template_parameters(text: &str) -> Vec<TemplateParameter> {
	let mut out: Vec<TemplateParameter> = Vec::new();
	for p in placeholders(text) {
		if !out.iter().any(|o| o.name.eq_ignore_ascii_case(&p.parameter.name)) {
			out.push(p.parameter);
		}
	}
	out
}

/// The script with every placeholder of a named parameter replaced by its value; others stay as they are.
pub fn fill_template(text: &str, values: &[(String, String)]) -> String {
	let mut out = String::with_capacity(text.len());
	let mut last = 0;
	for p in placeholders(text) {
		if let Some((_, value)) = values.iter().find(|(n, _)| n.eq_ignore_ascii_case(&p.parameter.name)) {
			out.push_str(&text[last..p.start]);
			out.push_str(value);
			last = p.end;
		}
	}
	out.push_str(&text[last..]);
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn placeholders_name_type_and_value() {
		let text = "CREATE TABLE <schema, sysname, dbo>.<table, sysname, Orders> (\n\
		            \tPrice <type, , decimal(10, 2)>,\n\
		            \tNote <Note, nvarchar(100),>\n);\n\
		            IF 1 <2 SELECT 'a, b, c>';\n\
		            SELECT <schema, sysname, other>.x WHERE <Search Conditions,,>;";
		let found = template_parameters(text);
		assert_eq!(
			found
				.iter()
				.map(|p| (p.name.as_str(), p.type_name.as_str(), p.value.as_str()))
				.collect::<Vec<_>>(),
			[
				("schema", "sysname", "dbo"),
				("table", "sysname", "Orders"),
				("type", "", "decimal(10, 2)"),
				("Note", "nvarchar(100)", ""),
				("Search Conditions", "", ""),
			]
		);
		let filled = fill_template(
			text,
			&[
				("SCHEMA".into(), "sales".into()),
				("Search Conditions".into(), "1 = 1".into()),
			],
		);
		assert!(
			filled.starts_with("CREATE TABLE sales.<table, sysname, Orders>"),
			"{filled}"
		);
		assert!(filled.ends_with("SELECT sales.x WHERE 1 = 1;"), "{filled}");
		assert!(filled.contains("IF 1 <2 SELECT 'a, b, c>';"), "{filled}");
	}

	#[test]
	fn comparisons_are_not_placeholders() {
		assert_eq!(template_parameters("SELECT a FROM t WHERE a < 3 AND b > 4, c < d"), []);
		assert_eq!(template_parameters("<a, b>"), []);
		assert_eq!(template_parameters("<, int, 1>"), []);
		for code in [
			"SELECT IIF(qty < 10, 1, 0) AS low, price, cost FROM p WHERE price > 0",
			"SELECT CASE WHEN qty < 10 THEN 1 ELSE 0 END AS low, price, cost FROM p WHERE price > 0",
			"SELECT a FROM t WHERE d < SYSDATETIME() GROUP BY a, b, c HAVING COUNT(*) > 1",
			"SELECT name FROM f WHERE size < 1000 ORDER BY name, size, type_desc -- a > b",
			"WHERE x <y, z, (w> 1",
		] {
			assert_eq!(template_parameters(code), [], "{code}");
		}
		assert_eq!(fill_template("x <a, b, c> y", &[]), "x <a, b, c> y");
	}
}
