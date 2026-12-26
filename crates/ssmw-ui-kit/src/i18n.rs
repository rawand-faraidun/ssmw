//! Texts in the user's language. The English text in the code is the key: `t!("Back up now")` gives the translation
//! from the language's file (`apps/ui/www/locales/<tag>.json`), or the English when there is none. So a text needs no
//! name, the code stays readable, and a new language is one file (`cargo xtask locales` finds the texts).
//!
//! - `t!("Filter sessions")` → `&'static str`
//! - `t!("Connect to {server}", server = name)` → `String`
//! - `tn!(count, "{n} row", "{n} rows")` → `String`, in the language's own plural forms
//! - `n!("File")` marks a text in a `const`; [`tr`] translates it where it is shown.

use std::collections::BTreeMap;
use std::fmt::{Display, Write as _};
use std::sync::OnceLock;

/// A translated text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Text {
	One(&'static str),
	/// By CLDR plural category (`one`, `few`, `other`, …).
	Plural(BTreeMap<String, &'static str>),
}

/// The plural category of a number in the language.
pub type Category = fn(f64) -> String;

/// A language other than English.
#[derive(Debug)]
pub struct Words {
	pub texts: BTreeMap<&'static str, Text>,
	pub category: Category,
	/// Written from right to left.
	pub rtl: bool,
}

static WORDS: OnceLock<Words> = OnceLock::new();

/// Sets the language of every text from now on. Once, before anything is drawn: changing it reloads the page.
pub fn speak(words: Words) {
	let _ = WORDS.set(words);
}

/// The translation of an English text.
#[must_use]
pub fn tr(english: &'static str) -> &'static str {
	tr_dyn(english).unwrap_or(english)
}

/// The translation of a text that isn't in this program, like a folder's name from the server.
#[must_use]
pub fn tr_dyn(english: &str) -> Option<&'static str> {
	match WORDS.get()?.texts.get(english)? {
		Text::One(text) => Some(*text),
		Text::Plural(forms) => forms.get("other").copied(),
	}
}

/// A text another crate made (`Choose the folder the backups go to.`), maybe with values in it: those are found by the
/// key they were filled into. As it is when nothing matches. `cargo xtask locales` knows the functions these come from.
#[must_use]
pub fn known(text: &str) -> String {
	let Some(words) = WORDS.get() else {
		return text.to_owned();
	};
	if let Some(translated) = tr_dyn(text) {
		return translated.to_owned();
	}
	words
		.texts
		.iter()
		.filter(|(key, _)| key.contains('{'))
		.filter_map(|(key, translated)| match translated {
			Text::One(t) => Some((fixed_letters(key), *t, values_of(key, text)?)),
			Text::Plural(_) => None,
		})
		// Enough of the text itself must be there: `{0}: {1}` fits nearly everything.
		.filter(|(fixed, ..)| *fixed >= 8)
		.max_by_key(|(fixed, ..)| *fixed)
		.map_or_else(
			|| text.to_owned(),
			|(_, translated, values)| {
				let values: Vec<(&str, &dyn Display)> = values.iter().map(|(n, v)| (*n, v as &dyn Display)).collect();
				fill(translated, &values)
			},
		)
}

/// How much of a key isn't placeholders.
fn fixed_letters(key: &str) -> usize {
	let mut inside = false;
	key
		.chars()
		.filter(|c| {
			match c {
				'{' => inside = true,
				'}' => inside = false,
				_ => return !inside && c.is_alphabetic(),
			}
			false
		})
		.count()
}

/// The values `key` was filled with to give `text`, if it was.
fn values_of<'a>(key: &'a str, text: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
	let mut parts = key.split('{');
	let mut rest = text.strip_prefix(parts.next()?)?;
	let mut values = Vec::new();
	for part in parts {
		let (name, after) = part.split_once('}')?;
		let end = if after.is_empty() {
			rest.len()
		} else {
			rest.find(after)?
		};
		values.push((name, &rest[..end]));
		rest = &rest[end + after.len()..];
	}
	rest.is_empty().then_some(values)
}

/// The form for `n` things. `other` is the key.
#[must_use]
pub fn plural(n: f64, one: &'static str, other: &'static str) -> &'static str {
	#[allow(clippy::float_cmp, reason = "whole numbers")]
	let english = if n == 1.0 { one } else { other };
	let Some(words) = WORDS.get() else {
		return english;
	};
	match words.texts.get(other) {
		Some(Text::One(text)) => text,
		Some(Text::Plural(forms)) => forms
			.get((words.category)(n).as_str())
			.or_else(|| forms.get("other"))
			.copied()
			.unwrap_or(english),
		None => english,
	}
}

/// Puts the values in: `{name}` by name. A name the text doesn't have is left out, an unknown one stays as written.
/// From right to left each value is isolated, so that `72 MB` or a path keeps its own order inside the sentence.
#[must_use]
pub fn fill(text: &str, values: &[(&str, &dyn Display)]) -> String {
	put_in(text, values, rtl())
}

fn put_in(text: &str, values: &[(&str, &dyn Display)], isolate: bool) -> String {
	let mut out = String::with_capacity(text.len() + 16);
	let mut rest = text;
	while let Some(start) = rest.find('{') {
		out.push_str(&rest[..start]);
		rest = &rest[start..];
		let end = rest.find('}').map_or(rest.len(), |e| e + 1);
		let name = rest[..end].trim_matches(['{', '}']);
		match values.iter().find(|(n, _)| *n == name) {
			Some((_, value)) => {
				let _ = if isolate {
					write!(out, "\u{2068}{value}\u{2069}")
				} else {
					write!(out, "{value}")
				};
			}
			None => out.push_str(&rest[..end]),
		}
		rest = &rest[end..];
	}
	out.push_str(rest);
	out
}

/// Whether the page runs from right to left (Kurdish, Arabic).
#[must_use]
pub fn rtl() -> bool {
	WORDS.get().is_some_and(|words| words.rtl)
}

/// The key as a page from left to right has it: there, Right goes on to what comes next; here, Left does.
#[must_use]
pub fn toward(key: &str) -> &str {
	match key {
		"ArrowLeft" if rtl() => "ArrowRight",
		"ArrowRight" if rtl() => "ArrowLeft",
		other => other,
	}
}

/// The edge a line of text starts at, `by` pixels further in.
#[must_use]
pub fn start_edge(rect: &web_sys::DomRect, by: f64) -> f64 {
	if rtl() { rect.right() - by } else { rect.left() + by }
}

/// Something that can be counted.
pub trait Count: Copy + Display {
	fn count(self) -> f64;
}

macro_rules! count {
	($($number:ty),+) => {
		$(impl Count for $number {
			#[allow(clippy::cast_precision_loss, clippy::cast_lossless, reason = "only its plural form is asked for")]
			fn count(self) -> f64 {
				self as f64
			}
		})+
	};
}
count!(u8, u16, u32, u64, usize, i32, i64);

/// A text in the user's language; `{name}`s are filled from `name = value`.
#[macro_export]
macro_rules! t {
	($text:literal $(,)?) => { $crate::i18n::tr($text) };
	($text:literal, $($name:tt = $value:expr),+ $(,)?) => {
		$crate::i18n::fill($crate::i18n::tr($text), &[$((stringify!($name), &$value as &dyn ::core::fmt::Display)),+])
	};
}

/// A text about a number of things: `tn!(count, "{n} row", "{n} rows")`.
#[macro_export]
macro_rules! tn {
	($count:expr, $one:literal, $other:literal $(, $name:tt = $value:expr)* $(,)?) => {{
		let n = $count;
		$crate::i18n::fill(
			$crate::i18n::plural($crate::i18n::Count::count(n), $one, $other),
			&[("n", &n as &dyn ::core::fmt::Display) $(, (stringify!($name), &$value as &dyn ::core::fmt::Display))*],
		)
	}};
}

/// Marks a text that is translated later, with [`tr`].
#[macro_export]
macro_rules! n {
	($text:literal) => {
		$text
	};
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn english_needs_no_file() {
		let name = "Dev";
		assert_eq!(t!("Refresh"), "Refresh");
		assert_eq!(t!("Open {name} in {0}", 0 = 3, name = name), "Open Dev in 3");
		assert_eq!(tn!(1_usize, "{n} row", "{n} rows"), "1 row");
		assert_eq!(
			tn!(2_u64, "{n} row of {table}", "{n} rows of {table}", table = "T"),
			"2 rows of T"
		);
	}

	#[test]
	fn values_are_put_in_once() {
		// A value that looks like a placeholder stays what it is.
		assert_eq!(fill("{a} and {b}", &[("a", &"{b}"), ("b", &"2")]), "{b} and 2");
		assert_eq!(fill("{who} {", &[]), "{who} {");
		assert_eq!(put_in("{n} لە", &[("n", &"72 MB")], true), "\u{2068}72 MB\u{2069} لە");
	}

	#[test]
	fn values_are_found_again() {
		let key = "SQL Server {name} edition can't {0}.";
		assert_eq!(
			values_of(key, "SQL Server Web edition can't encrypt."),
			Some(vec![("name", "Web"), ("0", "encrypt")])
		);
		assert_eq!(values_of(key, "SQL Server Web edition can."), None);
		assert_eq!(
			values_of("No more {what}", "No more pages"),
			Some(vec![("what", "pages")])
		);
		assert_eq!((fixed_letters("{0}: {1}"), fixed_letters("No {0} here")), (0, 6));
	}
}
