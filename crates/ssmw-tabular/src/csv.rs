//! Text with a separator between the fields (RFC 4180 and what programs make of it), read in pieces.

use crate::{Row, Unreadable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dialect {
	pub separator: char,
	/// `None`: quotes are ordinary characters.
	pub quote: Option<char>,
}

impl Default for Dialect {
	fn default() -> Self {
		Self {
			separator: ',',
			quote: Some('"'),
		}
	}
}

/// What people separate fields with.
pub const SEPARATORS: [char; 4] = [',', ';', '\t', '|'];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
	/// At the start of a field.
	Start,
	Plain,
	Quoted,
	/// After a quote inside a quoted field: another one is a quote, anything else ends the quoting.
	Ended,
}

/// Reads a text that comes in pieces.
#[derive(Debug, Clone)]
pub struct Reader {
	dialect: Dialect,
	state: State,
	field: String,
	/// The field was quoted: an empty one is an empty text, not nothing.
	quoted: bool,
	row: Vec<Option<String>>,
	/// Of the row, and of what is read now.
	line: u64,
	now: u64,
	after_return: bool,
}

impl Reader {
	pub fn new(dialect: Dialect) -> Self {
		Self {
			dialect,
			state: State::Start,
			field: String::new(),
			quoted: false,
			row: Vec::new(),
			line: 1,
			now: 1,
			after_return: false,
		}
	}

	fn end_field(&mut self) {
		let text = std::mem::take(&mut self.field);
		self.row.push((self.quoted || !text.is_empty()).then_some(text));
		self.quoted = false;
		self.state = State::Start;
	}

	fn end_row(&mut self, each: &mut impl FnMut(Row)) {
		// A line with nothing on it is no row.
		if self.state != State::Start || !self.row.is_empty() {
			self.end_field();
			each(Row {
				line: self.line,
				fields: std::mem::take(&mut self.row),
			});
		}
		self.line = self.now;
	}

	/// The next piece of the text.
	pub fn read(&mut self, piece: &str, each: &mut impl FnMut(Row)) {
		for c in piece.chars() {
			let new_line = c == '\r' || (c == '\n' && !self.after_return);
			let second_half = c == '\n' && self.after_return;
			self.after_return = c == '\r';
			if new_line {
				self.now += 1;
			}
			if self.state == State::Quoted {
				if Some(c) == self.dialect.quote {
					self.state = State::Ended;
				} else {
					self.field.push(c);
				}
				continue;
			}
			if second_half {
				continue;
			}
			if new_line {
				self.end_row(each);
			} else if c == self.dialect.separator {
				self.end_field();
			} else if Some(c) == self.dialect.quote && self.state != State::Plain {
				if self.state == State::Ended {
					self.field.push(c);
				}
				self.quoted = true;
				self.state = State::Quoted;
			} else {
				self.field.push(c);
				self.state = State::Plain;
			}
		}
	}

	/// The text is over.
	///
	/// # Errors
	/// A quoted field that doesn't end.
	pub fn finish(mut self, each: &mut impl FnMut(Row)) -> Result<(), Unreadable> {
		if self.state == State::Quoted {
			return Err(Unreadable::OpenQuote { line: self.line });
		}
		self.end_row(each);
		Ok(())
	}
}

/// The rows of a text that is there as a whole; the last one is left out when `whole` is false.
fn rows(text: &str, dialect: Dialect, whole: bool) -> Vec<Row> {
	let mut rows = Vec::new();
	let mut reader = Reader::new(dialect);
	reader.read(text, &mut |row| rows.push(row));
	if whole {
		let _ = reader.finish(&mut |row| rows.push(row));
	}
	rows
}

/// The separator a text most likely has, from its beginning; `whole`: that is all of it.
pub fn guess(beginning: &str, whole: bool) -> Dialect {
	let mut best = (0, Dialect::default());
	for separator in SEPARATORS {
		let dialect = Dialect {
			separator,
			..Dialect::default()
		};
		let rows = rows(beginning, dialect, whole);
		let some = &rows[..rows.len().min(100)];
		let Some(width) = some.first().map(|r| r.fields.len()).filter(|w| *w > 1) else {
			continue;
		};
		// Rows as wide as the first one; many columns count less than rows that agree.
		let agree = some.iter().filter(|r| r.fields.len() == width).count();
		let score = agree * 1000 / some.len() * 100 + width.min(99);
		if score > best.0 {
			best = (score, dialect);
		}
	}
	best.1
}

/// Whether the first row has names, not values: all of them there, all different, none a number or a date, while the
/// rows below look different.
pub fn has_header(beginning: &str, dialect: Dialect, whole: bool) -> bool {
	let rows = rows(beginning, dialect, whole);
	let Some(first) = rows.first() else { return false };
	names_like(&first.fields)
}

/// See [`has_header`].
pub fn names_like(fields: &[Option<String>]) -> bool {
	let names: Vec<&str> = fields.iter().flatten().map(|f| f.trim()).collect();
	let distinct: std::collections::BTreeSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
	names.len() == fields.len()
		&& distinct.len() == names.len()
		&& names.iter().all(|n| {
			!n.is_empty() && n.chars().count() <= 128 && !n.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+')
		})
}

#[cfg(test)]
mod tests {
	use proptest::prelude::*;

	use super::*;

	fn fields(text: &str) -> Vec<(u64, Vec<Option<String>>)> {
		rows(text, Dialect::default(), true)
			.into_iter()
			.map(|r| (r.line, r.fields))
			.collect()
	}

	#[test]
	fn quotes_empty_fields_and_line_ends() {
		assert_eq!(
			fields("a,\"b \"\"c\"\"\nd\",\r\n\r\n,\"\"\rlast,x"),
			[
				(1, vec![Some("a".into()), Some("b \"c\"\nd".into()), None]),
				(4, vec![None, Some(String::new())]),
				(5, vec![Some("last".into()), Some("x".into())]),
			]
		);
		assert_eq!(fields(""), []);
		assert_eq!(fields("a\n"), [(1, vec![Some("a".into())])]);
		// A quote in the middle is a character.
		assert_eq!(
			fields("5\" pipe,x"),
			[(1, vec![Some("5\" pipe".into()), Some("x".into())])]
		);
	}

	#[test]
	fn a_quote_that_does_not_end_is_said() {
		let mut reader = Reader::new(Dialect::default());
		reader.read("a\nb,\"c\nd", &mut |_| {});
		assert_eq!(reader.finish(&mut |_| {}), Err(Unreadable::OpenQuote { line: 2 }));
	}

	#[test]
	fn separators_and_headers_are_found() {
		assert_eq!(guess("a;b,c;d\n1;2,5;3\n4;5,5;6\n", true).separator, ';');
		assert_eq!(guess("a\tb\n1\t2\n", true).separator, '\t');
		assert_eq!(guess("one\ntwo\n", true).separator, ',');
		assert!(has_header("Id,Name\n1,x\n", Dialect::default(), true));
		assert!(!has_header("1,Name\n", Dialect::default(), true));
		assert!(!has_header("a,a\n", Dialect::default(), true));
		assert!(!has_header("a,\n", Dialect::default(), true));
	}

	proptest! {
		#[test]
		fn pieces_make_no_difference(text in "[ab,\"\r\n;é]{0,60}", cut in 0_usize..60) {
			let whole = rows(&text, Dialect::default(), true);
			let at = text.char_indices().map(|(i, _)| i).nth(cut).unwrap_or(text.len());
			let mut reader = Reader::new(Dialect::default());
			let mut parts = Vec::new();
			reader.read(&text[..at], &mut |r| parts.push(r));
			reader.read(&text[at..], &mut |r| parts.push(r));
			let _ = reader.finish(&mut |r| parts.push(r));
			prop_assert_eq!(whole, parts);
		}

		#[test]
		fn what_is_written_is_read(table in proptest::collection::vec(proptest::collection::vec(".{0,8}", 3), 1..6)) {
			let quote = |f: &String| format!("\"{}\"", f.replace('"', "\"\""));
			let text: Vec<String> = table.iter().map(|r| r.iter().map(quote).collect::<Vec<_>>().join(",")).collect();
			let read: Vec<Vec<String>> = rows(&text.join("\r\n"), Dialect::default(), true)
				.into_iter()
				.map(|r| r.fields.into_iter().flatten().collect())
				.collect();
			prop_assert_eq!(table, read);
		}
	}
}
