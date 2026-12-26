//! A conservative T-SQL formatter: it only changes the whitespace between tokens and the case of keywords. Comments,
//! strings, quoted names and `GO` lines are kept as they are, so the formatted script means the same.

use crate::complete::{is_builtin_function, is_keyword};
use crate::lexer::{Token, TokenKind, tokenize};

/// Formatting choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOptions {
	pub uppercase_keywords: bool,
	/// One indentation level.
	pub indent: String,
}

impl Default for FormatOptions {
	fn default() -> Self {
		Self {
			uppercase_keywords: true,
			indent: "\t".to_owned(),
		}
	}
}

/// Keywords that start a new line (clause heads).
const LINE_STARTS: &[&str] = &[
	"SELECT",
	"FROM",
	"WHERE",
	"GROUP",
	"ORDER",
	"HAVING",
	"UNION",
	"EXCEPT",
	"INTERSECT",
	"INSERT",
	"UPDATE",
	"DELETE",
	"SET",
	"VALUES",
	"JOIN",
	"INNER",
	"LEFT",
	"RIGHT",
	"FULL",
	"CROSS",
	"OUTER",
	"BEGIN",
	"END",
	"DECLARE",
	"IF",
	"ELSE",
	"WHILE",
	"RETURN",
	"EXEC",
	"EXECUTE",
	"PRINT",
	"WITH",
	"MERGE",
	"USING",
	"WHEN",
	"OPTION",
	"CREATE",
	"ALTER",
	"DROP",
	"TRUNCATE",
	"OUTPUT",
	"OFFSET",
	"FETCH",
];

/// Words that continue the previous keyword on the same line (`LEFT JOIN`, `ORDER BY`, `UNION ALL`, …).
fn joins_previous(prev: &str, word: &str) -> bool {
	matches!(
		(prev, word),
		(
			"INNER" | "LEFT" | "RIGHT" | "FULL" | "CROSS" | "OUTER",
			"JOIN" | "OUTER" | "APPLY"
		) | ("GROUP" | "ORDER" | "PARTITION", "BY")
			| ("UNION", "ALL")
			| ("INSERT", "INTO")
			| ("DELETE", "FROM")
			| ("BEGIN" | "END", "TRY" | "CATCH" | "TRAN" | "TRANSACTION")
			| ("CREATE" | "ALTER", "OR")
			| ("OR", "ALTER")
			| ("WHEN", "MATCHED" | "NOT")
			| ("ELSE", "IF")
	)
}

fn is_function(word: &str) -> bool {
	is_builtin_function(word)
}

/// Whether `a` and `b` written without a space still lex as the same two tokens (`o.` + `0` would become `o` `.0`).
fn glues_safely(a: &str, b: &str) -> bool {
	let joined = format!("{a}{b}");
	let mut tokens = tokenize(&joined);
	let first = tokens.next();
	let second = tokens.next();
	tokens.next().is_none()
		&& first.is_some_and(|t| t.span.len() == a.len())
		&& second.is_some_and(|t| t.span.len() == b.len())
}

fn needs_space(prev: &Token, prev_text: &str, token: &Token, text: &str) -> bool {
	wants_space(prev, prev_text, token, text) || !glues_safely(prev_text, text)
}

/// Style: `a, b`, `f(x)`, `s.t`, `(x)`.
fn wants_space(prev: &Token, prev_text: &str, token: &Token, text: &str) -> bool {
	let punct = |t: &Token, s: &str| t.kind == TokenKind::Punct && t.span.len() == 1 && s.len() == 1;
	if punct(token, text) && matches!(text, "," | ";" | ")" | ".") {
		return false;
	}
	if punct(prev, prev_text) && matches!(prev_text, "(" | ".") {
		return false;
	}
	// `COUNT(*)`, `dbo.f(x)`: no space before a call's parenthesis.
	if text == "(" && matches!(prev.kind, TokenKind::Word | TokenKind::QuotedIdent { .. }) {
		return !is_function(prev_text) && is_keyword(prev_text);
	}
	true
}

/// Whether the SELECT list continues after keyword `upper` at parenthesis depth `depth`.
fn select_list_after(upper: &str, depth: usize, current: bool) -> bool {
	match upper {
		"SELECT" => depth == 0,
		"FROM" | "INTO" | "WHERE" | "GROUP" | "ORDER" | "HAVING" | "UNION" | "EXCEPT" | "INTERSECT" | "SET"
			if depth == 0 =>
		{
			false
		}
		_ => current,
	}
}

/// Formats `src`.
pub fn format(src: &str, options: &FormatOptions) -> String {
	let tokens: Vec<Token> = tokenize(src).collect();
	let mut out = String::with_capacity(src.len() + src.len() / 8);
	let mut depth: usize = 0; // parentheses
	let mut prev: Option<(Token, String)> = None;
	let mut prev_keyword = String::new();
	let mut in_select_list = false;
	let mut blank_lines = 0usize;
	// The previous token was a comma that begins its line (leading-comma style): no second line break after it.
	let mut comma_leads_line = false;

	let newline = |out: &mut String, depth: usize, extra: usize| {
		while out.ends_with([' ', '\t']) {
			out.pop();
		}
		if !out.is_empty() && !out.ends_with('\n') {
			out.push('\n');
		}
		for _ in 0..depth + extra {
			out.push_str(&options.indent);
		}
	};

	for token in &tokens {
		let raw = token.text(src);
		if token.kind == TokenKind::Whitespace {
			blank_lines = raw.matches('\n').count();
			continue;
		}
		let upper = raw.to_ascii_uppercase();
		let keyword = token.kind == TokenKind::Word && (is_keyword(raw) || is_function(raw));
		let text = if keyword && options.uppercase_keywords {
			upper.clone()
		} else {
			raw.to_owned()
		};

		// `GO` alone on its line stays a separator.
		let line_start = src[..token.span.start].rfind('\n').map_or(0, |n| n + 1);
		let go_line = token.kind == TokenKind::Word && upper == "GO" && src[line_start..token.span.start].trim().is_empty();

		match &prev {
			None => {}
			Some((p, _)) if p.kind == TokenKind::LineComment => newline(&mut out, depth, usize::from(in_select_list)),
			Some(_) if go_line => {
				newline(&mut out, 0, 0);
				depth = 0;
			}
			Some(_) if blank_lines >= 2 && depth == 0 => {
				newline(&mut out, 0, 0);
				out.push('\n');
			}
			Some((p, ptext)) => {
				let clause_head = keyword
					&& LINE_STARTS.contains(&upper.as_str())
					&& !joins_previous(&prev_keyword, &upper)
					&& ptext != "("
					&& p.kind != TokenKind::Operator;
				if clause_head {
					newline(&mut out, depth, 0);
				} else if in_select_list && depth == 0 && ptext == "," && p.kind == TokenKind::Punct && !comma_leads_line {
					newline(&mut out, depth, 1);
				} else if matches!(token.kind, TokenKind::BlockComment { .. }) && blank_lines > 0 {
					newline(&mut out, depth, 0);
				} else if needs_space(p, ptext, token, &text) {
					if blank_lines > 0 && token.kind == TokenKind::LineComment {
						newline(&mut out, depth, 0);
					} else {
						out.push(' ');
					}
				}
			}
		}
		blank_lines = 0;

		if keyword {
			in_select_list = select_list_after(&upper, depth, in_select_list);
			prev_keyword.clone_from(&upper);
		} else if token.kind != TokenKind::Punct {
			prev_keyword.clear();
		}
		match text.as_str() {
			"(" if token.kind == TokenKind::Punct => depth += 1,
			")" if token.kind == TokenKind::Punct => depth = depth.saturating_sub(1),
			_ => {}
		}
		if text == ";" && depth == 0 {
			in_select_list = false;
		}
		comma_leads_line = text == "," && out.trim_end_matches([' ', '\t']).ends_with('\n');
		out.push_str(&text);
		prev = Some((token.clone(), text));
	}
	// A script ending inside an unterminated comment or string keeps its end exactly.
	if tokens.last().is_some_and(|t| t.kind.is_unterminated()) {
		return out;
	}
	while out.ends_with([' ', '\t', '\n']) {
		out.pop();
	}
	out.push('\n');
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fmt(src: &str) -> String {
		format(src, &FormatOptions::default())
	}

	#[test]
	fn clauses_on_their_own_lines_and_keywords_upper() {
		assert_eq!(
			fmt("select a, b,c from dbo.t t left join dbo.u u on u.id=t.id where a > 1 order by b"),
			"SELECT a,\n\tb,\n\tc\nFROM dbo.t t\nLEFT JOIN dbo.u u ON u.id = t.id\nWHERE a > 1\nORDER BY b\n"
		);
	}

	#[test]
	fn calls_and_subqueries() {
		assert_eq!(
			fmt("select count(*), max(x) from (select x from t) as d"),
			"SELECT COUNT(*),\n\tMAX(x)\nFROM (SELECT x\n\tFROM t) AS d\n"
		);
	}

	#[test]
	fn comments_strings_and_go_survive() {
		let src = "select 'from x' -- keep me\n  , [where] /* note */ from t\nGO\nselect 1";
		assert_eq!(
			fmt(src),
			"SELECT 'from x' -- keep me\n\t, [where] /* note */\nFROM t\nGO\nSELECT 1\n"
		);
	}

	#[test]
	fn blank_lines_between_statements_are_kept() {
		assert_eq!(fmt("select 1;\n\n\nselect 2;"), "SELECT 1;\n\nSELECT 2;\n");
	}

	#[test]
	fn keeping_case_is_an_option() {
		let options = FormatOptions {
			uppercase_keywords: false,
			..FormatOptions::default()
		};
		assert_eq!(format("select 1 from t", &options), "select 1\nfrom t\n");
	}
}
