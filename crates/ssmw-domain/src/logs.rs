//! The SQL Server error log and the SQL Server Agent log (Log File Viewer).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogKind {
	SqlServer,
	Agent,
}

impl LogKind {
	/// `xp_readerrorlog`'s log type.
	pub const fn code(self) -> i64 {
		match self {
			Self::SqlServer => 1,
			Self::Agent => 2,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogArchive {
	/// 0 = the current log.
	pub archive: i32,
	/// When it was last written (`yyyy-mm-dd hh:mm`, server time).
	pub date: String,
	pub size_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
	pub date: String,
	/// `spid52`, `Server`, `Logon`, `Backup` … (Agent: the error level).
	pub source: String,
	pub text: String,
}

/// Entries of one log, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPage {
	pub entries: Vec<LogEntry>,
	/// More matched than were kept.
	pub truncated: bool,
}

/// `mm/dd/yyyy  hh:mi` (how `xp_enumerrorlogs` writes dates) as `yyyy-mm-dd hh:mi`; anything else stays as it is.
pub fn iso_log_date(text: &str) -> String {
	let mut parts = text.split_whitespace();
	let (Some(date), time) = (parts.next(), parts.next()) else {
		return text.to_owned();
	};
	let d: Vec<&str> = date.split('/').collect();
	match (d.as_slice(), time) {
		([m, day, y], Some(t)) if y.len() == 4 => format!("{y}-{m:0>2}-{day:0>2} {t}"),
		([m, day, y], None) if y.len() == 4 => format!("{y}-{m:0>2}-{day:0>2}"),
		_ => text.to_owned(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn log_dates() {
		assert_eq!(iso_log_date("11/06/2026  08:00"), "2026-11-06 08:00");
		assert_eq!(iso_log_date("1/6/2026 8:00"), "2026-01-06 8:00");
		assert_eq!(iso_log_date("2026-11-06"), "2026-11-06");
	}
}
