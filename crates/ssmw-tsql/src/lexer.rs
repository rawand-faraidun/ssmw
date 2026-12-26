//! Zero-copy T-SQL lexer.
//!
//! Every byte of the input belongs to exactly one token and tokens are contiguous, so concatenating the token texts
//! reproduces the input. The lexer never fails: unterminated strings, identifiers and comments run to the end of the
//! input and say so, and characters that start nothing become single-character [`TokenKind::Unknown`] tokens.

use std::ops::Range;

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
	/// Spaces, tabs and line breaks.
	Whitespace,
	/// `-- …` up to (not including) the line break.
	LineComment,
	/// `/* … */`, nested like SQL Server.
	BlockComment { terminated: bool },
	/// Keyword or regular identifier, including `$action`-style pseudo columns.
	Word,
	/// `@name`.
	Variable,
	/// `@@name`.
	SystemVariable,
	/// `#temp` or `##global`.
	TempName,
	/// `[name]` (`]]` escapes) or `"name"` (`""` escapes).
	QuotedIdent { terminated: bool },
	/// `'text'` or `N'text'` (`''` escapes).
	String { national: bool, terminated: bool },
	/// Integer, decimal, float (`1.5e3`) or money (`$12.50`).
	Number,
	/// `0x0A1B`.
	Binary,
	/// SQLCMD scripting variable `$(name)`.
	SqlcmdVar { terminated: bool },
	/// `=`, `<>`, `+=`, `::`, …
	Operator,
	/// `,` `;` `(` `)` `.`
	Punct,
	/// A character that starts no token.
	Unknown,
}

impl TokenKind {
	/// Whitespace or a comment: no meaning to SQL Server.
	pub const fn is_trivia(self) -> bool {
		matches!(self, Self::Whitespace | Self::LineComment | Self::BlockComment { .. })
	}

	/// An unterminated string, quoted identifier, comment or SQLCMD variable.
	pub const fn is_unterminated(self) -> bool {
		matches!(
			self,
			Self::BlockComment { terminated: false }
				| Self::QuotedIdent { terminated: false }
				| Self::String { terminated: false, .. }
				| Self::SqlcmdVar { terminated: false }
		)
	}
}

/// A token: its kind and byte range in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
	pub kind: TokenKind,
	pub span: Range<usize>,
}

impl Token {
	/// The token's text in `source` (the string it was lexed from).
	pub fn text<'a>(&self, source: &'a str) -> &'a str {
		&source[self.span.clone()]
	}
}

/// Iterator over the tokens of `source`.
pub fn tokenize(source: &str) -> Lexer<'_> {
	Lexer { src: source, pos: 0 }
}

/// See [`tokenize`].
#[derive(Debug, Clone)]
pub struct Lexer<'a> {
	src: &'a str,
	pos: usize,
}

const TWO_CHAR_OPERATORS: [&str; 15] = [
	"<=", ">=", "<>", "!=", "!<", "!>", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "::",
];

fn ident_start(c: char) -> bool {
	c.is_alphabetic() || c == '_'
}

fn ident_continue(c: char) -> bool {
	c.is_alphanumeric() || matches!(c, '_' | '@' | '#' | '$')
}

impl Lexer<'_> {
	fn rest(&self) -> &str {
		&self.src[self.pos..]
	}

	fn peek(&self, n: usize) -> Option<char> {
		self.rest().chars().nth(n)
	}

	/// Advances past characters matching `f`.
	fn eat_while(&mut self, f: impl Fn(char) -> bool) {
		let len = self.rest().find(|c| !f(c)).unwrap_or(self.rest().len());
		self.pos += len;
	}

	/// Advances past a body closed by `close`, where a doubled `close` is an escaped one. Returns whether it closed.
	fn eat_delimited(&mut self, close: char) -> bool {
		loop {
			match self.rest().find(close) {
				None => {
					self.pos = self.src.len();
					return false;
				}
				Some(i) => {
					self.pos += i + close.len_utf8();
					if self.rest().starts_with(close) {
						self.pos += close.len_utf8();
					} else {
						return true;
					}
				}
			}
		}
	}

	fn block_comment(&mut self) -> TokenKind {
		self.pos += 2;
		let mut depth = 1_u32;
		while depth > 0 {
			let rest = self.rest();
			let open = rest.find("/*");
			let close = rest.find("*/");
			match (open, close) {
				(_, None) => {
					self.pos = self.src.len();
					return TokenKind::BlockComment { terminated: false };
				}
				(Some(o), Some(c)) if o < c => {
					self.pos += o + 2;
					depth += 1;
				}
				(_, Some(c)) => {
					self.pos += c + 2;
					depth -= 1;
				}
			}
		}
		TokenKind::BlockComment { terminated: true }
	}

	fn number(&mut self) {
		self.eat_while(|c| c.is_ascii_digit());
		if self.rest().starts_with('.') {
			self.pos += 1;
			self.eat_while(|c| c.is_ascii_digit());
		}
		// Like SQL Server, the exponent's digits may be missing: `1e` is a float, and `1eSELECT` is `1e` + `SELECT`.
		if self.rest().starts_with(['e', 'E']) {
			self.pos += 1;
			if self.rest().starts_with(['+', '-']) {
				self.pos += 1;
			}
			self.eat_while(|c| c.is_ascii_digit());
		}
	}

	fn next_kind(&mut self, c: char) -> TokenKind {
		let next = self.peek(1);
		match c {
			c if c.is_whitespace() => {
				self.eat_while(char::is_whitespace);
				TokenKind::Whitespace
			}
			'-' if next == Some('-') => {
				self.eat_while(|c| c != '\n' && c != '\r');
				TokenKind::LineComment
			}
			'/' if next == Some('*') => self.block_comment(),
			'[' => {
				self.pos += 1;
				TokenKind::QuotedIdent {
					terminated: self.eat_delimited(']'),
				}
			}
			'"' => {
				self.pos += 1;
				TokenKind::QuotedIdent {
					terminated: self.eat_delimited('"'),
				}
			}
			'\'' => {
				self.pos += 1;
				TokenKind::String {
					national: false,
					terminated: self.eat_delimited('\''),
				}
			}
			'N' | 'n' if next == Some('\'') => {
				self.pos += 2;
				TokenKind::String {
					national: true,
					terminated: self.eat_delimited('\''),
				}
			}
			'0' if matches!(next, Some('x' | 'X')) => {
				self.pos += 2;
				self.eat_while(|c| c.is_ascii_hexdigit());
				TokenKind::Binary
			}
			c if c.is_ascii_digit() => {
				self.number();
				TokenKind::Number
			}
			'.' if next.is_some_and(|n| n.is_ascii_digit()) => {
				self.number();
				TokenKind::Number
			}
			'$' | '@' => self.sigil(c, next),
			'#' => {
				self.pos += 1;
				self.eat_while(ident_continue);
				TokenKind::TempName
			}
			c if ident_start(c) => {
				self.eat_while(ident_continue);
				TokenKind::Word
			}
			',' | ';' | '(' | ')' | '.' => {
				self.pos += 1;
				TokenKind::Punct
			}
			_ => self.operator(c),
		}
	}

	/// Tokens starting with `$` (SQLCMD variable, money, `$action`) or `@` (variables).
	fn sigil(&mut self, c: char, next: Option<char>) -> TokenKind {
		match (c, next) {
			('$', Some('(')) => {
				self.pos += 2;
				// Variable names have no whitespace: an unclosed `$(` ends at the first space or line break.
				match self.rest().find([')', '\n', '\r', ' ', '\t']) {
					Some(i) if self.rest()[i..].starts_with(')') => {
						self.pos += i + 1;
						TokenKind::SqlcmdVar { terminated: true }
					}
					Some(i) => {
						self.pos += i;
						TokenKind::SqlcmdVar { terminated: false }
					}
					None => {
						self.pos = self.src.len();
						TokenKind::SqlcmdVar { terminated: false }
					}
				}
			}
			('$', Some(n)) if n.is_ascii_digit() || n == '.' => {
				self.pos += 1;
				self.number();
				TokenKind::Number
			}
			('$', Some(n)) if ident_start(n) => {
				self.pos += 1;
				self.eat_while(ident_continue);
				TokenKind::Word
			}
			('@', Some('@')) => {
				self.pos += 2;
				self.eat_while(ident_continue);
				TokenKind::SystemVariable
			}
			('@', Some(n)) if ident_continue(n) => {
				self.pos += 1;
				self.eat_while(ident_continue);
				TokenKind::Variable
			}
			_ => self.operator(c),
		}
	}

	fn operator(&mut self, c: char) -> TokenKind {
		if let Some(op) = TWO_CHAR_OPERATORS.iter().find(|op| self.rest().starts_with(*op)) {
			self.pos += op.len();
			return TokenKind::Operator;
		}
		self.pos += c.len_utf8();
		if "+-*/%=<>!&|^~:".contains(c) {
			TokenKind::Operator
		} else {
			TokenKind::Unknown
		}
	}
}

impl Iterator for Lexer<'_> {
	type Item = Token;

	fn next(&mut self) -> Option<Token> {
		let c = self.rest().chars().next()?;
		let start = self.pos;
		let kind = self.next_kind(c);
		Some(Token {
			kind,
			span: start..self.pos,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn kinds(src: &str) -> Vec<(TokenKind, &str)> {
		tokenize(src).map(|t| (t.kind, t.text(src))).collect()
	}

	fn significant(src: &str) -> Vec<(TokenKind, &str)> {
		kinds(src).into_iter().filter(|(k, _)| !k.is_trivia()).collect()
	}

	#[test]
	fn words_variables_and_temp_names() {
		use TokenKind::*;
		assert_eq!(
			significant("SELECT @x, @@ROWCOUNT, #t, ##g, $action, a_b$1"),
			vec![
				(Word, "SELECT"),
				(Variable, "@x"),
				(Punct, ","),
				(SystemVariable, "@@ROWCOUNT"),
				(Punct, ","),
				(TempName, "#t"),
				(Punct, ","),
				(TempName, "##g"),
				(Punct, ","),
				(Word, "$action"),
				(Punct, ","),
				(Word, "a_b$1"),
			]
		);
	}

	#[test]
	fn quoted_things_with_escapes() {
		let t = TokenKind::String {
			national: false,
			terminated: true,
		};
		let n = TokenKind::String {
			national: true,
			terminated: true,
		};
		let q = TokenKind::QuotedIdent { terminated: true };
		assert_eq!(
			significant("'it''s' N'ü' [a]]b] \"c\"\"d\""),
			vec![(t, "'it''s'"), (n, "N'ü'"), (q, "[a]]b]"), (q, "\"c\"\"d\"")]
		);
		assert_eq!(
			significant("'open"),
			vec![(
				TokenKind::String {
					national: false,
					terminated: false
				},
				"'open"
			)]
		);
		assert_eq!(
			significant("[open"),
			vec![(TokenKind::QuotedIdent { terminated: false }, "[open")]
		);
	}

	#[test]
	fn comments_nest() {
		let src = "/* a /* b */ c */x -- tail\ny";
		assert_eq!(
			kinds(src),
			vec![
				(TokenKind::BlockComment { terminated: true }, "/* a /* b */ c */"),
				(TokenKind::Word, "x"),
				(TokenKind::Whitespace, " "),
				(TokenKind::LineComment, "-- tail"),
				(TokenKind::Whitespace, "\n"),
				(TokenKind::Word, "y"),
			]
		);
		assert_eq!(
			kinds("/* /* */"),
			vec![(TokenKind::BlockComment { terminated: false }, "/* /* */")]
		);
	}

	#[test]
	fn numbers_and_binaries() {
		use TokenKind::*;
		assert_eq!(
			significant("1 1.5 .5 1. 1e3 2.5E-2 $12.50 0xFF 0x 1e"),
			vec![
				(Number, "1"),
				(Number, "1.5"),
				(Number, ".5"),
				(Number, "1."),
				(Number, "1e3"),
				(Number, "2.5E-2"),
				(Number, "$12.50"),
				(Binary, "0xFF"),
				(Binary, "0x"),
				(Number, "1e"),
			]
		);
	}

	#[test]
	fn operators_and_sqlcmd_variables() {
		use TokenKind::*;
		assert_eq!(
			significant("a<>b >= c += :: ~ $(Db) $(open"),
			vec![
				(Word, "a"),
				(Operator, "<>"),
				(Word, "b"),
				(Operator, ">="),
				(Word, "c"),
				(Operator, "+="),
				(Operator, "::"),
				(Operator, "~"),
				(SqlcmdVar { terminated: true }, "$(Db)"),
				(SqlcmdVar { terminated: false }, "$(open"),
			]
		);
	}

	#[test]
	fn unknown_characters_are_single_tokens() {
		assert_eq!(
			significant("a ` b"),
			vec![
				(TokenKind::Word, "a"),
				(TokenKind::Unknown, "`"),
				(TokenKind::Word, "b")
			]
		);
		assert_eq!(significant("@"), vec![(TokenKind::Unknown, "@")]);
	}
}
