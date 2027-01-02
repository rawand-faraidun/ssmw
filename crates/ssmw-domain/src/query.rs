//! Query execution: what a query window sends and what comes back while it runs.

use serde::{Deserialize, Serialize};

/// One cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Value {
	Null,
	Bool(bool),
	Int(i64),
	Float(f64),
	/// Exact numerics (decimal, numeric, money) as text, to keep precision.
	Decimal(String),
	Text(String),
	Binary(Vec<u8>),
	/// Dates, times, GUIDs, … in SQL Server's canonical text form (`2024-01-31 13:45:00.000`).
	Other(String),
}

impl Value {
	pub fn as_str(&self) -> Option<&str> {
		match self {
			Self::Text(s) | Self::Decimal(s) | Self::Other(s) => Some(s),
			_ => None,
		}
	}

	pub const fn as_i64(&self) -> Option<i64> {
		match self {
			Self::Int(n) => Some(*n),
			Self::Bool(b) => Some(*b as i64),
			_ => None,
		}
	}

	pub const fn as_bool(&self) -> Option<bool> {
		match self {
			Self::Bool(b) => Some(*b),
			Self::Int(n) => Some(*n != 0),
			_ => None,
		}
	}
}

/// A result-set column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
	/// Empty for unnamed expressions (SSMS shows "(No column name)").
	pub name: String,
	pub nullable: bool,
	/// The SQL type as T-SQL writes it: `int`, `nvarchar(50)`, `decimal(18,2)`, `datetime2(7)`, `varbinary(max)`,
	/// `xml`. Empty when unknown. What the cells carry is in the row batches; this is what the server declared.
	pub type_name: String,
}

impl Column {
	/// A column whose SQL type isn't known (results SSMW builds itself, tests).
	pub fn untyped(name: impl Into<String>, nullable: bool) -> Self {
		Self {
			name: name.into(),
			nullable,
			type_name: String::new(),
		}
	}

	/// The header's tooltip: `price (decimal(18,2), null)`.
	pub fn describe(&self) -> String {
		let name = if self.name.is_empty() {
			"(No column name)"
		} else {
			&self.name
		};
		let nullability = if self.nullable { "null" } else { "not null" };
		if self.type_name.is_empty() {
			format!("{name} ({nullability})")
		} else {
			format!("{name} ({}, {nullability})", self.type_name)
		}
	}
}

/// A message from SQL Server: `PRINT`, `RAISERROR`, warnings and errors, as on SSMS's Messages tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerMessage {
	pub number: u32,
	/// Severity; above 10 is an error.
	pub class: u8,
	pub state: u8,
	/// Line within the batch (or within `procedure`).
	pub line: Option<u32>,
	pub procedure: Option<String>,
	pub text: String,
}

impl ServerMessage {
	pub const fn is_error(&self) -> bool {
		self.class > 10
	}

	/// An informational message produced by SSMW itself (number 0).
	pub fn note(text: impl Into<String>) -> Self {
		Self {
			number: 0,
			class: 0,
			state: 0,
			line: None,
			procedure: None,
			text: text.into(),
		}
	}
}

/// One batch of a script, as split in the browser (`ssmw_tsql::split_batches`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecBatch {
	pub text: String,
	/// Zero-based editor line where the batch starts (messages' `line` is relative to it).
	pub start_line: u32,
	/// `GO n`.
	pub repeat: u32,
	/// SQLCMD `:on error exit`: stop the script after a batch with errors.
	pub stop_on_error: bool,
	/// Run after the script however it ended (cancelled, stopped by an error) — resets like `SET SHOWPLAN_XML OFF`
	/// that must never be skipped. Its results and messages are not shown.
	pub always: bool,
}

/// Something that happened while a script ran, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum QueryEvent {
	/// A batch (index into the request) starts; `iteration` counts `GO n` repeats from 0.
	BatchStarted {
		batch: u32,
		iteration: u32,
	},
	/// A result set begins.
	ResultSet {
		columns: Vec<Column>,
	},
	/// Rows of the current result set.
	Rows(RowBatch),
	/// The current result set ended; `truncated` when rows beyond the window's limit were dropped; `counted` when
	/// the server reported the count (not under `SET NOCOUNT ON`), i.e. SSMS would print `(n rows affected)`.
	ResultEnd {
		rows: u64,
		truncated: bool,
		counted: bool,
	},
	/// `(n rows affected)` for a statement without a result set.
	RowsAffected(u64),
	Message(ServerMessage),
	/// The batch finished (successfully or not).
	BatchFinished {
		batch: u32,
		elapsed_ms: u64,
	},
	/// An execution plan (`SET SHOWPLAN_XML` / `SET STATISTICS XML`), parsed on the server instead of a one-cell
	/// result set.
	Plan(Box<crate::plan::Plan>),
}

/// How a script run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecSummary {
	/// Current database afterwards (`USE` changes it).
	pub database: String,
	/// `@@TRANCOUNT` afterwards (`None` when it couldn't be read, e.g. the connection broke).
	pub open_transactions: Option<u32>,
	pub elapsed_ms: u64,
	/// Statements that failed.
	pub errors: u32,
	pub cancelled: bool,
}

/// Where a query window stands on the server (asked after a reconnect).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
	/// A script is still running in it.
	pub running: bool,
	pub database: String,
	/// `@@TRANCOUNT`; `None` while a script runs or when it can't be read.
	pub open_transactions: Option<u32>,
}

/// `SET TRANSACTION ISOLATION LEVEL`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Isolation {
	ReadUncommitted,
	#[default]
	ReadCommitted,
	RepeatableRead,
	Snapshot,
	Serializable,
}

/// `SET DEADLOCK_PRIORITY`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeadlockPriority {
	Low,
	#[default]
	Normal,
	High,
}

/// A query window's `SET` options (SSMS: Query → Query Options… → Execution). Defaults are SSMS's, except
/// `textsize` (2 MB instead of 2 GB, see `prepare_window.sql`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "one flag per SET option, as in SSMS's dialog"
)]
pub struct QueryOptions {
	/// `SET ROWCOUNT` (0 = all rows).
	pub rowcount: u32,
	/// `SET TEXTSIZE` in bytes.
	pub textsize: u32,
	pub nocount: bool,
	pub noexec: bool,
	pub parseonly: bool,
	pub concat_null_yields_null: bool,
	pub arithabort: bool,
	pub statistics_time: bool,
	pub statistics_io: bool,
	pub isolation: Isolation,
	pub deadlock_priority: DeadlockPriority,
	/// `SET LOCK_TIMEOUT` in milliseconds (-1 = wait forever).
	pub lock_timeout_ms: i32,
	pub xact_abort: bool,
	pub quoted_identifier: bool,
	pub ansi_null_dflt_on: bool,
	pub implicit_transactions: bool,
	pub cursor_close_on_commit: bool,
	pub ansi_padding: bool,
	pub ansi_warnings: bool,
	pub ansi_nulls: bool,
}

impl Default for QueryOptions {
	fn default() -> Self {
		Self {
			rowcount: 0,
			textsize: 2_097_152,
			nocount: false,
			noexec: false,
			parseonly: false,
			concat_null_yields_null: true,
			arithabort: true,
			statistics_time: false,
			statistics_io: false,
			isolation: Isolation::ReadCommitted,
			deadlock_priority: DeadlockPriority::Normal,
			lock_timeout_ms: -1,
			xact_abort: false,
			quoted_identifier: true,
			ansi_null_dflt_on: true,
			implicit_transactions: false,
			cursor_close_on_commit: false,
			ansi_padding: true,
			ansi_warnings: true,
			ansi_nulls: true,
		}
	}
}

impl QueryOptions {
	/// The options with every number in the range SQL Server accepts (`SET TEXTSIZE` 1…2^31-1, `SET ROWCOUNT`
	/// 0…2^31-1, `SET LOCK_TIMEOUT` -1 or more).
	#[must_use]
	pub fn clamped(self) -> Self {
		let max = i32::MAX.unsigned_abs();
		Self {
			rowcount: self.rowcount.min(max),
			textsize: self.textsize.clamp(1, max),
			lock_timeout_ms: self.lock_timeout_ms.max(-1),
			..self
		}
	}
}

/// Longest script kept in the query history (bytes); longer ones are cut at a character boundary.
pub const MAX_HISTORY_TEXT: usize = 64 * 1024;
/// Script text sent with a history list entry (bytes); the full text is fetched per entry.
pub const HISTORY_PREVIEW: usize = 2 * 1024;

/// A script that ran in a query window, as kept in the user's query history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
	pub id: crate::Id,
	pub server: crate::RegistrationId,
	/// `@@SERVERNAME` when it ran (the saved server may since be renamed or deleted).
	pub server_name: String,
	pub database: String,
	pub text: String,
	/// `text` is only the start of the script (list previews).
	pub truncated: bool,
	pub started_at: crate::Timestamp,
	pub elapsed_ms: u64,
	pub errors: u32,
	pub cancelled: bool,
}

/// `text` cut to at most `max` bytes at a character boundary, and whether it was cut.
pub fn clip(text: &str, max: usize) -> (&str, bool) {
	if text.len() <= max {
		return (text, false);
	}
	let mut end = max;
	while !text.is_char_boundary(end) {
		end -= 1;
	}
	(&text[..end], true)
}

/// One bit per row, set for NULL (or, in [`ColumnData::Bool`], for `true`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bits(Vec<u8>);

impl Bits {
	pub fn get(&self, i: usize) -> bool {
		self.0.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0)
	}

	fn set(&mut self, i: usize, on: bool) {
		if self.0.len() <= i / 8 {
			self.0.resize(i / 8 + 1, 0);
		}
		if on {
			self.0[i / 8] |= 1 << (i % 8);
		}
	}
}

/// How text cells are shown: plain text, a right-aligned exact number, or a date/GUID/… in canonical form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextKind {
	Text,
	Decimal,
	Other,
}

/// One column of a [`RowBatch`]: typed values plus a null bitmap. Strings share one arena (`ends[i]` is where row
/// `i` ends), so a batch is a handful of allocations instead of one per cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ColumnData {
	Int {
		values: Vec<i64>,
		nulls: Bits,
	},
	Float {
		values: Vec<f64>,
		nulls: Bits,
	},
	Bool {
		values: Bits,
		nulls: Bits,
	},
	Text {
		kind: TextKind,
		arena: String,
		#[serde(with = "lengths")]
		ends: Vec<u32>,
		nulls: Bits,
	},
	Binary {
		arena: Vec<u8>,
		#[serde(with = "lengths")]
		ends: Vec<u32>,
		nulls: Bits,
	},
	/// Cells of different types (e.g. `sql_variant`).
	Mixed(Vec<Value>),
}

/// End offsets are kept in memory (O(1) cell access) but sent as lengths, which are mostly one-byte varints.
mod lengths {
	use serde::{Deserialize, Deserializer, Serialize, Serializer};

	#[allow(clippy::ptr_arg, reason = "serde `with` passes the field type")]
	pub(super) fn serialize<S: Serializer>(ends: &Vec<u32>, s: S) -> Result<S::Ok, S::Error> {
		let mut previous = 0;
		let lens: Vec<u32> = ends
			.iter()
			.map(|&end| {
				let len = end.saturating_sub(previous);
				previous = end;
				len
			})
			.collect();
		lens.serialize(s)
	}

	pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u32>, D::Error> {
		let mut end = 0_u32;
		Ok(
			Vec::<u32>::deserialize(d)?
				.into_iter()
				.map(|len| {
					end = end.saturating_add(len);
					end
				})
				.collect(),
		)
	}
}

/// A borrowed cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cell<'a> {
	Null,
	Bool(bool),
	Int(i64),
	Float(f64),
	Text(TextKind, &'a str),
	Binary(&'a [u8]),
}

fn span(ends: &[u32], row: usize) -> std::ops::Range<usize> {
	let start = if row == 0 { 0 } else { ends[row - 1] as usize };
	start..ends[row] as usize
}

impl ColumnData {
	/// An empty column shaped for `v` (the column's first non-null value decides).
	fn for_value(v: &Value) -> Option<Self> {
		Some(match v {
			Value::Null => return None,
			Value::Bool(_) => Self::Bool {
				values: Bits::default(),
				nulls: Bits::default(),
			},
			Value::Int(_) => Self::Int {
				values: Vec::new(),
				nulls: Bits::default(),
			},
			Value::Float(_) => Self::Float {
				values: Vec::new(),
				nulls: Bits::default(),
			},
			Value::Decimal(_) | Value::Text(_) | Value::Other(_) => Self::Text {
				kind: match v {
					Value::Decimal(_) => TextKind::Decimal,
					Value::Text(_) => TextKind::Text,
					_ => TextKind::Other,
				},
				arena: String::new(),
				ends: Vec::new(),
				nulls: Bits::default(),
			},
			Value::Binary(_) => Self::Binary {
				arena: Vec::new(),
				ends: Vec::new(),
				nulls: Bits::default(),
			},
		})
	}

	/// Appends row `row`; `false` when `v` doesn't fit this column's type.
	fn push(&mut self, row: usize, v: &Value) -> bool {
		let null = matches!(v, Value::Null);
		let end = |len: usize| u32::try_from(len).unwrap_or(u32::MAX);
		match (self, v) {
			(Self::Mixed(cells), v) => cells.push(v.clone()),
			(Self::Int { values, nulls }, Value::Int(n)) => {
				values.push(*n);
				nulls.set(row, false);
			}
			(Self::Float { values, nulls }, Value::Float(f)) => {
				values.push(*f);
				nulls.set(row, false);
			}
			(Self::Bool { values, nulls }, Value::Bool(b)) => {
				values.set(row, *b);
				nulls.set(row, false);
			}
			(Self::Text { kind, arena, ends, .. }, Value::Decimal(s) | Value::Text(s) | Value::Other(s))
				if *kind == text_kind(v) =>
			{
				arena.push_str(s);
				ends.push(end(arena.len()));
			}
			(Self::Binary { arena, ends, .. }, Value::Binary(b)) => {
				arena.extend_from_slice(b);
				ends.push(end(arena.len()));
			}
			(Self::Int { values, nulls }, Value::Null) => {
				values.push(0);
				nulls.set(row, true);
			}
			(Self::Float { values, nulls }, Value::Null) => {
				values.push(0.0);
				nulls.set(row, true);
			}
			(Self::Bool { nulls, .. }, Value::Null) => nulls.set(row, true),
			(Self::Text { arena, ends, nulls, .. }, Value::Null) => {
				ends.push(end(arena.len()));
				nulls.set(row, true);
			}
			(Self::Binary { arena, ends, nulls }, Value::Null) => {
				ends.push(end(arena.len()));
				nulls.set(row, true);
			}
			_ => return null,
		}
		true
	}

	pub fn cell(&self, row: usize) -> Cell<'_> {
		match self {
			Self::Mixed(cells) => match cells.get(row) {
				None | Some(Value::Null) => Cell::Null,
				Some(Value::Bool(b)) => Cell::Bool(*b),
				Some(Value::Int(n)) => Cell::Int(*n),
				Some(Value::Float(f)) => Cell::Float(*f),
				Some(v @ (Value::Decimal(s) | Value::Text(s) | Value::Other(s))) => Cell::Text(text_kind(v), s),
				Some(Value::Binary(b)) => Cell::Binary(b),
			},
			Self::Int { nulls, .. } | Self::Float { nulls, .. } | Self::Bool { nulls, .. } if nulls.get(row) => Cell::Null,
			Self::Text { nulls, .. } | Self::Binary { nulls, .. } if nulls.get(row) => Cell::Null,
			Self::Int { values, .. } => values.get(row).map_or(Cell::Null, |n| Cell::Int(*n)),
			Self::Float { values, .. } => values.get(row).map_or(Cell::Null, |f| Cell::Float(*f)),
			Self::Bool { values, .. } => Cell::Bool(values.get(row)),
			Self::Text { kind, arena, ends, .. } => {
				if row < ends.len() {
					arena.get(span(ends, row)).map_or(Cell::Null, |s| Cell::Text(*kind, s))
				} else {
					Cell::Null
				}
			}
			Self::Binary { arena, ends, .. } => {
				if row < ends.len() {
					arena.get(span(ends, row)).map_or(Cell::Null, Cell::Binary)
				} else {
					Cell::Null
				}
			}
		}
	}

	fn to_values(&self, rows: usize) -> Vec<Value> {
		(0..rows).map(|r| self.cell(r).to_value()).collect()
	}
}

fn text_kind(v: &Value) -> TextKind {
	match v {
		Value::Decimal(_) => TextKind::Decimal,
		Value::Other(_) => TextKind::Other,
		_ => TextKind::Text,
	}
}

impl Cell<'_> {
	pub fn to_value(self) -> Value {
		match self {
			Self::Null => Value::Null,
			Self::Bool(b) => Value::Bool(b),
			Self::Int(n) => Value::Int(n),
			Self::Float(f) => Value::Float(f),
			Self::Text(TextKind::Text, s) => Value::Text(s.to_owned()),
			Self::Text(TextKind::Decimal, s) => Value::Decimal(s.to_owned()),
			Self::Text(TextKind::Other, s) => Value::Other(s.to_owned()),
			Self::Binary(b) => Value::Binary(b.to_vec()),
		}
	}
}

/// Rows of one result set in columnar form (what streams to the browser).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RowBatch {
	pub rows: u32,
	/// `None` while a column has only seen NULLs.
	pub columns: Vec<Option<ColumnData>>,
}

impl RowBatch {
	pub fn new(columns: usize) -> Self {
		Self {
			rows: 0,
			columns: vec![None; columns],
		}
	}

	pub fn len(&self) -> usize {
		self.rows as usize
	}

	pub fn is_empty(&self) -> bool {
		self.rows == 0
	}

	/// Appends a row (missing trailing cells are NULL).
	pub fn push(&mut self, row: &[Value]) {
		let index = self.len();
		for (c, column) in self.columns.iter_mut().enumerate() {
			let v = row.get(c).unwrap_or(&Value::Null);
			if column.is_none() {
				if matches!(v, Value::Null) {
					continue;
				}
				// Earlier rows were all NULL.
				let mut data = ColumnData::for_value(v).unwrap_or(ColumnData::Mixed(Vec::new()));
				for r in 0..index {
					data.push(r, &Value::Null);
				}
				*column = Some(data);
			}
			let data = column
				.as_mut()
				.unwrap_or_else(|| unreachable!("column initialised above"));
			if !data.push(index, v) {
				let mut cells = data.to_values(index);
				cells.push(v.clone());
				*data = ColumnData::Mixed(cells);
			}
		}
		self.rows += 1;
	}

	pub fn cell(&self, row: usize, column: usize) -> Cell<'_> {
		match self.columns.get(column) {
			Some(Some(data)) if row < self.len() => data.cell(row),
			_ => Cell::Null,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample(rows: usize) -> Vec<Vec<Value>> {
		(0..rows)
			.map(|i| {
				vec![
					Value::Int(1_000_000 + i64::try_from(i).expect("small") * 13),
					Value::Text(format!("object_name_{}", i * 7919 % 100_003)),
					if i % 5 == 0 {
						Value::Null
					} else {
						Value::Decimal(format!("{i}.50"))
					},
					Value::Other("2024-02-29 13:45:30.997".into()),
					Value::Bool(i % 2 == 0),
				]
			})
			.collect()
	}

	#[test]
	fn a_column_describes_itself_for_its_header() {
		let price = Column {
			name: "price".into(),
			nullable: true,
			type_name: "decimal(18,2)".into(),
		};
		assert_eq!(price.describe(), "price (decimal(18,2), null)");
		assert_eq!(Column::untyped("", false).describe(), "(No column name) (not null)");
	}

	#[test]
	fn text_is_clipped_on_a_character_boundary() {
		let long = "é".repeat(MAX_HISTORY_TEXT);
		let (clipped, cut) = clip(&long, MAX_HISTORY_TEXT);
		assert!(cut && clipped.len() <= MAX_HISTORY_TEXT);
		assert!(clipped.chars().all(|c| c == 'é'));
		assert_eq!(clip("SELECT 1", 3), ("SEL", true));
		assert_eq!(clip("SELECT 1", 100), ("SELECT 1", false));
	}

	#[test]
	fn cells_round_trip() {
		let rows = sample(100);
		let mut batch = RowBatch::new(5);
		for row in &rows {
			batch.push(row);
		}
		for (r, row) in rows.iter().enumerate() {
			for (c, v) in row.iter().enumerate() {
				assert_eq!(&batch.cell(r, c).to_value(), v, "row {r} col {c}");
			}
		}
		let bytes = postcard::to_allocvec(&batch).expect("encode");
		assert_eq!(postcard::from_bytes::<RowBatch>(&bytes).expect("decode"), batch);
	}

	#[test]
	fn leading_nulls_and_type_changes() {
		let mut batch = RowBatch::new(2);
		batch.push(&[Value::Null, Value::Int(1)]);
		batch.push(&[Value::Null, Value::Text("x".into())]);
		batch.push(&[Value::Text("late".into()), Value::Null]);
		assert_eq!(batch.cell(0, 0), Cell::Null);
		assert_eq!(batch.cell(2, 0), Cell::Text(TextKind::Text, "late"));
		assert_eq!(batch.cell(0, 1), Cell::Int(1));
		assert_eq!(batch.cell(1, 1), Cell::Text(TextKind::Text, "x"));
		assert_eq!(batch.cell(2, 1), Cell::Null);
		assert!(matches!(batch.columns[1], Some(ColumnData::Mixed(_))));
		assert_eq!(batch.cell(9, 9), Cell::Null);
	}

	#[test]
	fn columnar_is_smaller_than_rows_on_the_wire() {
		let rows = sample(10_000);
		let mut batch = RowBatch::new(5);
		for row in &rows {
			batch.push(row);
		}
		let columnar = postcard::to_allocvec(&batch).expect("encode").len();
		let row_wise = postcard::to_allocvec(&rows).expect("encode").len();
		assert!(
			columnar * 100 < row_wise * 92,
			"columnar {columnar} B vs rows {row_wise} B"
		);
	}
}
