/// Maximum length of a SQL Server identifier (`sysname`).
pub const MAX_IDENT_LEN: usize = 128;

/// Why a value could not be quoted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QuoteError {
	#[error("identifier is empty")]
	Empty,
	#[error("identifier is longer than {MAX_IDENT_LEN} characters")]
	TooLong,
	#[error("identifier contains a NUL character")]
	Nul,
}

/// Quotes an identifier with brackets, exactly like T-SQL `QUOTENAME(name)`: `]` is doubled.
///
/// Text safe inside a `-- …` line comment: line breaks (and every other control character, NEL, LINE / PARAGRAPH
/// SEPARATOR) become spaces. A name in brackets may contain a line break; inside a comment it would end the comment and
/// the rest of the name would run as T-SQL (or a `GO` line would start a new batch).
pub fn comment_text(text: &str) -> String {
	text
		.chars()
		.map(|c| {
			if c.is_control() || matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}') {
				' '
			} else {
				c
			}
		})
		.collect()
}

/// This is the **only** sanctioned way to embed an identifier into SQL text built by SSMW.
pub fn quote_ident(name: &str) -> Result<String, QuoteError> {
	if name.is_empty() {
		return Err(QuoteError::Empty);
	}
	if name.chars().count() > MAX_IDENT_LEN {
		return Err(QuoteError::TooLong);
	}
	if name.contains('\0') {
		return Err(QuoteError::Nul);
	}
	let mut out = String::with_capacity(name.len() + 2);
	out.push('[');
	for c in name.chars() {
		if c == ']' {
			out.push(']');
		}
		out.push(c);
	}
	out.push(']');
	Ok(out)
}

/// Quotes a value as a Unicode string literal (`N'...'`), doubling single quotes.
///
/// Prefer query parameters; use this only inside generated scripts the user reviews.
pub fn quote_string(value: &str) -> String {
	let mut out = String::with_capacity(value.len() + 3);
	out.push_str("N'");
	for c in value.chars() {
		if c == '\'' {
			out.push('\'');
		}
		out.push(c);
	}
	out.push('\'');
	out
}

#[cfg(test)]
mod tests {

	#[test]
	fn comments_cannot_be_left() {
		assert_eq!(
			comment_text("x\nSELECT 1;--\r\nGO\n\u{2028}y\u{85}"),
			"x SELECT 1;--  GO  y "
		);
	}

	use super::*;

	#[test]
	fn quotes_like_quotename() {
		assert_eq!(quote_ident("Orders").as_deref(), Ok("[Orders]"));
		assert_eq!(quote_ident("we]ird").as_deref(), Ok("[we]]ird]"));
		assert_eq!(quote_ident("a b.c").as_deref(), Ok("[a b.c]"));
		assert_eq!(quote_ident("[x]").as_deref(), Ok("[[x]]]"));
	}

	#[test]
	fn enforces_sysname_limits() {
		assert_eq!(quote_ident(""), Err(QuoteError::Empty));
		assert_eq!(quote_ident(&"x".repeat(129)), Err(QuoteError::TooLong));
		assert!(quote_ident(&"é".repeat(128)).is_ok());
		assert_eq!(quote_ident("a\0b"), Err(QuoteError::Nul));
	}

	#[test]
	fn quotes_strings() {
		assert_eq!(quote_string("O'Brien"), "N'O''Brien'");
		assert_eq!(quote_string(""), "N''");
	}
}
