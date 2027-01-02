//! Excel workbooks (`.xlsx`): the parts of the zip, the sheets, and their rows as text. Dates come out as
//! `2026-01-31T13:45:00`, whatever the workbook shows. Unpacking is the caller's: browsers can do it themselves.

use std::collections::HashMap;

use crate::{Row, Unreadable};

/// A file inside the workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
	pub name: String,
	/// Packed with deflate; otherwise it is there as it is.
	pub deflated: bool,
	/// Where its bytes are in the workbook.
	pub start: usize,
	pub packed: usize,
	pub size: usize,
}

/// Most bytes of one part once unpacked: a page has no room for more.
pub const MOST: usize = 1 << 30;
/// Excel's own limit.
const COLUMNS: usize = 16_384;

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
	Some(usize::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
	usize::try_from(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).ok()
}

/// What is in the zip.
///
/// # Errors
/// It isn't one, or one that is encrypted or too large.
pub fn entries(bytes: &[u8]) -> Result<Vec<Entry>, Unreadable> {
	if !bytes.starts_with(b"PK\x03\x04") {
		return Err(Unreadable::NotAWorkbook);
	}
	// The end is within the last 64 KiB: after it comes only a comment.
	let from = bytes.len().saturating_sub(65_557);
	let end = bytes[from..]
		.windows(4)
		.rposition(|w| w == b"PK\x05\x06")
		.ok_or(Unreadable::Damaged)?
		+ from;
	let read = || -> Option<Result<Vec<Entry>, Unreadable>> {
		let count = u16_at(bytes, end + 10)?;
		let mut at = u32_at(bytes, end + 16)?;
		let mut out = Vec::new();
		for _ in 0..count {
			if bytes.get(at..at + 4)? != b"PK\x01\x02" {
				return None;
			}
			let (flags, method) = (u16_at(bytes, at + 8)?, u16_at(bytes, at + 10)?);
			let (packed, size) = (u32_at(bytes, at + 20)?, u32_at(bytes, at + 24)?);
			let lengths = (
				u16_at(bytes, at + 28)?,
				u16_at(bytes, at + 30)?,
				u16_at(bytes, at + 32)?,
			);
			let local = u32_at(bytes, at + 42)?;
			let name = String::from_utf8_lossy(bytes.get(at + 46..at + 46 + lengths.0)?).into_owned();
			if flags & 1 == 1 || !matches!(method, 0 | 8) || size == 0xFFFF_FFFF {
				return Some(Err(Unreadable::Packed));
			}
			if size > MOST {
				return Some(Err(Unreadable::TooLarge));
			}
			let start = local
				.checked_add(30)?
				.checked_add(u16_at(bytes, local.checked_add(26)?)?)?
				.checked_add(u16_at(bytes, local.checked_add(28)?)?)?;
			bytes.get(start..start.checked_add(packed)?)?;
			out.push(Entry {
				name,
				deflated: method == 8,
				start,
				packed,
				size,
			});
			at += 46 + lengths.0 + lengths.1 + lengths.2;
		}
		Some(Ok(out))
	};
	read().unwrap_or(Err(Unreadable::Damaged))
}

/// A piece of XML. Names are without their prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece<'a> {
	/// Its name, its attributes as they are written, and whether it closes itself.
	Open(&'a str, &'a str, bool),
	Close(&'a str),
	Text(&'a str),
	/// `<![CDATA[…]]>`: text without escapes.
	Plain(&'a str),
}

/// The pieces of an XML text, one after the other. What isn't well formed ends it.
struct Pieces<'a> {
	rest: &'a str,
}

impl<'a> Iterator for Pieces<'a> {
	type Item = Piece<'a>;

	fn next(&mut self) -> Option<Piece<'a>> {
		loop {
			if self.rest.is_empty() {
				return None;
			}
			if !self.rest.starts_with('<') {
				let end = self.rest.find('<').unwrap_or(self.rest.len());
				let (text, rest) = self.rest.split_at(end);
				self.rest = rest;
				return Some(Piece::Text(text));
			}
			if let Some(rest) = self.rest.strip_prefix("<![CDATA[") {
				let (text, rest) = rest.split_once("]]>")?;
				self.rest = rest;
				return Some(Piece::Plain(text));
			}
			if let Some(rest) = self.rest.strip_prefix("<!--") {
				self.rest = rest.split_once("-->")?.1;
				continue;
			}
			// A > may be inside an attribute.
			let mut quote = None;
			let end = self.rest.bytes().position(|b| match (quote, b) {
				(None, b'>') => true,
				(None, b'"' | b'\'') => {
					quote = Some(b);
					false
				}
				(Some(q), b) if q == b => {
					quote = None;
					false
				}
				_ => false,
			})?;
			let tag = &self.rest[1..end];
			self.rest = &self.rest[end + 1..];
			if tag.starts_with(['?', '!']) {
				continue;
			}
			let bare = |name: &'a str| name.rsplit_once(':').map_or(name, |(_, n)| n);
			if let Some(name) = tag.strip_prefix('/') {
				return Some(Piece::Close(bare(name.trim_end())));
			}
			let closes = tag.ends_with('/');
			let tag = tag.strip_suffix('/').unwrap_or(tag);
			let (name, attributes) = tag.split_once(|c: char| c.is_whitespace()).unwrap_or((tag, ""));
			return Some(Piece::Open(bare(name), attributes, closes));
		}
	}
}

/// Text with its escapes read, and Excel's own (`_x000D_`).
fn unescape(text: &str, out: &mut String) {
	let mut rest = text;
	while let Some(at) = rest.find(['&', '_']) {
		out.push_str(&rest[..at]);
		rest = &rest[at..];
		if rest.starts_with('_') {
			let code = rest
				.get(..7)
				.filter(|c| c.starts_with("_x") && c.ends_with('_'))
				.and_then(|c| u32::from_str_radix(&c[2..6], 16).ok())
				.and_then(char::from_u32);
			if let Some(c) = code {
				out.push(c);
				rest = &rest[7..];
			} else {
				out.push('_');
				rest = &rest[1..];
			}
			continue;
		}
		let Some((name, after)) = rest[1..].split_once(';').filter(|(name, _)| name.len() <= 8) else {
			out.push('&');
			rest = &rest[1..];
			continue;
		};
		let c = match name {
			"amp" => Some('&'),
			"lt" => Some('<'),
			"gt" => Some('>'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			_ => name
				.strip_prefix('#')
				.and_then(|n| match n.strip_prefix(['x', 'X']) {
					Some(hex) => u32::from_str_radix(hex, 16).ok(),
					None => n.parse().ok(),
				})
				.and_then(char::from_u32),
		};
		out.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
		rest = after;
	}
	out.push_str(rest);
}

fn attribute(attributes: &str, wanted: &str) -> Option<String> {
	let mut rest = attributes;
	loop {
		let (name, after) = rest.split_once('=')?;
		let after = after.trim_start();
		let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
		let (value, more) = after[1..].split_once(quote)?;
		let name = name.trim();
		if name == wanted || name.rsplit_once(':').is_some_and(|(_, n)| n == wanted) {
			let mut out = String::new();
			unescape(value, &mut out);
			return Some(out);
		}
		rest = more;
	}
}

/// The sheets of a workbook in their order: name and the entry they are in; and whether its dates count from 1904.
pub fn sheets(workbook: &str, relations: &str) -> (Vec<(String, String)>, bool) {
	let targets: HashMap<String, String> = Pieces { rest: relations }
		.filter_map(|p| match p {
			Piece::Open("Relationship", a, _) => Some((attribute(a, "Id")?, attribute(a, "Target")?)),
			_ => None,
		})
		.collect();
	let mut from_1904 = false;
	let sheets = Pieces { rest: workbook }
		.filter_map(|p| match p {
			Piece::Open("workbookPr", a, _) => {
				from_1904 = attribute(a, "date1904").is_some_and(|v| v == "1" || v == "true");
				None
			}
			Piece::Open("sheet", a, _) => {
				// Two attributes end in `id`: the one of the relation has a prefix.
				let id = attribute(a, "r:id").or_else(|| attribute(a, "id"))?;
				let target = targets.get(&id)?;
				let path = match target.strip_prefix('/') {
					Some(whole) => whole.to_owned(),
					None => format!("xl/{target}"),
				};
				Some((attribute(a, "name")?, path))
			}
			_ => None,
		})
		.collect();
	(sheets, from_1904)
}

/// The texts that cells point at.
pub fn shared_strings(xml: &str) -> Vec<String> {
	let mut out = Vec::new();
	let mut text = String::new();
	let (mut inside, mut hint) = (false, false);
	for piece in (Pieces { rest: xml }) {
		match piece {
			Piece::Open("si", _, true) => out.push(String::new()),
			Piece::Open("si", ..) => text.clear(),
			Piece::Close("si") => out.push(std::mem::take(&mut text)),
			// How a word is spoken, not what it says.
			Piece::Open("rPh", _, closes) => hint = !closes,
			Piece::Close("rPh") => hint = false,
			Piece::Open("t", _, closes) => inside = !closes,
			Piece::Close("t") => inside = false,
			Piece::Text(t) if inside && !hint => unescape(t, &mut text),
			Piece::Plain(t) if inside && !hint => text.push_str(t),
			_ => {}
		}
	}
	out
}

/// What the numbers of a cell are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
	Number,
	/// A date, maybe with a time.
	Date,
}

fn is_date_format(code: &str) -> bool {
	let mut chars = code.chars();
	while let Some(c) = chars.next() {
		match c {
			// Texts, colours and characters that stand for themselves.
			'"' => while chars.next().is_some_and(|c| c != '"') {},
			'\\' | '_' | '*' => {
				chars.next();
			}
			'[' => {
				let inside: String = chars.by_ref().take_while(|c| *c != ']').collect();
				if matches!(
					inside.to_ascii_lowercase().as_str(),
					"h" | "hh" | "m" | "mm" | "s" | "ss"
				) {
					return true;
				}
			}
			'd' | 'D' | 'm' | 'M' | 'y' | 'Y' | 'h' | 'H' | 's' | 'S' => return true,
			// `General` has letters too.
			'G' | 'g' => return false,
			_ => {}
		}
	}
	false
}

/// The styles of cells by their number.
pub fn styles(xml: &str) -> Vec<Style> {
	let mut formats: HashMap<u32, bool> = HashMap::new();
	let mut out = Vec::new();
	let mut cells = false;
	for piece in (Pieces { rest: xml }) {
		match piece {
			Piece::Open("numFmt", a, _) => {
				if let (Some(id), Some(code)) = (
					attribute(a, "numFmtId").and_then(|i| i.parse().ok()),
					attribute(a, "formatCode"),
				) {
					formats.insert(id, is_date_format(&code));
				}
			}
			Piece::Open("cellXfs", _, closes) => cells = !closes,
			Piece::Close("cellXfs") => cells = false,
			Piece::Open("xf", a, _) if cells => {
				let id: u32 = attribute(a, "numFmtId").and_then(|i| i.parse().ok()).unwrap_or(0);
				let date = formats
					.get(&id)
					.copied()
					.unwrap_or(matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58));
				out.push(if date { Style::Date } else { Style::Number });
			}
			_ => {}
		}
	}
	out
}

/// Days since 1970-01-01 as a date (the usual way for the Gregorian calendar).
fn civil(days: i64) -> (i64, i64, i64) {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let month = if mp < 10 { mp + 3 } else { mp - 9 };
	(
		yoe + era * 400 + i64::from(month <= 2),
		month,
		doy - (153 * mp + 2) / 5 + 1,
	)
}

/// A date as Excel counts it: days, and parts of a day.
fn excel_date(value: &str, from_1904: bool) -> Option<String> {
	let serial: f64 = value.trim().parse().ok()?;
	if !(0.0..2_958_466.0).contains(&serial) {
		return None;
	}
	#[allow(clippy::cast_possible_truncation, reason = "below 2,958,466 days of milliseconds")]
	let all = (serial * 86_400_000.0).round() as i64;
	let (days, ms) = (all.div_euclid(86_400_000), all.rem_euclid(86_400_000));
	let time = {
		let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
		if ms % 1000 == 0 {
			format!("{h:02}:{m:02}:{s:02}")
		} else {
			format!("{h:02}:{m:02}:{s:02}.{:03}", ms % 1000)
		}
	};
	if days == 0 && !from_1904 {
		return Some(time);
	}
	// 1900 has a 29th of February in Excel.
	let since = if from_1904 {
		days - 24_107
	} else if days < 60 {
		days - 25_568
	} else {
		days - 25_569
	};
	let (y, m, d) = civil(since);
	Some(if ms == 0 {
		format!("{y:04}-{m:02}-{d:02}")
	} else {
		format!("{y:04}-{m:02}-{d:02}T{time}")
	})
}

/// `AB12` → 27.
fn column(reference: &str) -> Option<usize> {
	let mut n = 0_usize;
	for b in reference.bytes().take_while(u8::is_ascii_alphabetic) {
		n = n * 26 + usize::from(b.to_ascii_uppercase() - b'A') + 1;
		if n > COLUMNS {
			return None;
		}
	}
	n.checked_sub(1)
}

/// What a sheet's cells need to be read.
#[derive(Debug, Clone, Default)]
pub struct Book {
	pub shared: Vec<String>,
	pub styles: Vec<Style>,
	pub from_1904: bool,
}

/// Reads a sheet row by row; empty rows are left out. `each` returns `false` to stop.
pub fn rows(sheet: &str, book: &Book, each: &mut impl FnMut(Row) -> bool) {
	let mut fields: Vec<Option<String>> = Vec::new();
	let mut line = 0_u64;
	let mut at = 0_usize;
	let (mut kind, mut style) = (String::new(), 0_usize);
	let mut text = String::new();
	let (mut inside, mut hint) = (false, false);
	for piece in (Pieces { rest: sheet }) {
		match piece {
			Piece::Open("row", a, closes) => {
				line = attribute(a, "r").and_then(|r| r.parse().ok()).unwrap_or(line + 1);
				at = 0;
				if closes {
					fields.clear();
				}
			}
			Piece::Close("row") => {
				let row = Row {
					line,
					fields: std::mem::take(&mut fields),
				};
				if row.fields.iter().any(Option::is_some) && !each(row) {
					return;
				}
			}
			Piece::Open("c", a, closes) => {
				let place = attribute(a, "r").map_or(Some(at), |r| column(&r));
				at = place.unwrap_or(COLUMNS);
				kind = attribute(a, "t").unwrap_or_default();
				style = attribute(a, "s").and_then(|s| s.parse().ok()).unwrap_or(0);
				text.clear();
				if closes {
					at += 1;
				}
			}
			Piece::Close("c") => {
				let value = cell(&text, &kind, style, book);
				if at < COLUMNS && value.is_some() {
					if fields.len() <= at {
						fields.resize(at + 1, None);
					}
					fields[at] = value;
				}
				at += 1;
			}
			Piece::Open("rPh", _, closes) => hint = !closes,
			Piece::Close("rPh") => hint = false,
			Piece::Open("v" | "t", _, closes) => inside = !closes,
			Piece::Close("v" | "t") => inside = false,
			Piece::Text(t) if inside && !hint => unescape(t, &mut text),
			Piece::Plain(t) if inside && !hint => text.push_str(t),
			Piece::Close("sheetData") => return,
			_ => {}
		}
	}
}

fn cell(text: &str, kind: &str, style: usize, book: &Book) -> Option<String> {
	match kind {
		"s" => book.shared.get(text.trim().parse::<usize>().ok()?).cloned(),
		"b" => Some(if text.trim() == "1" { "true" } else { "false" }.to_owned()),
		// `#N/A` and its like.
		"e" => None,
		"" | "n" => {
			if text.is_empty() {
				return None;
			}
			let date = (book.styles.get(style) == Some(&Style::Date))
				.then(|| excel_date(text, book.from_1904))
				.flatten();
			Some(date.unwrap_or_else(|| text.to_owned()))
		}
		_ => Some(text.to_owned()),
	}
	.filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
	use proptest::prelude::*;

	use super::*;

	#[test]
	fn sheets_and_their_parts() {
		let workbook = r#"<?xml version="1.0"?><x:workbook xmlns:x="m" xmlns:r="r"><x:workbookPr date1904="1"/><x:sheets>
			<x:sheet name="A &amp; B" sheetId="7" r:id="rId3"/><x:sheet name="Two" sheetId="8" r:id="rId4"/></x:sheets></x:workbook>"#;
		let relations = r#"<Relationships><Relationship Id="rId3" Target="worksheets/sheet1.xml"/>
			<Relationship Target="/xl/other.xml" Id="rId4"/></Relationships>"#;
		let wanted = vec![
			("A & B".to_owned(), "xl/worksheets/sheet1.xml".to_owned()),
			("Two".to_owned(), "xl/other.xml".to_owned()),
		];
		assert_eq!(sheets(workbook, relations), (wanted, true));
	}

	#[test]
	fn cells_of_every_kind() {
		let book = Book {
			shared: shared_strings(
				"<sst><si><t>one</t></si><si><r><t xml:space=\"preserve\">two </t></r><r><t>&lt;b&gt;</t></r><rPh><t>x</t></rPh></si></sst>",
			),
			styles: styles(
				"<styleSheet><numFmts><numFmt numFmtId=\"164\" formatCode=\"[$-409]d&quot;.&quot;m;@\"/><numFmt numFmtId=\"165\" \
				 formatCode=\"[Red]0.00\\d\"/></numFmts><cellStyleXfs><xf numFmtId=\"14\"/></cellStyleXfs><cellXfs><xf numFmtId=\"0\"/><xf \
				 numFmtId=\"14\"/><xf numFmtId=\"164\"/><xf numFmtId=\"165\"/></cellXfs></styleSheet>",
			),
			from_1904: false,
		};
		assert_eq!(book.styles, [Style::Number, Style::Date, Style::Date, Style::Number]);
		let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>in_x000A_line</t></is></c></row>
			<row r="2"/><row r="3"><c r="A3" s="1"><v>46053</v></c><c r="B3" s="2"><v>46053.5729166667</v></c><c r="C3" s="3"><v>1.5E-3</v></c>
			<c r="D3" t="b"><v>1</v></c><c r="E3" t="e"><v>#N/A</v></c><c r="F3" t="str"><f>A1&amp;"x"</f><v>two</v></c><c r="G3" s="1"><v>0.25</v></c></row>
			<row><c/><c><v>5</v></c></row></sheetData></worksheet>"#;
		let mut read = Vec::new();
		rows(sheet, &book, &mut |r| {
			read.push((
				r.line,
				r.fields
					.into_iter()
					.map(Option::unwrap_or_default)
					.collect::<Vec<_>>()
					.join("|"),
			));
			true
		});
		assert_eq!(
			read,
			[
				(1, "two <b>||in\nline".to_owned()),
				(3, "2026-01-31|2026-01-31T13:45:00|1.5E-3|true||two|06:00:00".to_owned()),
				(4, "|5".to_owned()),
			]
		);
	}

	#[test]
	fn excels_calendar() {
		assert_eq!(excel_date("1", false).as_deref(), Some("1900-01-01"));
		assert_eq!(excel_date("59", false).as_deref(), Some("1900-02-28"));
		assert_eq!(excel_date("61", false).as_deref(), Some("1900-03-01"));
		assert_eq!(excel_date("0", true).as_deref(), Some("1904-01-01"));
		assert_eq!(excel_date("-1", false), None);
	}

	#[test]
	fn a_zip_is_listed() {
		assert_eq!(entries(b"id,name"), Err(Unreadable::NotAWorkbook));
		assert_eq!(entries(b"PK\x03\x04 and no end"), Err(Unreadable::Damaged));
		let mut zip = b"PK\x03\x04".to_vec();
		zip.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
		zip.extend(5_u32.to_le_bytes());
		zip.extend(5_u32.to_le_bytes());
		zip.extend([1, 0, 0, 0]);
		zip.extend(b"ahello");
		let central = u32::try_from(zip.len()).expect("small");
		zip.extend(b"PK\x01\x02\x14\0\x14\0\0\0\0\0\0\0\0\0\0\0\0\0");
		zip.extend(5_u32.to_le_bytes());
		zip.extend(5_u32.to_le_bytes());
		zip.extend([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
		zip.extend(b"a");
		let len = u32::try_from(zip.len()).expect("small") - central;
		zip.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
		zip.extend(len.to_le_bytes());
		zip.extend(central.to_le_bytes());
		zip.extend([0, 0]);
		let list = entries(&zip).expect("a zip");
		assert_eq!(list.len(), 1);
		assert_eq!(&zip[list[0].start..list[0].start + list[0].packed], b"hello");
	}

	proptest! {
		#[test]
		fn nothing_panics(xml in "(<(row|c|v|t|/c|/row|si|xf|numFmt)( (r|s|t|numFmtId)=\"[A-Z0-9]{0,4}\")?/?>|[0-9.&;x_#]{0,4}){0,20}") {
			let book = Book { shared: shared_strings(&xml), styles: styles(&xml), from_1904: false };
			rows(&xml, &book, &mut |_| true);
			let _ = sheets(&xml, &xml);
		}

		#[test]
		fn no_zip_panics(mut bytes in proptest::collection::vec(any::<u8>(), 0..200), at in 0_usize..150) {
			bytes.splice(0..0, *b"PK\x03\x04");
			let end = at.min(bytes.len());
			bytes.splice(end..end, *b"PK\x05\x06");
			let _ = entries(&bytes);
		}
	}
}
