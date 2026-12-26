//! SSMW's audit trail: who did what through SSMW, and when (`SSMW_AUDIT`).

use serde::{Deserialize, Serialize};

use crate::Timestamp;

/// What SSMW records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditLevel {
	/// Nothing (what is stored stays until it ages out).
	Off,
	/// Sign-ins, account changes, secrets used, sessions killed, files moved, jobs started… — what an administrator
	/// would want to know about.
	#[default]
	Admin,
	/// That and every script run in a query window, with its text.
	All,
}

impl AuditLevel {
	/// The configuration value (`off`, `admin`, `all`).
	pub const fn code(self) -> &'static str {
		match self {
			Self::Off => "off",
			Self::Admin => "admin",
			Self::All => "all",
		}
	}

	pub fn parse(code: &str) -> Option<Self> {
		match code.trim().to_ascii_lowercase().as_str() {
			"off" | "none" | "false" | "0" => Some(Self::Off),
			"admin" | "on" | "true" | "1" => Some(Self::Admin),
			"all" => Some(Self::All),
			_ => None,
		}
	}
}

/// One recorded action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRecord {
	/// Order of recording; newer is larger.
	pub seq: u64,
	pub at: Timestamp,
	/// The SSMW user (`-` when nobody was signed in).
	pub user: String,
	pub action: String,
	/// The action was refused or failed.
	pub refused: bool,
	/// The rest, as `name=value` pairs.
	pub details: String,
	/// The script, for scripts run (`SSMW_AUDIT=all`).
	pub statement: Option<String>,
}

/// Records, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditPage {
	pub records: Vec<AuditRecord>,
	/// Older records match too.
	pub more: bool,
	/// What SSMW records now.
	pub level: AuditLevel,
	/// How many days records are kept (0: for good).
	pub keep_days: u32,
}

/// `2026-12-23T21:47:01.123Z`.
pub fn utc_text(at: Timestamp) -> String {
	let ms = at.0.rem_euclid(1000);
	let secs = at.0.div_euclid(1000);
	let (days, day_secs) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
	// H. Hinnant's `civil_from_days`.
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let day = doy - (153 * mp + 2) / 5 + 1;
	let month = if mp < 10 { mp + 3 } else { mp - 9 };
	let year = yoe + era * 400 + i64::from(month <= 2);
	format!(
		"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z",
		day_secs / 3600,
		day_secs / 60 % 60,
		day_secs % 60
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn levels_parse_their_codes() {
		for level in [AuditLevel::Off, AuditLevel::Admin, AuditLevel::All] {
			assert_eq!(AuditLevel::parse(level.code()), Some(level));
		}
		assert_eq!(AuditLevel::parse(" ALL "), Some(AuditLevel::All));
		assert_eq!(AuditLevel::parse("most"), None);
	}

	#[test]
	fn times_are_utc_text() {
		assert_eq!(utc_text(Timestamp(0)), "1970-01-01T00:00:00.000Z");
		assert_eq!(utc_text(Timestamp(1_798_062_421_123)), "2026-12-23T21:47:01.123Z");
		assert_eq!(utc_text(Timestamp(951_782_400_000)), "2000-02-29T00:00:00.000Z");
	}
}
