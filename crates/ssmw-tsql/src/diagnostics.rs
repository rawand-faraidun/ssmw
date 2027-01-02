//! Fast checks while typing: unclosed strings, quoted names, comments and parentheses (squiggles in the editor).
//! Everything else is SQL Server's to say (Parse / Execute).

use crate::lexer::{TokenKind, tokenize};

/// A problem in a byte range of the script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
	pub from: usize,
	pub to: usize,
	pub message: String,
}

/// Lexical problems of `src`, in order.
pub fn lexical(src: &str) -> Vec<Diagnostic> {
	let mut out = Vec::new();
	let mut open_parens: Vec<usize> = Vec::new();
	for token in tokenize(src) {
		let message = match token.kind {
			TokenKind::String { terminated: false, .. } => Some("This string isn't closed (missing ')."),
			TokenKind::QuotedIdent { terminated: false } => Some(if token.text(src).starts_with('[') {
				"This name isn't closed (missing ])."
			} else {
				"This name isn't closed (missing \")."
			}),
			TokenKind::BlockComment { terminated: false } => Some("This comment isn't closed (missing */)."),
			TokenKind::Punct if token.text(src) == "(" => {
				open_parens.push(token.span.start);
				None
			}
			TokenKind::Punct if token.text(src) == ")" => {
				if open_parens.pop().is_none() {
					Some("This ) has no matching (.")
				} else {
					None
				}
			}
			_ => None,
		};
		if let Some(message) = message {
			// Unclosed tokens run to the end of the script; underline only their first line.
			let line_end = src[token.span.start..]
				.find('\n')
				.map_or(token.span.end, |n| token.span.start + n);
			out.push(Diagnostic {
				from: token.span.start,
				to: line_end.min(token.span.end).max(token.span.start + 1).min(src.len()),
				message: message.to_owned(),
			});
		}
	}
	for start in open_parens {
		out.push(Diagnostic {
			from: start,
			to: start + 1,
			message: "This ( is never closed.".to_owned(),
		});
	}
	out.sort_by_key(|d| d.from);
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn messages(src: &str) -> Vec<(usize, &'static str)> {
		lexical(src)
			.into_iter()
			.map(|d| {
				(
					d.from,
					if d.message.contains("string") {
						"string"
					} else if d.message.contains("comment") {
						"comment"
					} else if d.message.contains("name") {
						"name"
					} else {
						"paren"
					},
				)
			})
			.collect()
	}

	#[test]
	fn clean_scripts_have_no_problems() {
		assert_eq!(lexical("SELECT f(1, (2)), 'it''s', [a]]b] /* c */ FROM t;"), []);
	}

	#[test]
	fn unclosed_things_are_found() {
		assert_eq!(messages("SELECT 'abc\nFROM t"), vec![(7, "string")]);
		assert_eq!(messages("SELECT [abc"), vec![(7, "name")]);
		assert_eq!(messages("/* x"), vec![(0, "comment")]);
		assert_eq!(messages("SELECT (1"), vec![(7, "paren")]);
		assert_eq!(messages("SELECT 1)"), vec![(8, "paren")]);
		let d = &lexical("SELECT 'abc\nmore")[0];
		assert_eq!((d.from, d.to), (7, 11), "first line only");
	}
}
