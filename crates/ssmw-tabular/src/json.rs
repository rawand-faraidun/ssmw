//! JSON: a list of objects, one object on each line, or an object that has such a list in it. Numbers stay as they are
//! written (a browser's own reader would round long ones), and what is nested stays JSON.

use crate::Unreadable;

/// How deep values may be inside each other.
const DEEP: usize = 200;

struct Scan<'a> {
	text: &'a str,
	at: usize,
	line: u64,
}

impl<'a> Scan<'a> {
	fn fail<T>(&self, what: &'static str) -> Result<T, Unreadable> {
		Err(Unreadable::Json { line: self.line, what })
	}

	fn peek(&self) -> Option<u8> {
		self.text.as_bytes().get(self.at).copied()
	}

	fn skip_space(&mut self) {
		while let Some(b @ (b' ' | b'\t' | b'\r' | b'\n')) = self.peek() {
			self.line += u64::from(b == b'\n');
			self.at += 1;
		}
	}

	fn take(&mut self, wanted: u8) -> bool {
		self.skip_space();
		let there = self.peek() == Some(wanted);
		if there {
			self.at += 1;
		}
		there
	}

	/// A string, at its opening quote.
	fn string(&mut self) -> Result<String, Unreadable> {
		self.at += 1;
		let mut out = String::new();
		loop {
			let start = self.at;
			while self.peek().is_some_and(|b| b != b'"' && b != b'\\') {
				self.line += u64::from(self.peek() == Some(b'\n'));
				self.at += 1;
			}
			out.push_str(&self.text[start..self.at]);
			let Some(end) = self.peek() else {
				return self.fail("a text doesn't end");
			};
			self.at += 1;
			if end == b'"' {
				return Ok(out);
			}
			let Some(escaped) = self.peek() else {
				return self.fail("a text doesn't end");
			};
			self.at += 1;
			out.push(match escaped {
				b'n' => '\n',
				b'r' => '\r',
				b't' => '\t',
				b'b' => '\u{8}',
				b'f' => '\u{c}',
				b'"' | b'\\' | b'/' => char::from(escaped),
				b'u' => self.unicode()?,
				_ => return self.fail("an unknown escape in a text"),
			});
		}
	}

	fn four(&mut self) -> Option<u32> {
		let digits = self.text.get(self.at..self.at + 4)?;
		let code = digits
			.bytes()
			.all(|b| b.is_ascii_hexdigit())
			.then(|| u32::from_str_radix(digits, 16).ok())??;
		self.at += 4;
		Some(code)
	}

	/// After `\u`; half a pair becomes the replacement character.
	fn unicode(&mut self) -> Result<char, Unreadable> {
		let Some(first) = self.four() else {
			return self.fail("an unknown escape in a text");
		};
		if (0xD800..0xDC00).contains(&first) && self.text[self.at..].starts_with("\\u") {
			let back = self.at;
			self.at += 2;
			if let Some(second) = self.four().filter(|s| (0xDC00..0xE000).contains(s)) {
				let code = 0x1_0000 + ((first - 0xD800) << 10) + (second - 0xDC00);
				return Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
			}
			self.at = back;
		}
		Ok(char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER))
	}

	/// A number or a word; the text of it.
	fn word(&mut self) -> Result<&'a str, Unreadable> {
		let start = self.at;
		while self
			.peek()
			.is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
		{
			self.at += 1;
		}
		let word = &self.text[start..self.at];
		let number = word.starts_with(|c: char| c == '-' || c.is_ascii_digit()) && word.parse::<f64>().is_ok();
		if number || matches!(word, "true" | "false" | "null") {
			Ok(word)
		} else {
			self.fail("a value was expected")
		}
	}

	/// Passes over a value.
	fn pass(&mut self, depth: usize) -> Result<(), Unreadable> {
		if depth > DEEP {
			return self.fail("values are too deep inside each other");
		}
		self.skip_space();
		match self.peek() {
			Some(b'"') => self.string().map(|_| ()),
			Some(b'{') => self.each_key(|scan, _| scan.pass(depth + 1)),
			Some(b'[') => self.each_item(|scan| scan.pass(depth + 1)),
			_ => self.word().map(|_| ()),
		}
	}

	/// An object, at its brace; `with` reads the value of each key.
	fn each_key(&mut self, mut with: impl FnMut(&mut Self, String) -> Result<(), Unreadable>) -> Result<(), Unreadable> {
		self.at += 1;
		if self.take(b'}') {
			return Ok(());
		}
		loop {
			self.skip_space();
			if self.peek() != Some(b'"') {
				return self.fail("a name was expected");
			}
			let key = self.string()?;
			if !self.take(b':') {
				return self.fail("a colon was expected");
			}
			with(self, key)?;
			if self.take(b'}') {
				return Ok(());
			}
			if !self.take(b',') {
				return self.fail("a comma was expected");
			}
		}
	}

	/// A list, at its bracket.
	fn each_item(&mut self, mut with: impl FnMut(&mut Self) -> Result<(), Unreadable>) -> Result<(), Unreadable> {
		self.at += 1;
		if self.take(b']') {
			return Ok(());
		}
		loop {
			with(self)?;
			if self.take(b']') {
				return Ok(());
			}
			if !self.take(b',') {
				return self.fail("a comma was expected");
			}
		}
	}

	/// A value as a field: a text without its quotes, anything nested as it is written.
	fn field(&mut self) -> Result<Option<String>, Unreadable> {
		self.skip_space();
		Ok(match self.peek() {
			Some(b'"') => Some(self.string()?),
			Some(b'{' | b'[') => {
				let start = self.at;
				self.pass(0)?;
				Some(self.text[start..self.at].to_owned())
			}
			_ => Some(self.word()?).filter(|w| *w != "null").map(str::to_owned),
		})
	}

	/// An object as a row.
	fn object(&mut self) -> Result<Vec<(String, Option<String>)>, Unreadable> {
		self.skip_space();
		if self.peek() != Some(b'{') {
			return self.fail("an object was expected");
		}
		let mut row = Vec::new();
		self.each_key(|scan, key| {
			let value = scan.field()?;
			row.push((key, value));
			Ok(())
		})?;
		Ok(row)
	}
}

/// Reads every object: the line it begins on, its names and values. `each` returns `false` to stop.
///
/// # Errors
/// What isn't JSON, or has no list of objects.
pub fn read(text: &str, each: &mut impl FnMut(u64, Vec<(String, Option<String>)>) -> bool) -> Result<(), Unreadable> {
	let mut scan = Scan {
		text: text.strip_prefix('\u{feff}').unwrap_or(text),
		at: 0,
		line: 1,
	};
	scan.skip_space();
	match scan.peek() {
		None => Ok(()),
		Some(b'[') => list(&mut scan, each).map(|_| ()),
		Some(b'{') => {
			// Is there a list of objects in it? Otherwise it is the first of the rows.
			if let Some(start) = list_inside(&mut Scan { ..scan })? {
				(scan.at, scan.line) = start;
				return list(&mut scan, each).map(|_| ());
			}
			while scan.peek().is_some() {
				let line = scan.line;
				let row = scan.object()?;
				if !each(line, row) {
					return Ok(());
				}
				// Some write a comma between the lines.
				let _ = scan.take(b',');
				scan.skip_space();
			}
			Ok(())
		}
		Some(_) => scan.fail("a list of objects was expected"),
	}
}

/// The rows of a list. `false`: `each` had enough.
fn list(
	scan: &mut Scan<'_>,
	each: &mut impl FnMut(u64, Vec<(String, Option<String>)>) -> bool,
) -> Result<bool, Unreadable> {
	scan.at += 1;
	if scan.take(b']') {
		return Ok(true);
	}
	loop {
		scan.skip_space();
		let line = scan.line;
		let row = scan.object()?;
		if !each(line, row) {
			return Ok(false);
		}
		if scan.take(b']') {
			return Ok(true);
		}
		if !scan.take(b',') {
			return scan.fail("a comma was expected");
		}
	}
}

/// Where the first list of objects of an object begins, when the object is all there is.
fn list_inside(scan: &mut Scan<'_>) -> Result<Option<(usize, u64)>, Unreadable> {
	let mut found = None;
	scan.each_key(|scan, _| {
		scan.skip_space();
		let here = (scan.at, scan.line);
		if found.is_none() && scan.peek() == Some(b'[') {
			let mut inside = Scan { ..*scan };
			inside.at += 1;
			inside.skip_space();
			if inside.peek() == Some(b'{') {
				found = Some(here);
			}
		}
		scan.pass(0)
	})?;
	scan.skip_space();
	Ok(found.filter(|_| scan.peek().is_none()))
}

#[cfg(test)]
mod tests {
	use proptest::prelude::*;

	use super::*;

	type Read = Vec<(u64, Vec<(String, Option<String>)>)>;

	fn all(text: &str) -> Result<Read, Unreadable> {
		let mut rows = Vec::new();
		read(text, &mut |line, row| {
			rows.push((line, row));
			true
		})?;
		Ok(rows)
	}

	fn row(pairs: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
		pairs
			.iter()
			.map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned)))
			.collect()
	}

	#[test]
	fn a_list_lines_and_a_list_inside() {
		let one = row(&[("id", Some("12345678901234567890")), ("n", Some("a\"\u{e9}\u{1f600}"))]);
		let two = row(&[("id", None), ("x", Some("[1, {\"y\": 2}]")), ("ok", Some("true"))]);
		let first = r#"{"id": 12345678901234567890, "n": "a\"\u00e9\ud83d\ude00"}"#;
		let second = r#"{"id": null, "x": [1, {"y": 2}], "ok": true}"#;
		let wanted = vec![(1, one), (2, two)];
		assert_eq!(all(&format!("[{first},\n{second}]")), Ok(wanted.clone()));
		assert_eq!(all(&format!("{first}\n{second}\n")), Ok(wanted.clone()));
		assert_eq!(
			all(&format!(
				"{{\"count\": 2, \"rows\": [{first},\n{second}], \"next\": []}}"
			)),
			Ok(wanted)
		);
		assert_eq!(all(" [] "), Ok(vec![]));
		assert_eq!(all(""), Ok(vec![]));
	}

	#[test]
	fn mistakes_have_their_line() {
		assert_eq!(
			all("[{\"a\": 1},\n{\"a\": }]"),
			Err(Unreadable::Json {
				line: 2,
				what: "a value was expected"
			})
		);
		assert!(all("[1, 2]").is_err());
		assert!(all("{\"a\": \"x").is_err());
		assert!(all(&format!("[{{\"a\": {}", "[".repeat(100_000))).is_err());
	}

	proptest! {
		#[test]
		fn nothing_panics(text in "[\\[\\]{}\":,\\\\u0-9a-f\n .-]{0,80}") {
			let _ = all(&text);
		}
	}
}
