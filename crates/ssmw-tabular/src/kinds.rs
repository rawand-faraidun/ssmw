//! What a column's texts are: numbers, dates and so on, from all of its values; and those values written the way SQL
//! Server reads them whatever the language of the login is.

use std::fmt::Write as _;

/// In which order the parts of a date come: `2026-01-31`, `31/1/2026`, `1/31/2026`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateOrder {
	Ymd,
	Dmy,
	Mdy,
}

impl DateOrder {
	pub const ALL: [Self; 3] = [Self::Ymd, Self::Dmy, Self::Mdy];
}

/// How a column writes its dates and numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
	pub order: DateOrder,
	/// `.` or `,`.
	pub decimal: char,
}

impl Default for Reading {
	fn default() -> Self {
		Self {
			order: DateOrder::Ymd,
			decimal: '.',
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
	Bit,
	Int,
	BigInt,
	Decimal {
		precision: u8,
		scale: u8,
	},
	Float,
	Date,
	/// With so many digits after the second.
	DateTime(u8),
	Offset(u8),
	Time(u8),
	Guid,
	/// As long as this, counted as SQL Server does.
	Text(usize),
}

impl Kind {
	/// The type of a new column for it.
	pub fn sql(self) -> String {
		match self {
			Self::Bit => "bit".into(),
			Self::Int => "int".into(),
			Self::BigInt => "bigint".into(),
			Self::Decimal { precision, scale } => format!("decimal({precision}, {scale})"),
			Self::Float => "float".into(),
			Self::Date => "date".into(),
			Self::DateTime(digits) => format!("datetime2({digits})"),
			Self::Offset(digits) => format!("datetimeoffset({digits})"),
			Self::Time(digits) => format!("time({digits})"),
			Self::Guid => "uniqueidentifier".into(),
			// Room for a little more than what this file has.
			Self::Text(longest) => match [50, 100, 200, 400, 1000, 2000, 4000]
				.into_iter()
				.find(|n| longest <= *n)
			{
				Some(n) => format!("nvarchar({n})"),
				None => "nvarchar(max)".into(),
			},
		}
	}
}

/// Kinds of types that a text is written for in the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
	Number,
	Bit,
	Date,
	/// With at most so many digits after the second.
	DateTime(u8),
	Offset,
	Time,
	/// Goes as it is.
	Other,
}

impl Group {
	/// Of a SQL Server type, by its name without a length.
	pub fn of(type_name: &str) -> Self {
		match type_name.to_ascii_lowercase().as_str() {
			"tinyint" | "smallint" | "int" | "bigint" | "decimal" | "numeric" | "float" | "real" | "money" | "smallmoney" => {
				Self::Number
			}
			"bit" => Self::Bit,
			"date" => Self::Date,
			"smalldatetime" => Self::DateTime(0),
			"datetime" => Self::DateTime(3),
			"datetime2" => Self::DateTime(7),
			"datetimeoffset" => Self::Offset,
			"time" => Self::Time,
			_ => Self::Other,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Date {
	year: u32,
	month: u32,
	day: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Clock {
	hour: u32,
	minute: u32,
	second: u32,
	/// Digits after the second, at most seven.
	fraction: String,
}

/// A date, a time, or both; minutes from UTC when it says so.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Moment {
	date: Option<Date>,
	clock: Option<Clock>,
	offset: Option<i32>,
}

fn days_in(year: u32, month: u32) -> u32 {
	match month {
		2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => 29,
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		1..=12 => 31,
		_ => 0,
	}
}

fn number(text: &str, most: usize) -> Option<u32> {
	(!text.is_empty() && text.len() <= most && text.bytes().all(|b| b.is_ascii_digit()))
		.then(|| text.parse().ok())
		.flatten()
}

fn month(text: &str) -> Option<u32> {
	const NAMES: [&str; 12] = [
		"january",
		"february",
		"march",
		"april",
		"may",
		"june",
		"july",
		"august",
		"september",
		"october",
		"november",
		"december",
	];
	let text = text.to_ascii_lowercase();
	let long = text == "sept" || NAMES.contains(&text.as_str());
	(long || text.len() == 3)
		.then(|| {
			(1..)
				.zip(NAMES)
				.find(|(_, name)| name.starts_with(&text))
				.map(|(n, _)| n)
		})
		.flatten()
}

#[allow(clippy::many_single_char_names, reason = "the three parts, and what they are")]
fn date(text: &str, order: DateOrder) -> Option<Date> {
	let parts: Vec<&str> = text
		.split(['-', '/', '.', ' ', ','])
		.filter(|p| !p.is_empty())
		.collect();
	let &[a, b, c] = parts.as_slice() else { return None };
	// Years of two digits, as SQL Server reads them.
	let year = |text: &str| match (text.len(), number(text, 4)?) {
		(4, y) if y > 0 => Some(y),
		(2, y) if y < 50 => Some(2000 + y),
		(2, y) => Some(1900 + y),
		_ => None,
	};
	let (y, m, d) = if let Some(m) = month(b) {
		// 31 Jan 2026, 2026-Jan-31
		if a.len() == 4 {
			(year(a)?, m, number(c, 2)?)
		} else {
			(year(c)?, m, number(a, 2)?)
		}
	} else if let Some(m) = month(a) {
		(year(c)?, m, number(b, 2)?)
	} else {
		match order {
			DateOrder::Ymd if a.len() == 4 => (year(a)?, number(b, 2)?, number(c, 2)?),
			DateOrder::Ymd => return None,
			DateOrder::Dmy => (year(c)?, number(b, 2)?, number(a, 2)?),
			DateOrder::Mdy => (year(c)?, number(a, 2)?, number(b, 2)?),
		}
	};
	(d >= 1 && d <= days_in(y, m)).then_some(Date {
		year: y,
		month: m,
		day: d,
	})
}

/// `13:45`, `1:45:10.5 PM`, `13:45:10Z`, `13:45+03:00`.
fn clock(text: &str) -> Option<(Clock, Option<i32>)> {
	let text = text.trim();
	let (text, half) = match text.len().checked_sub(2).and_then(|at| text.split_at_checked(at)) {
		Some((rest, end)) if end.eq_ignore_ascii_case("am") => (rest.trim_end(), Some(0)),
		Some((rest, end)) if end.eq_ignore_ascii_case("pm") => (rest.trim_end(), Some(12)),
		_ => (text, None),
	};
	let (text, offset) = if let Some(rest) = text.strip_suffix(['Z', 'z']) {
		(rest, Some(0))
	} else if let Some(at) = text.rfind(['+', '-']) {
		let (rest, off) = text.split_at(at);
		let digits: String = off[1..].chars().filter(|c| *c != ':').collect();
		let digits = if digits.len() == 2 { digits + "00" } else { digits };
		let value = number(&digits, 4).filter(|_| digits.len() == 4)?;
		let minutes = i32::try_from(value / 100 * 60 + value % 100).ok()?;
		if minutes > 14 * 60 {
			return None;
		}
		(
			rest.trim_end(),
			Some(if off.starts_with('-') { -minutes } else { minutes }),
		)
	} else {
		(text, None)
	};
	let mut parts = text.split(':');
	let hour = number(parts.next()?, 2)?;
	let minute = parts.next().filter(|m| m.len() == 2).and_then(|m| number(m, 2))?;
	let (second, fraction) = match parts.next() {
		None => (0, ""),
		Some(s) => {
			let (whole, fraction) = s.split_once(['.', ',']).unwrap_or((s, ""));
			if !fraction.bytes().all(|b| b.is_ascii_digit()) || whole.len() != 2 {
				return None;
			}
			(number(whole, 2)?, fraction)
		}
	};
	let hour = match half {
		Some(_) if hour == 0 || hour > 12 => return None,
		Some(more) => hour % 12 + more,
		None => hour,
	};
	(parts.next().is_none() && hour < 24 && minute < 60 && second < 60).then(|| {
		(
			Clock {
				hour,
				minute,
				second,
				fraction: fraction.chars().take(7).collect(),
			},
			offset,
		)
	})
}

fn moment(text: &str, order: DateOrder) -> Option<Moment> {
	let text = text.trim();
	if text.len() > 48 || !text.is_ascii() || !text.starts_with(|c: char| c.is_ascii_alphanumeric()) {
		return None;
	}
	let Some(colon) = text.find(':') else {
		return Some(Moment {
			date: Some(date(text, order)?),
			clock: None,
			offset: None,
		});
	};
	// The clock begins after the last T or space before its colon.
	let split = text[..colon].rfind(['T', 't', ' ']);
	let (day, time) = split.map_or(("", text), |at| (&text[..at], &text[at + 1..]));
	let (clock, offset) = clock(time)?;
	let date = if day.trim().is_empty() {
		None
	} else {
		Some(date(day, order)?)
	};
	Some(Moment {
		date,
		clock: Some(clock),
		offset,
	})
}

/// A number: its digits before and after the point, and whether it has an exponent.
struct Number {
	/// As SQL Server reads it.
	text: String,
	whole: usize,
	scale: usize,
	exponent: bool,
	/// It begins with zeros that would be lost, like a phone number.
	padded: bool,
}

fn as_number(text: &str, decimal: char) -> Option<Number> {
	let text = text.trim();
	let (sign, digits) = match text.strip_prefix(['-', '+']) {
		Some(rest) => (if text.starts_with('-') { "-" } else { "" }, rest),
		None => ("", text),
	};
	let (digits, exponent) = match digits.find(['e', 'E']) {
		Some(at) => (&digits[..at], Some(&digits[at + 1..])),
		None => (digits, None),
	};
	if let Some(e) = exponent
		&& e
			.trim_start_matches(['+', '-'])
			.parse::<u16>()
			.ok()
			.is_none_or(|n| n > 308)
	{
		return None;
	}
	let (whole, fraction) = digits.split_once(decimal).unwrap_or((digits, ""));
	let group = if decimal == '.' { ',' } else { '.' };
	let mut plain = String::new();
	for (i, part) in whole.split([group, '\u{a0}', '\u{202f}', ' ']).enumerate() {
		// Groups are of three digits, but the first.
		if i > 0 && part.len() != 3 || (i == 0 && whole.len() > part.len() && !(1..=3).contains(&part.len())) {
			return None;
		}
		plain.push_str(part);
	}
	let all_digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
	if !all_digits(&plain) || !all_digits(fraction) || (plain.is_empty() && fraction.is_empty()) {
		return None;
	}
	if digits.ends_with(decimal) && fraction.is_empty() {
		return None;
	}
	let mut out = format!("{sign}{}", if plain.is_empty() { "0" } else { &plain });
	if !fraction.is_empty() {
		let _ = write!(out, ".{fraction}");
	}
	if let Some(e) = exponent {
		let _ = write!(out, "E{e}");
	}
	Some(Number {
		text: out,
		whole: plain.trim_start_matches('0').len(),
		scale: fraction.len(),
		exponent: exponent.is_some(),
		padded: plain.len() > 1 && plain.starts_with('0'),
	})
}

fn as_bit(text: &str) -> Option<bool> {
	match text.trim().to_ascii_lowercase().as_str() {
		"1" | "true" | "yes" | "y" | "t" | "on" => Some(true),
		"0" | "false" | "no" | "n" | "f" | "off" => Some(false),
		_ => None,
	}
}

fn is_guid(text: &str) -> bool {
	let text = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')).unwrap_or(text);
	text.len() == 36
		&& text.char_indices().all(|(i, c)| match i {
			8 | 13 | 18 | 23 => c == '-',
			_ => c.is_ascii_hexdigit(),
		})
}

/// The value as SQL Server reads it for a type of `group`; what isn't one stays as it is, and SQL Server says what is
/// wrong with it.
pub fn canonical(value: &str, group: Group, reading: Reading) -> String {
	let as_it_is = || value.to_owned();
	match group {
		Group::Other => as_it_is(),
		Group::Number => as_number(value, reading.decimal).map_or_else(as_it_is, |n| n.text),
		Group::Bit => as_bit(value).map_or_else(as_it_is, |b| if b { "1".into() } else { "0".into() }),
		Group::Date | Group::DateTime(_) | Group::Offset | Group::Time => {
			let Some(m) = moment(value, reading.order).or_else(|| moment(value, DateOrder::Ymd)) else {
				return as_it_is();
			};
			let day = m.date.map(|d| format!("{:04}-{:02}-{:02}", d.year, d.month, d.day));
			let most = match group {
				Group::DateTime(digits) => usize::from(digits),
				_ => 7,
			};
			let time = m.clock.map(|c| {
				let mut out = format!("{:02}:{:02}:{:02}", c.hour, c.minute, c.second);
				let digits: String = c.fraction.chars().take(most).collect();
				if !digits.is_empty() {
					let _ = write!(out, ".{digits}");
				}
				out
			});
			let offset = m.offset.map(|o| {
				let sign = if o < 0 { '-' } else { '+' };
				format!("{sign}{:02}:{:02}", o.abs() / 60, o.abs() % 60)
			});
			match (group, day, time) {
				(Group::Time, _, Some(time)) => time,
				(Group::Date, Some(day), None) => day,
				// A date with a time isn't cut: SQL Server takes the date of it.
				(_, Some(day), time) => {
					let time = time.unwrap_or_else(|| "00:00:00".into());
					let offset = offset.filter(|_| group == Group::Offset).unwrap_or_default();
					format!("{day}T{time}{offset}")
				}
				_ => as_it_is(),
			}
		}
	}
}

/// The values read as dates in one order.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools, reason = "what was seen, each on its own")]
struct Moments {
	/// All of them are dates, or all of them are times of a day.
	fits: bool,
	/// The first had a date: then all must.
	dated: Option<bool>,
	clock: bool,
	/// One had an offset, one had none.
	offset: bool,
	bare: bool,
	digits: usize,
}

#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools, reason = "what was seen, each on its own")]
struct Numbers {
	fits: bool,
	whole: usize,
	scale: usize,
	exponent: bool,
	/// Larger than `int`, than `bigint`.
	large: bool,
	huge: bool,
}

/// What a column can be, from the values seen so far.
#[derive(Debug, Clone)]
pub struct Guess {
	seen: u64,
	empty: u64,
	bit: bool,
	guid: bool,
	/// With `.` and with `,` before the decimals.
	numbers: [Numbers; 2],
	moments: [Moments; 3],
	longest: usize,
}

impl Default for Guess {
	fn default() -> Self {
		Self {
			seen: 0,
			empty: 0,
			bit: true,
			guid: true,
			numbers: [Numbers {
				fits: true,
				whole: 0,
				scale: 0,
				exponent: false,
				large: false,
				huge: false,
			}; 2],
			moments: [Moments {
				fits: true,
				dated: None,
				clock: false,
				offset: false,
				bare: false,
				digits: 0,
			}; 3],
			longest: 0,
		}
	}
}

impl Guess {
	pub fn see(&mut self, value: Option<&str>) {
		let Some(value) = value else {
			self.empty += 1;
			return;
		};
		self.seen += 1;
		self.longest = self.longest.max(value.encode_utf16().count());
		self.bit = self.bit
			&& ["true", "false", "yes", "no"]
				.iter()
				.any(|w| value.trim().eq_ignore_ascii_case(w));
		self.guid = self.guid && is_guid(value);
		for (n, decimal) in self.numbers.iter_mut().zip(['.', ',']) {
			if !n.fits {
				continue;
			}
			match as_number(value, decimal).filter(|v| !v.padded) {
				None => n.fits = false,
				Some(v) => {
					n.whole = n.whole.max(v.whole);
					n.scale = n.scale.max(v.scale);
					n.exponent |= v.exponent;
					if v.scale == 0 && !v.exponent {
						n.large |= v.text.parse::<i32>().is_err();
						n.huge |= v.text.parse::<i64>().is_err();
					}
				}
			}
		}
		for (m, order) in self.moments.iter_mut().zip(DateOrder::ALL) {
			if !m.fits {
				continue;
			}
			match moment(value, order) {
				None => m.fits = false,
				Some(v) => {
					let dated = v.date.is_some();
					m.fits = *m.dated.get_or_insert(dated) == dated;
					m.clock |= v.clock.is_some();
					m.offset |= v.offset.is_some();
					m.bare |= v.offset.is_none();
					m.digits = m.digits.max(v.clock.map_or(0, |c| c.fraction.len()));
				}
			}
		}
	}

	/// A value was missing.
	pub fn has_empty(&self) -> bool {
		self.empty > 0
	}

	/// Its dates can be read with the day first or the month first, and nothing in the file says which.
	pub fn is_unsure(&self) -> bool {
		self.seen > 0 && matches!(self.moments, [ymd, dmy, mdy] if !ymd.fits && dmy.fits && mdy.fits)
	}

	/// The kind of the column, and how it writes it. `fixed` is what the user said about it.
	pub fn finish(&self, order: Option<DateOrder>, decimal: Option<char>) -> (Kind, Reading) {
		let mut reading = Reading {
			order: order.unwrap_or(DateOrder::Ymd),
			decimal: decimal.unwrap_or('.'),
		};
		let text = (Kind::Text(self.longest), reading);
		if self.seen == 0 {
			return text;
		}
		if self.bit {
			return (Kind::Bit, reading);
		}
		if self.guid {
			return (Kind::Guid, reading);
		}
		for (n, mark) in self.numbers.iter().zip(['.', ',']) {
			if !n.fits || decimal.is_some_and(|d| d != mark) {
				continue;
			}
			reading.decimal = mark;
			let digits = n.whole.max(1) + n.scale;
			let kind = if n.exponent || digits > 38 {
				Kind::Float
			} else if n.scale > 0 || n.huge {
				// A few more digits before the point than this file needs.
				let precision = if digits <= 18 { 18 } else { 38 };
				Kind::Decimal {
					precision,
					scale: u8::try_from(n.scale).unwrap_or(38),
				}
			} else if n.large {
				Kind::BigInt
			} else {
				Kind::Int
			};
			return (kind, reading);
		}
		for (m, this) in self.moments.iter().zip(DateOrder::ALL) {
			if !m.fits || order.is_some_and(|o| o != this && !self.moments[0].fits) {
				continue;
			}
			reading.order = this;
			let digits = u8::try_from(m.digits).unwrap_or(7);
			let kind = match (m.dated == Some(true), m.clock) {
				(true, false) => Kind::Date,
				(true, true) if m.offset && !m.bare => Kind::Offset(digits),
				(true, true) => Kind::DateTime(digits),
				(false, _) => Kind::Time(digits),
			};
			return (kind, reading);
		}
		text
	}
}

#[cfg(test)]
mod tests {
	use proptest::prelude::*;

	use super::*;

	fn guess(values: &[&str]) -> (String, Reading) {
		let mut g = Guess::default();
		for v in values {
			g.see((!v.is_empty()).then_some(v));
		}
		let (kind, reading) = g.finish(None, None);
		(kind.sql(), reading)
	}

	#[test]
	fn columns_get_the_type_all_values_fit() {
		let kind = |values: &[&str]| guess(values).0;
		assert_eq!(kind(&["1", "-20", ""]), "int");
		assert_eq!(kind(&["1", "3000000000"]), "bigint");
		assert_eq!(kind(&["1", "12345678901234567890"]), "decimal(38, 0)");
		assert_eq!(kind(&["1.5", "20"]), "decimal(18, 1)");
		assert_eq!(kind(&["1,234.50"]), "decimal(18, 2)");
		assert_eq!(kind(&["1.234,50", "7,1"]), "decimal(18, 2)");
		assert_eq!(kind(&["1e-7", "2"]), "float");
		// Numbers that aren't: zeros in front would be lost.
		assert_eq!(kind(&["0750123", "0750456"]), "nvarchar(50)");
		assert_eq!(kind(&["true", "False"]), "bit");
		assert_eq!(kind(&["{D9B0F6C1-7C2B-4B0B-9E8C-000000000001}"]), "uniqueidentifier");
		assert_eq!(kind(&["2026-01-31"]), "date");
		assert_eq!(kind(&["2026-01-31T10:00:00.123", "2026-02-01"]), "datetime2(3)");
		assert_eq!(
			kind(&["2026-01-31T10:00:00Z", "2026-01-31 10:00 +03:00"]),
			"datetimeoffset(0)"
		);
		assert_eq!(kind(&["10:30", "1:05 PM"]), "time(0)");
		assert_eq!(kind(&["10:30", "2026-01-31"]), "nvarchar(50)");
		assert_eq!(kind(&["x".repeat(4001).as_str()]), "nvarchar(max)");
		assert_eq!(kind(&["", ""]), "nvarchar(50)");
	}

	#[test]
	fn the_order_of_dates_is_found() {
		assert_eq!(guess(&["31/1/2026", "1/2/2026"]).1.order, DateOrder::Dmy);
		assert_eq!(guess(&["1/2/2026", "1/31/2026"]).1.order, DateOrder::Mdy);
		assert_eq!(guess(&["31/1/2026", "1/31/2026"]).0, "nvarchar(50)");
		assert_eq!(guess(&["31 Jan 2026", "Feb 28, 2026", "1-sep-26"]).0, "date");
		assert_eq!(guess(&["29.2.2025"]).0, "nvarchar(50)");
		// Nobody can tell: the user can.
		let mut g = Guess::default();
		g.see(Some("1/2/2026"));
		assert_eq!(g.finish(Some(DateOrder::Mdy), None).1.order, DateOrder::Mdy);
	}

	#[test]
	fn values_are_written_for_the_server() {
		let us = Reading {
			order: DateOrder::Mdy,
			decimal: '.',
		};
		let eu = Reading {
			order: DateOrder::Dmy,
			decimal: ',',
		};
		assert_eq!(
			canonical("1/31/2026 1:05 PM", Group::DateTime(7), us),
			"2026-01-31T13:05:00"
		);
		assert_eq!(
			canonical("31.1.2026 13:05:09,1234567", Group::DateTime(3), eu),
			"2026-01-31T13:05:09.123"
		);
		assert_eq!(canonical("31.01.26", Group::Date, eu), "2026-01-31");
		assert_eq!(canonical("2026-01-31", Group::Date, eu), "2026-01-31");
		assert_eq!(
			canonical("2026-01-31T00:00:00Z", Group::Offset, eu),
			"2026-01-31T00:00:00+00:00"
		);
		assert_eq!(canonical("-1.234,5", Group::Number, eu), "-1234.5");
		assert_eq!(canonical("1 234", Group::Number, eu), "1234");
		assert_eq!(canonical("Yes", Group::Bit, us), "1");
		assert_eq!(canonical("12:61", Group::Time, us), "12:61");
		assert_eq!(canonical(" x ", Group::Other, us), " x ");
	}

	proptest! {
		#[test]
		fn nothing_panics(values in proptest::collection::vec("[0-9a-zA-Zé:./, +-]{0,30}", 0..6)) {
			let mut g = Guess::default();
			for v in &values {
				g.see(Some(v));
				for group in [Group::Number, Group::Bit, Group::Date, Group::DateTime(3), Group::Offset, Group::Time] {
					for order in DateOrder::ALL {
						let _ = canonical(v, group, Reading { order, decimal: ',' });
					}
				}
			}
			let _ = g.finish(None, None);
		}

		#[test]
		fn whole_numbers_come_back(n in any::<i64>()) {
			prop_assert_eq!(canonical(&n.to_string(), Group::Number, Reading::default()), n.to_string());
		}
	}
}
