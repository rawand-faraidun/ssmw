//! Reads tables out of files: CSV and its like, JSON, Excel workbooks. Says of which type each column is, and writes
//! its values as SQL Server reads them whatever its language is.
//!
//! Files come from anywhere: nothing here fails on odd input other than with an error, and nothing grows beyond a small
//! multiple of the input.

pub mod csv;
pub mod json;
pub mod kinds;
pub mod xlsx;

/// A row as it was read: the line (or row) of the file it began in, and its fields. `None`: nothing there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
	pub line: u64,
	pub fields: Vec<Option<String>>,
}

/// Why a file can't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unreadable {
	#[error("line {line}: a quoted field doesn't end")]
	OpenQuote { line: u64 },
	#[error("line {line}: {what}")]
	Json { line: u64, what: &'static str },
	#[error("this isn't an Excel workbook (.xlsx)")]
	NotAWorkbook,
	#[error("the workbook is damaged")]
	Damaged,
	#[error("the workbook is encrypted or packed in a way SSMW doesn't read")]
	Packed,
	#[error("the workbook is too large to read in a browser")]
	TooLarge,
}
