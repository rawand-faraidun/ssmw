//! Indented XML and JSON for the cell viewer (SSMS opens `xml` cells and `FOR XML` / `FOR JSON` results in an
//! editor). Both are tolerant: text that isn't well formed comes back with the same characters, only re-indented
//! where the structure could be followed. Nothing is evaluated or resolved (no entities, no DTDs).

const INDENT: &str = "  ";

/// What a value can be shown as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
	Xml,
	Json,
}

/// SQL Server names the single column of an untyped `FOR XML` / `FOR JSON` result like this.
const FOR_XML: &str = "XML_F52E2B61-18A1-11d1-B105-00805F49916B";
const FOR_JSON: &str = "JSON_F52E2B61-18A1-11d1-B105-00805F49916B";

/// Whether a column is one of SQL Server's `FOR XML` / `FOR JSON` results, which arrive cut into rows of about
/// 2,000 characters: the viewer joins them back.
pub(crate) fn split_result(column: &str) -> Option<Kind> {
	match column {
		FOR_XML => Some(Kind::Xml),
		FOR_JSON => Some(Kind::Json),
		_ => None,
	}
}

/// How a cell is best shown: by its declared type, the column name SQL Server gives `FOR XML` / `FOR JSON`
/// results, or what the text looks like.
pub(crate) fn detect(type_name: &str, column: &str, text: &str) -> Option<Kind> {
	let ty = type_name.to_ascii_lowercase();
	if ty == "xml" {
		return Some(Kind::Xml);
	}
	if ty == "json" {
		return Some(Kind::Json);
	}
	if let Some(kind) = split_result(column) {
		return Some(kind);
	}
	let t = text.trim();
	let wrapped = |open: char, close: char| t.starts_with(open) && t.ends_with(close);
	if t.len() >= 2 && (wrapped('{', '}') || wrapped('[', ']')) {
		Some(Kind::Json)
	} else if t.len() >= 3 && wrapped('<', '>') {
		Some(Kind::Xml)
	} else {
		None
	}
}

pub(crate) fn format(kind: Kind, text: &str) -> String {
	match kind {
		Kind::Xml => xml(text),
		Kind::Json => json(text),
	}
}

fn newline(out: &mut String, depth: usize) {
	out.push('\n');
	for _ in 0..depth {
		out.push_str(INDENT);
	}
}

/// JSON with one member or element per line. Strings are copied untouched; whitespace outside them is replaced.
pub(crate) fn json(text: &str) -> String {
	let mut out = String::with_capacity(text.len() * 2);
	let mut depth = 0_usize;
	let mut chars = text.trim().chars().peekable();
	while let Some(c) = chars.next() {
		match c {
			'"' => {
				out.push('"');
				let mut escaped = false;
				for s in chars.by_ref() {
					out.push(s);
					if escaped {
						escaped = false;
					} else if s == '\\' {
						escaped = true;
					} else if s == '"' {
						break;
					}
				}
			}
			'{' | '[' => {
				out.push(c);
				// Empty object / array stays `{}` / `[]`.
				while chars.peek().is_some_and(|n| n.is_whitespace()) {
					chars.next();
				}
				if let Some(&close) = chars.peek().filter(|&&n| n == '}' || n == ']') {
					out.push(close);
					chars.next();
				} else {
					depth += 1;
					newline(&mut out, depth);
				}
			}
			'}' | ']' => {
				depth = depth.saturating_sub(1);
				newline(&mut out, depth);
				out.push(c);
			}
			',' => {
				out.push(',');
				newline(&mut out, depth);
			}
			':' => out.push_str(": "),
			c if c.is_whitespace() => {}
			c => out.push(c),
		}
	}
	out
}

/// One piece of XML text: markup (`<…>`, comments, CDATA, processing instructions) or the text between.
#[derive(Debug, PartialEq, Eq)]
enum Token<'a> {
	Open(&'a str),
	Close(&'a str),
	/// Self-closing element, comment, CDATA, processing instruction, declaration.
	Leaf(&'a str),
	Text(&'a str),
}

fn tokens(text: &str) -> Vec<Token<'_>> {
	let mut list = Vec::new();
	let mut rest = text;
	while !rest.is_empty() {
		if !rest.starts_with('<') {
			let end = rest.find('<').unwrap_or(rest.len());
			list.push(Token::Text(&rest[..end]));
			rest = &rest[end..];
			continue;
		}
		let special = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
			.iter()
			.find(|(open, _)| rest.starts_with(open));
		let end = if let Some((_, close)) = special {
			rest.find(close).map(|i| i + close.len())
		} else {
			// The tag ends at the first `>` outside a quoted attribute value.
			let mut quote = None;
			rest.char_indices().skip(1).find_map(|(i, c)| match (quote, c) {
				(None, '"' | '\'') => {
					quote = Some(c);
					None
				}
				(Some(q), c) if c == q => {
					quote = None;
					None
				}
				(None, '>') => Some(i + 1),
				_ => None,
			})
		};
		// Unclosed markup: the rest is text.
		let Some(end) = end else {
			list.push(Token::Text(rest));
			break;
		};
		let tag = &rest[..end];
		list.push(if special.is_some() || tag.starts_with("<!") || tag.ends_with("/>") {
			Token::Leaf(tag)
		} else if tag.starts_with("</") {
			Token::Close(tag)
		} else {
			Token::Open(tag)
		});
		rest = &rest[end..];
	}
	list
}

/// XML with one element per line; an element holding only text stays on its line (`<a>text</a>`). Text between
/// elements that is only whitespace is dropped, other text is kept as it is.
pub(crate) fn xml(text: &str) -> String {
	let list = tokens(text.trim());
	let mut out = String::with_capacity(text.len() * 2);
	let mut depth = 0_usize;
	let mut i = 0;
	let line = |out: &mut String, depth: usize| {
		if !out.is_empty() {
			newline(out, depth);
		}
	};
	while i < list.len() {
		match list[i] {
			Token::Open(tag) => {
				line(&mut out, depth);
				out.push_str(tag);
				// `<a>text</a>` and `<a></a>` stay together.
				match (list.get(i + 1), list.get(i + 2)) {
					(Some(Token::Text(t)), Some(Token::Close(close))) => {
						out.push_str(t);
						out.push_str(close);
						i += 2;
					}
					(Some(Token::Close(close)), _) => {
						out.push_str(close);
						i += 1;
					}
					_ => depth += 1,
				}
			}
			Token::Close(tag) => {
				depth = depth.saturating_sub(1);
				line(&mut out, depth);
				out.push_str(tag);
			}
			Token::Leaf(tag) => {
				line(&mut out, depth);
				out.push_str(tag);
			}
			Token::Text(t) => {
				if !t.trim().is_empty() {
					line(&mut out, depth);
					out.push_str(t.trim());
				}
			}
		}
		i += 1;
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn json_is_indented_and_strings_kept() {
		let text = r#"{"a":1,"b":[true,null,"x, \"y\": {z}"],"c":{},"d":[ ]}"#;
		assert_eq!(
			json(text),
			"{\n  \"a\": 1,\n  \"b\": [\n    true,\n    null,\n    \"x, \\\"y\\\": {z}\"\n  ],\n  \"c\": {},\n  \"d\": []\n}"
		);
		// Not well formed: the same characters, nothing lost.
		assert_eq!(json("[1,"), "[\n  1,\n  ");
	}

	#[test]
	fn xml_is_indented_with_text_elements_on_one_line() {
		let text = r#"<?xml version="1.0"?><root a="x>y"><item id="1">one</item><item/><!-- c > d --><e></e><![CDATA[<raw>]]>tail</root>"#;
		assert_eq!(
			xml(text),
			"<?xml version=\"1.0\"?>\n<root a=\"x>y\">\n  <item id=\"1\">one</item>\n  <item/>\n  <!-- c > d -->\n  \
			 <e></e>\n  <![CDATA[<raw>]]>\n  tail\n</root>"
		);
		// Unclosed markup stays as text.
		assert_eq!(xml("<a><b"), "<a>\n  <b");
	}

	#[test]
	fn kinds_come_from_type_column_or_text() {
		assert_eq!(detect("xml", "x", "plain"), Some(Kind::Xml));
		assert_eq!(detect("nvarchar(max)", FOR_JSON, "[{\"a\""), Some(Kind::Json));
		assert_eq!(detect("nvarchar(max)", "doc", " {\"a\":1} "), Some(Kind::Json));
		assert_eq!(detect("nvarchar(max)", "doc", "<a/>"), Some(Kind::Xml));
		assert_eq!(detect("nvarchar(50)", "name", "Alice"), None);
		assert_eq!(detect("nvarchar(50)", "name", "<"), None);
	}
}
