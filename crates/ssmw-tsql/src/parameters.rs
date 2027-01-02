//! The defaults of a module's parameters, read from its definition: SQL Server keeps them nowhere else
//! (`sys.parameters.has_default_value` is only true for CLR modules).

use crate::lexer::{Token, TokenKind, tokenize};
use crate::quote_string;

/// The significant tokens of a definition.
struct Reader<'a> {
	src: &'a str,
	tokens: std::iter::Peekable<Box<dyn Iterator<Item = Token> + 'a>>,
}

impl<'a> Reader<'a> {
	fn new(src: &'a str) -> Self {
		let tokens: Box<dyn Iterator<Item = Token>> = Box::new(tokenize(src).filter(|t| !t.kind.is_trivia()));
		Self {
			src,
			tokens: tokens.peekable(),
		}
	}

	fn next(&mut self) -> Option<(TokenKind, &'a str)> {
		let src = self.src;
		self.tokens.next().map(|t| (t.kind, t.text(src)))
	}

	fn next_is(&mut self, text: &str) -> bool {
		let src = self.src;
		self
			.tokens
			.peek()
			.is_some_and(|t| t.text(src).eq_ignore_ascii_case(text))
	}

	/// Takes the next token when it is `text`.
	fn take(&mut self, text: &str) -> bool {
		let is = self.next_is(text);
		if is {
			self.tokens.next();
		}
		is
	}

	/// The constant after `=`, as an expression: a word (`= abc`) means a string there.
	fn default(&mut self) -> Option<String> {
		let mut sign = "";
		loop {
			let (kind, text) = self.next()?;
			return match kind {
				TokenKind::Operator if matches!(text, "-" | "+") && sign.is_empty() => {
					sign = text;
					continue;
				}
				TokenKind::Number => Some(format!("{sign}{text}")),
				TokenKind::Word if text.eq_ignore_ascii_case("null") => Some("NULL".to_owned()),
				TokenKind::Binary | TokenKind::String { terminated: true, .. } => Some(text.to_owned()),
				TokenKind::Word => Some(quote_string(text)),
				TokenKind::QuotedIdent { terminated: true } => {
					let close = if text.starts_with('[') { "]" } else { "\"" };
					Some(quote_string(&text[1..text.len() - 1].replace(&close.repeat(2), close)))
				}
				_ => None,
			};
		}
	}
}

/// The parameters of `CREATE PROCEDURE` or `CREATE FUNCTION` that have a default, with it: the name with its `@`, and
/// a constant that can be used as an expression. `None` when the text is something else.
pub fn parameter_defaults(definition: &str) -> Option<Vec<(String, String)>> {
	let mut r = Reader::new(definition);
	loop {
		let (kind, text) = r.next()?;
		if kind == TokenKind::Word
			&& ["proc", "procedure", "function"]
				.iter()
				.any(|w| text.eq_ignore_ascii_case(w))
		{
			break;
		}
	}
	// Its name, and the number of a numbered procedure.
	r.next()?;
	while r.take(".") {
		r.next()?;
	}
	if r.take(";") {
		r.next()?;
	}
	r.take("(");
	let mut found = Vec::new();
	while r.tokens.peek().is_some_and(|t| t.kind == TokenKind::Variable) {
		let (_, name) = r.next()?;
		r.take("AS");
		let mut depth = 0_usize;
		loop {
			if depth == 0 && ["AS", "WITH", "FOR", "RETURNS"].iter().any(|w| r.next_is(w)) {
				return Some(found);
			}
			match r.next() {
				Some((_, "(")) => depth += 1,
				Some((_, ")")) if depth > 0 => depth -= 1,
				Some((_, ",")) if depth == 0 => break,
				Some((_, "=")) if depth == 0 => found.extend(r.default().map(|value| (name.to_owned(), value))),
				None | Some((_, ")")) => return Some(found),
				Some(_) => {}
			}
		}
	}
	Some(found)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn defaults(sql: &str) -> Vec<(String, String)> {
		parameter_defaults(sql).expect("a module")
	}

	fn of(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
		pairs.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect()
	}

	#[test]
	fn constants_of_every_kind() {
		let sql = "-- @not int = 1\nCREATE OR ALTER PROCEDURE [sales].[usp x];1\n\t@a int = 5, @b AS decimal(10, 2) = -1.5,\n\
		           \t@c nvarchar(max) = N'it''s, (fine)' OUTPUT, @d dbo.Lines READONLY, @e varbinary(8) = 0x0A /* = 3 */,\n\
		           \t@f int = null, @g varchar(10) = yes, @h varchar(10) = [a]]b], @i money = - $3, @j int NOT NULL = 7\n\
		           WITH RECOMPILE\nAS\nDECLARE @z int = 9;";
		assert_eq!(
			defaults(sql),
			of(&[
				("@a", "5"),
				("@b", "-1.5"),
				("@c", "N'it''s, (fine)'"),
				("@e", "0x0A"),
				("@f", "NULL"),
				("@g", "N'yes'"),
				("@h", "N'a]b'"),
				("@i", "-$3"),
				("@j", "7"),
			])
		);
	}

	#[test]
	fn the_body_is_not_the_header() {
		assert_eq!(defaults("create proc p as declare @x int = 5, @y int = 6"), of(&[]));
		assert_eq!(
			defaults("CREATE FUNCTION f() RETURNS int AS BEGIN DECLARE @x int = 5; RETURN @x END"),
			of(&[])
		);
		assert_eq!(
			defaults("CREATE FUNCTION f(@Top int = 10) RETURNS @r TABLE (id int DEFAULT (1)) AS BEGIN RETURN END"),
			of(&[("@Top", "10")])
		);
		assert_eq!(
			defaults("CREATE PROC p (@a int, @b int = 2) AS SELECT @c = 1"),
			of(&[("@b", "2")])
		);
		assert_eq!(parameter_defaults("CREATE VIEW v AS SELECT 1 AS a"), None);
		// Cut off or broken: what was read until there.
		assert_eq!(defaults("CREATE PROC p @a int = 1, @b int ="), of(&[("@a", "1")]));
	}
}
