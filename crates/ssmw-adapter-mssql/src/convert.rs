//! `mssql-tds` values and errors → application types.

use mssql_tds::datatypes::column_values::{ColumnValues, SqlDateTime2, SqlTime};
use mssql_tds::datatypes::sqldatatypes::{TdsDataType, UdtInfoInColMetadata};
use mssql_tds::error::{Error as TdsError, SqlErrorInfo, SqlInfoMessage};
use mssql_tds::query::metadata::ColumnMetadata;
use ssmw_application::Error;
use ssmw_application::ports::Value;
use ssmw_domain::connection::ConnectStage;
use ssmw_domain::query::ServerMessage;

/// Days from 0001-01-01 and from 1900-01-01 to 1970-01-01.
const DAYS_0001_TO_EPOCH: i64 = 719_162;
const DAYS_1900_TO_EPOCH: i64 = 25_567;
const NANOS_PER_DAY: i64 = 86_400_000_000_000;

/// Proleptic Gregorian date for days since 1970-01-01 (H. Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, i64, i64) {
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z.rem_euclid(146_097);
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let day = doy - (153 * mp + 2) / 5 + 1;
	let month = if mp < 10 { mp + 3 } else { mp - 9 };
	(yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn date_text(days_since_epoch: i64) -> String {
	let (y, m, d) = civil(days_since_epoch);
	format!("{y:04}-{m:02}-{d:02}")
}

/// `hh:mm:ss[.fffffff]` with `scale` fractional digits, like SQL Server's canonical format.
fn time_text(nanos: i64, scale: u8) -> String {
	let secs = nanos / 1_000_000_000;
	let mut out = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
	if scale > 0 {
		let frac = format!("{:09}", nanos % 1_000_000_000);
		out.push('.');
		out.push_str(&frac[..usize::from(scale.min(7))]);
	}
	out
}

/// Time of day in nanoseconds. Despite its name, the driver's `time_nanoseconds` counts 100 ns ticks (verified
/// against SQL Server in `tests/query.rs`).
fn nanos(time: &SqlTime) -> i64 {
	i64::try_from(time.time_nanoseconds).unwrap_or(0) * 100
}

fn datetime2_text(value: &SqlDateTime2, offset_minutes: i64) -> String {
	// Days and the time of day are kept apart: nanoseconds since year 1 don't fit in an i64.
	let time = nanos(&value.time) + offset_minutes * 60_000_000_000;
	let days = i64::from(value.days) - DAYS_0001_TO_EPOCH + time.div_euclid(NANOS_PER_DAY);
	format!(
		"{} {}",
		date_text(days),
		time_text(time.rem_euclid(NANOS_PER_DAY), value.time.scale)
	)
}

/// Money is an integer count of ten-thousandths.
fn money_text(units: i64) -> String {
	let sign = if units < 0 { "-" } else { "" };
	let abs = units.unsigned_abs();
	format!("{sign}{}.{:04}", abs / 10_000, abs % 10_000)
}

/// Converts one cell. Dates, times and money use SQL Server's canonical text (what SSMS shows).
/// A result column's SQL type the way T-SQL writes it (`nvarchar(50)`, `decimal(18,2)`, `datetime2(7)`).
pub(crate) fn column_type(column: &ColumnMetadata) -> String {
	sql_type_name(
		column.data_type,
		column.type_info.length,
		column.get_precision(),
		column.get_scale(),
		column.is_plp(),
		column.type_info.udt_info().map(UdtInfoInColMetadata::type_name),
	)
}

/// The name of a wire type. `length` is in bytes (two per character for `nchar` / `nvarchar`); `plp` marks the
/// `(max)` types; `udt` is the CLR type's name (`hierarchyid`, `geography`, …).
fn sql_type_name(
	data_type: TdsDataType,
	length: usize,
	precision: Option<u8>,
	scale: Option<u8>,
	plp: bool,
	udt: Option<&str>,
) -> String {
	use TdsDataType as T;
	let sized = |name: &str, units: usize| {
		if plp {
			format!("{name}(max)")
		} else {
			format!("{name}({units})")
		}
	};
	let scaled = |name: &str| format!("{name}({})", scale.unwrap_or(7));
	let exact = |name: &str| format!("{name}({},{})", precision.unwrap_or(18), scale.unwrap_or(0));
	let plain = |name: &str| name.to_owned();
	match data_type {
		T::Int1 => plain("tinyint"),
		T::Int2 => plain("smallint"),
		T::Int4 => plain("int"),
		T::Int8 => plain("bigint"),
		T::IntN => plain(match length {
			1 => "tinyint",
			2 => "smallint",
			8 => "bigint",
			_ => "int",
		}),
		T::Bit | T::BitN => plain("bit"),
		T::Flt4 => plain("real"),
		T::Flt8 => plain("float"),
		T::FltN => plain(if length == 4 { "real" } else { "float" }),
		T::Money => plain("money"),
		T::Money4 => plain("smallmoney"),
		T::MoneyN => plain(if length == 4 { "smallmoney" } else { "money" }),
		T::DateTime => plain("datetime"),
		T::DateTim4 => plain("smalldatetime"),
		T::DateTimeN => plain(if length == 4 { "smalldatetime" } else { "datetime" }),
		T::DateN => plain("date"),
		T::TimeN => scaled("time"),
		T::DateTime2N => scaled("datetime2"),
		T::DateTimeOffsetN => scaled("datetimeoffset"),
		T::Decimal | T::DecimalN => exact("decimal"),
		T::Numeric | T::NumericN => exact("numeric"),
		T::Guid => plain("uniqueidentifier"),
		T::BigChar | T::Char => sized("char", length),
		T::BigVarChar | T::VarChar => sized("varchar", length),
		T::NChar => sized("nchar", length / 2),
		T::NVarChar => sized("nvarchar", length / 2),
		T::BigBinary | T::Binary => sized("binary", length),
		T::BigVarBinary | T::VarBinary => sized("varbinary", length),
		T::Text => plain("text"),
		T::NText => plain("ntext"),
		T::Image => plain("image"),
		T::Xml => plain("xml"),
		T::Json => plain("json"),
		T::Vector => plain("vector"),
		T::SsVariant => plain("sql_variant"),
		T::Udt => plain(udt.filter(|name| !name.is_empty()).unwrap_or("udt")),
		T::SqlTable => plain("table"),
		T::Void | T::None => String::new(),
	}
}

pub(crate) fn value(v: ColumnValues) -> Value {
	match v {
		ColumnValues::Null => Value::Null,
		ColumnValues::Bit(b) => Value::Bool(b),
		ColumnValues::TinyInt(n) => Value::Int(i64::from(n)),
		ColumnValues::SmallInt(n) => Value::Int(i64::from(n)),
		ColumnValues::Int(n) => Value::Int(i64::from(n)),
		ColumnValues::BigInt(n) => Value::Int(n),
		ColumnValues::Real(f) => Value::Float(f64::from(f)),
		ColumnValues::Float(f) => Value::Float(f),
		ColumnValues::Decimal(d) | ColumnValues::Numeric(d) => Value::Decimal(d.to_string()),
		ColumnValues::String(s) => Value::Text(s.to_utf8_string()),
		ColumnValues::Xml(x) => Value::Text(x.as_string()),
		ColumnValues::Json(j) => Value::Text(j.as_string()),
		ColumnValues::Bytes(b) => Value::Binary(b),
		ColumnValues::Uuid(u) => Value::Other(u.to_string().to_uppercase()),
		ColumnValues::Date(d) => Value::Other(date_text(i64::from(d.get_days()) - DAYS_0001_TO_EPOCH)),
		ColumnValues::Time(t) => Value::Other(time_text(nanos(&t), t.scale)),
		ColumnValues::DateTime2(dt) => Value::Other(datetime2_text(&dt, 0)),
		ColumnValues::DateTimeOffset(dto) => {
			let offset = i64::from(dto.offset);
			let sign = if offset < 0 { '-' } else { '+' };
			let abs = offset.abs();
			Value::Other(format!(
				"{} {sign}{:02}:{:02}",
				datetime2_text(&dto.datetime2, offset),
				abs / 60,
				abs % 60
			))
		}
		ColumnValues::DateTime(dt) => {
			// 1/300-second ticks, rounded to milliseconds like SQL Server (.000, .003, .007).
			let ms = (i64::from(dt.time) * 10 + 1) / 3;
			let date = date_text(i64::from(dt.days) - DAYS_1900_TO_EPOCH);
			Value::Other(format!(
				"{date} {}.{:03}",
				time_text(ms / 1000 * 1_000_000_000, 0),
				ms % 1000
			))
		}
		ColumnValues::SmallDateTime(dt) => {
			let date = date_text(i64::from(dt.days) - DAYS_1900_TO_EPOCH);
			Value::Other(format!("{date} {}", time_text(i64::from(dt.time) * 60_000_000_000, 0)))
		}
		ColumnValues::Money(m) => Value::Decimal(money_text(
			(i64::from(m.msb_part) << 32) | i64::from(m.lsb_part.cast_unsigned()),
		)),
		ColumnValues::SmallMoney(m) => Value::Decimal(money_text(i64::from(m.int_val))),
		// SQL Server shows vectors as a JSON array.
		ColumnValues::Vector(v) => Value::Other(v.as_f32().map_or_else(
			|| format!("{:?}", v.data),
			|items| format!("[{}]", items.iter().map(f32::to_string).collect::<Vec<_>>().join(",")),
		)),
	}
}

/// Messages SSMS doesn't show (context changes sent with `USE` and at login).
const HIDDEN_MESSAGES: [u32; 2] = [5701, 5703];

fn message(
	number: u32,
	class: i32,
	state: u8,
	line: Option<i32>,
	procedure: Option<&String>,
	text: &str,
) -> ServerMessage {
	ServerMessage {
		number,
		class: u8::try_from(class).unwrap_or(u8::MAX),
		state,
		line: line.and_then(|l| u32::try_from(l).ok()).filter(|l| *l > 0),
		procedure: procedure.filter(|p| !p.is_empty()).cloned(),
		text: text.to_owned(),
	}
}

pub(crate) fn info_message(m: &SqlInfoMessage) -> Option<ServerMessage> {
	(!HIDDEN_MESSAGES.contains(&m.number)).then(|| {
		message(
			m.number,
			m.class,
			m.state,
			m.line_number,
			m.proc_name.as_ref(),
			&m.message,
		)
	})
}

pub(crate) fn error_message(e: &SqlErrorInfo) -> ServerMessage {
	message(
		e.number,
		e.class,
		e.state,
		e.line_number,
		e.proc_name.as_ref(),
		&e.message,
	)
}

/// Maps a query error. SQL Server errors keep their number, level and line (shown like SSMS's Messages tab).
pub(crate) fn query_error(err: &TdsError) -> Error {
	if let TdsError::SqlServerError { diagnostics } = err
		&& let Some(first) = diagnostics.errors.first()
	{
		return Error::Sql {
			number: first.number,
			class: u8::try_from(first.class).unwrap_or(u8::MAX),
			line: first.line_number.and_then(|l| u32::try_from(l).ok()),
			message: first.message.clone(),
		};
	}
	Error::Connection(err.to_string())
}

/// Maps a connect/login error to a message fit for the connect dialog, and how far the connection got.
pub(crate) fn connect_error(err: &TdsError) -> Error {
	if let TdsError::SqlServerError { diagnostics } = err
		&& let Some(first) = diagnostics.errors.first()
	{
		// 18456 = login failed; keep SQL Server's wording, it is what users search for.
		return Error::Connect {
			stage: ConnectStage::SignIn,
			message: format!("Login failed (error {}): {}", first.number, first.message),
		};
	}
	// No ticket, or none for this server: the name and password were never the question.
	if let TdsError::Security(why) = err {
		let hint = if cfg!(windows) {
			""
		} else {
			". SSMW uses the Kerberos ticket of whoever is signed in: get one with `kinit name@EXAMPLE.COM`"
		};
		return Error::Connect {
			stage: ConnectStage::SignIn,
			message: format!("signing in with the Windows account failed: {why}{hint}"),
		};
	}
	let stage = match err {
		TdsError::TlsError(source) | TdsError::TlsHandshakeError { source, .. } => tls_stage(&source.to_string()),
		TdsError::CertificateExpired | TdsError::CertificateMismatch => ConnectStage::Certificate,
		_ => ConnectStage::Reach,
	};
	Error::Connect {
		stage,
		message: format!("cannot connect: {err}"),
	}
}

/// Only a certificate that didn't verify is for the user to trust; a protocol or cipher mismatch isn't. OpenSSL tells
/// them apart in its text alone.
fn tls_stage(source: &str) -> ConnectStage {
	if source.contains("certificate verify failed") {
		ConnectStage::Certificate
	} else {
		ConnectStage::Encrypt
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_an_untrusted_certificate_can_be_trusted() {
		let verify = "error:0A000086:SSL routines:tls_post_process_server_certificate:certificate verify failed:\
		              ssl/statem/statem_clnt.c:2123: (self-signed certificate)";
		assert_eq!(tls_stage(verify), ConnectStage::Certificate);
		assert_eq!(
			tls_stage("error:0A000102:SSL routines::unsupported protocol"),
			ConnectStage::Encrypt
		);
	}

	#[test]
	fn wire_types_are_named_as_tsql_writes_them() {
		use TdsDataType as T;
		let name = |t, length, precision, scale, plp| sql_type_name(t, length, precision, scale, plp, None);
		// Nullable columns arrive as one "N" type per family; the length tells which.
		assert_eq!(name(T::IntN, 1, None, None, false), "tinyint");
		assert_eq!(name(T::IntN, 4, None, None, false), "int");
		assert_eq!(name(T::IntN, 8, None, None, false), "bigint");
		assert_eq!(name(T::FltN, 4, None, None, false), "real");
		assert_eq!(name(T::MoneyN, 4, None, None, false), "smallmoney");
		assert_eq!(name(T::DateTimeN, 4, None, None, false), "smalldatetime");
		assert_eq!(name(T::DateTimeN, 8, None, None, false), "datetime");
		// Lengths are bytes on the wire: characters for nvarchar are half of that; `(max)` types are PLP.
		assert_eq!(name(T::NVarChar, 100, None, None, false), "nvarchar(50)");
		assert_eq!(name(T::NVarChar, 0, None, None, true), "nvarchar(max)");
		assert_eq!(name(T::BigVarChar, 20, None, None, false), "varchar(20)");
		assert_eq!(name(T::BigVarBinary, 0, None, None, true), "varbinary(max)");
		assert_eq!(name(T::NumericN, 9, Some(18), Some(2), false), "numeric(18,2)");
		assert_eq!(name(T::DateTime2N, 7, None, Some(3), false), "datetime2(3)");
		assert_eq!(name(T::Guid, 16, None, None, false), "uniqueidentifier");
		assert_eq!(
			sql_type_name(T::Udt, 0, None, None, true, Some("hierarchyid")),
			"hierarchyid"
		);
		assert_eq!(sql_type_name(T::Udt, 0, None, None, true, None), "udt");
	}

	#[test]
	fn dates_follow_the_gregorian_calendar() {
		assert_eq!(date_text(0), "1970-01-01");
		assert_eq!(date_text(-DAYS_0001_TO_EPOCH), "0001-01-01");
		assert_eq!(date_text(-DAYS_1900_TO_EPOCH), "1900-01-01");
		assert_eq!(date_text(19_782), "2024-02-29");
		assert_eq!(date_text(2_932_896), "9999-12-31");
	}

	#[test]
	fn times_and_money() {
		assert_eq!(time_text(45_296_123_456_700, 7), "12:34:56.1234567");
		assert_eq!(time_text(45_296_123_456_700, 3), "12:34:56.123");
		assert_eq!(time_text(45_296_000_000_000, 0), "12:34:56");
		assert_eq!(money_text(123_456), "12.3456");
		assert_eq!(money_text(-5), "-0.0005");
		assert_eq!(money_text(i64::MIN), "-922337203685477.5808");
	}
}
