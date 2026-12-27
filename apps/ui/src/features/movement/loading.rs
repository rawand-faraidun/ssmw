//! Puts a file's rows into a table: into a temporary one in batches, then all of them at once into the real one.

use std::cell::RefCell;

use ssmw_protocol::ConnectionId;
use ssmw_scripting::import::{Import, SHORT};
use ssmw_tabular::Row;
use ssmw_tabular::kinds::{Group, Reading, canonical};

use super::reader::{Reader, Stop};
use super::source::{How, Source};
use crate::connection::Api;

/// One script carries no more rows than this, and no more text.
const ROWS: usize = 2_000;
const LONG: usize = 512 * 1024;
/// SQL Server reads JSON from this compatibility level on.
const JSON_LEVEL: i64 = 130;

/// Where a column's values come from, and how they are written.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Field {
	pub(super) from: usize,
	group: Group,
	reading: Reading,
	/// It can hold a text without letters.
	text: bool,
}

impl Field {
	pub(super) fn new(from: usize, type_name: &str, reading: Reading) -> Self {
		let text = ["char", "varchar", "nchar", "nvarchar", "text", "ntext", "sysname"];
		Self {
			from,
			group: Group::of(type_name),
			reading,
			text: text.iter().any(|t| type_name.eq_ignore_ascii_case(t)),
		}
	}

	fn value(&self, row: &Row, empty_is_null: bool) -> Option<String> {
		let value = row.fields.get(self.from)?.as_deref()?;
		if self.text {
			return (!(empty_is_null && value.is_empty())).then(|| value.to_owned());
		}
		(!value.trim().is_empty()).then(|| canonical(value, self.group, self.reading))
	}
}

pub(super) struct Job {
	pub(super) api: Api,
	pub(super) connection: ConnectionId,
	pub(super) database: String,
	pub(super) source: Source,
	pub(super) how: How,
	pub(super) import: Import,
	pub(super) fields: Vec<Field>,
	pub(super) empty_is_null: bool,
	/// Rows that may be refused before the import is given up.
	pub(super) allowed: usize,
	pub(super) stop: Stop,
}

/// A row SQL Server didn't take, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Refused {
	pub(super) row: Row,
	pub(super) why: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum End {
	Imported(u64),
	/// Nothing changed.
	TooManyRefused,
	Stopped,
}

type Values = (u64, Vec<Option<String>>);

/// The rows that wait to be sent.
#[derive(Default)]
struct Waiting {
	rows: Vec<Row>,
	values: Vec<Values>,
	long: usize,
}

struct Sender<'a> {
	job: &'a Job,
	import: Import,
	reader: &'a Reader,
	refused: &'a RefCell<Vec<Refused>>,
	waiting: Waiting,
	most: usize,
	sent: u64,
}

impl Sender<'_> {
	/// `Ok(false)`: no more, it was stopped or too many rows were refused.
	async fn add(&mut self, row: Row) -> Result<bool, String> {
		let fields = self.job.fields.iter();
		let values: Vec<_> = fields.map(|f| f.value(&row, self.job.empty_is_null)).collect();
		let long: usize = values.iter().map(|v| v.as_ref().map_or(4, |v| v.len() + 3)).sum();
		if !self.waiting.rows.is_empty() && self.waiting.long + long > LONG && !self.send().await? {
			return Ok(false);
		}
		self.waiting.long += long;
		self.waiting.values.push((row.line, values));
		self.waiting.rows.push(row);
		if self.waiting.rows.len() >= self.most {
			return self.send().await;
		}
		Ok(true)
	}

	/// Sends what waits. A batch with a wrong value is refused as a whole: its halves are tried, until the wrong row is
	/// alone.
	async fn send(&mut self) -> Result<bool, String> {
		let Waiting { rows, values, .. } = std::mem::take(&mut self.waiting);
		let mut rows: Vec<Option<Row>> = rows.into_iter().map(Some).collect();
		let mut parts = Vec::from([(0, values.len())]);
		while let Some((from, to)) = parts.pop() {
			if from == to {
				continue;
			}
			if self.job.stop.is_stopped() {
				return Ok(false);
			}
			let script = self.import.batch(&values[from..to]).map_err(|e| e.to_string())?;
			let ran = self.reader.run(&script, &self.job.stop, |_| {}).await;
			// A stopped script says nothing about its rows.
			if self.job.stop.is_stopped() {
				return Ok(false);
			}
			match ran {
				Ok(()) => self.sent += (to - from) as u64,
				Err(why) if self.reader.is_lost() => return Err(why),
				Err(why) if to - from == 1 => {
					let mut refused = self.refused.borrow_mut();
					if let Some(row) = rows[from].take() {
						refused.push(Refused { row, why });
					}
					if refused.len() > self.job.allowed {
						return Ok(false);
					}
				}
				Err(_) => {
					let middle = from + (to - from) / 2;
					parts.push((middle, to));
					parts.push((from, middle));
				}
			}
		}
		Ok(true)
	}
}

/// Runs it. `progress` gets the rows that are there and how much of the file was read (of 1).
pub(super) async fn load(
	job: &Job,
	refused: &RefCell<Vec<Refused>>,
	progress: impl Fn(u64, f64),
	finishing: impl FnOnce(),
) -> Result<End, String> {
	let reader = Reader::open(job.api, job.connection, &job.database).await?;
	let end = run(job, &reader, refused, progress, finishing).await;
	reader.close().await;
	end
}

async fn run(
	job: &Job,
	reader: &Reader,
	refused: &RefCell<Vec<Refused>>,
	progress: impl Fn(u64, f64),
	finishing: impl FnOnce(),
) -> Result<End, String> {
	let level = reader.number(Import::LEVEL, &job.stop).await?;
	let mut import = job.import.clone();
	import.json = level.is_some_and(|level| level >= JSON_LEVEL);
	let begin = import.begin().map_err(|e| e.to_string())?;
	reader.run(&begin, &job.stop, |_| {}).await?;
	let mut sender = Sender {
		job,
		most: if import.json { ROWS } else { SHORT },
		import,
		reader,
		refused,
		waiting: Waiting::default(),
		sent: 0,
	};
	// Ends the reading of the file, too.
	let mut enough = false;
	let read = job
		.source
		.read(&job.how, &job.stop, async |rows, part| {
			for row in rows {
				if !sender.add(row).await? {
					enough = true;
					return Err(String::new());
				}
			}
			progress(sender.sent, part);
			Ok(())
		})
		.await;
	if job.stop.is_stopped() {
		return Ok(End::Stopped);
	}
	if enough {
		return Ok(End::TooManyRefused);
	}
	read?;
	if !sender.send().await? {
		return Ok(if job.stop.is_stopped() {
			End::Stopped
		} else {
			End::TooManyRefused
		});
	}
	finishing();
	let finish = sender.import.finish().map_err(|e| e.to_string())?;
	match reader.number(&finish, &job.stop).await {
		Ok(Some(rows)) => Ok(End::Imported(u64::try_from(rows).unwrap_or_default())),
		_ if job.stop.is_stopped() && !reader.is_lost() => Ok(End::Stopped),
		Ok(None) => Err(t!("unexpected reply").to_owned()),
		Err(why) if reader.is_lost() => Err(t!(
			"The connection was lost while the rows went into the table: look whether they are there. {0}",
			0 = why
		)),
		Err(why) => Err(t!("Nothing was imported. {0}", 0 = why)),
	}
}

/// The refused rows as a CSV: as they were in the file, after their line and the reason.
pub(super) fn refused_csv(names: &[String], refused: &[Refused]) -> String {
	use crate::features::query::export::{BYTE_ORDER_MARK, csv_exact};
	let mut out = String::from(BYTE_ORDER_MARK);
	out.push_str(&csv_exact(t!("Line")));
	out.push(',');
	out.push_str(&csv_exact(t!("Reason")));
	for name in names {
		out.push(',');
		out.push_str(&csv_exact(name));
	}
	out.push_str("\r\n");
	for r in refused {
		out.push_str(&r.row.line.to_string());
		out.push(',');
		out.push_str(&csv_exact(&r.why));
		for i in 0..names.len().max(r.row.fields.len()) {
			out.push(',');
			if let Some(Some(value)) = r.row.fields.get(i) {
				out.push_str(&csv_exact(value));
			}
		}
		out.push_str("\r\n");
	}
	out
}

#[cfg(test)]
mod tests {
	use ssmw_tabular::kinds::DateOrder;

	use super::*;

	#[test]
	fn values_for_a_column() {
		let row = Row {
			line: 2,
			fields: ["1.234,5", "", " ", "31.1.2026"]
				.iter()
				.map(|f| Some((*f).to_owned()))
				.chain([None])
				.collect(),
		};
		let reading = Reading {
			order: DateOrder::Dmy,
			decimal: ',',
		};
		let value = |from, type_name, empty_is_null| Field::new(from, type_name, reading).value(&row, empty_is_null);
		assert_eq!(value(0, "money", true).as_deref(), Some("1234.5"));
		assert_eq!(value(0, "nvarchar", true).as_deref(), Some("1.234,5"));
		assert_eq!(value(1, "nvarchar", true), None);
		assert_eq!(value(1, "nvarchar", false).as_deref(), Some(""));
		assert_eq!(value(2, "varchar", true).as_deref(), Some(" "));
		// Else SQL Server makes a 0 of it.
		assert_eq!(value(2, "int", false), None);
		assert_eq!(value(3, "date", true).as_deref(), Some("2026-01-31"));
		assert_eq!(value(4, "nvarchar", false), None);
		assert_eq!(value(9, "nvarchar", false), None);
	}

	#[test]
	fn refused_rows_to_save() {
		let refused = [Refused {
			row: Row {
				line: 7,
				fields: vec![Some("a,b".into()), None, Some("-5".into())],
			},
			why: "It's too long".into(),
		}];
		assert_eq!(
			refused_csv(&["A".into(), "B".into()], &refused),
			"\u{feff}Line,Reason,A,B\r\n7,It's too long,\"a,b\",,-5\r\n"
		);
	}
}
