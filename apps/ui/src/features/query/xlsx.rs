//! "Save as… Excel": a result set as an `.xlsx` workbook built in the browser — one sheet, a bold, frozen header
//! row, numbers as numbers and everything else as text.

use std::fmt::Write as _;

use ssmw_domain::query::{Cell, Column, RowBatch, TextKind};

use crate::features::query::results::{Grid, cell_text};
use crate::zip::{ZipFile, zip};

/// Rows a sheet holds (Excel's limit, header included).
pub(crate) const MAX_ROWS: usize = 1_048_576;
/// Characters a cell holds (Excel's limit).
const MAX_CELL_CHARS: usize = 32_767;
/// Digits Excel keeps in a number; longer exact numerics are written as text so none are lost.
const MAX_DIGITS: usize = 15;

/// Text made safe for XML 1.0: markup escaped, control characters other than tab and line breaks dropped.
fn escape(out: &mut String, text: &str) {
	for c in text.chars().take(MAX_CELL_CHARS) {
		match c {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' => out.push_str("&quot;"),
			'\t' | '\n' | '\r' => out.push(c),
			c if c < ' ' || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
			c => out.push(c),
		}
	}
}

fn text_cell(out: &mut String, text: &str, style: u8) {
	let _ = write!(out, r#"<c t="inlineStr" s="{style}"><is><t xml:space="preserve">"#);
	escape(out, text);
	out.push_str("</t></is></c>");
}

/// A number Excel can hold exactly: at most 15 significant digits.
fn exact_number(text: &str) -> bool {
	let digits = text.chars().filter(char::is_ascii_digit).count();
	let leading_zeros = text
		.trim_start_matches('-')
		.chars()
		.take_while(|c| *c == '0' || *c == '.')
		.filter(|c| *c == '0')
		.count();
	digits.saturating_sub(leading_zeros) <= MAX_DIGITS && text.parse::<f64>().is_ok_and(f64::is_finite)
}

fn cell(out: &mut String, value: Cell<'_>) {
	match value {
		Cell::Null => out.push_str("<c/>"),
		Cell::Bool(b) => {
			let _ = write!(out, r#"<c t="b"><v>{}</v></c>"#, u8::from(b));
		}
		Cell::Int(n) if n.unsigned_abs() < (1 << 53) => {
			let _ = write!(out, "<c><v>{n}</v></c>");
		}
		Cell::Float(f) if f.is_finite() => {
			let _ = write!(out, "<c><v>{f}</v></c>");
		}
		Cell::Text(TextKind::Decimal, s) if exact_number(s) => {
			let _ = write!(out, "<c><v>{s}</v></c>");
		}
		other => text_cell(out, &cell_text(other), 0),
	}
}

const SHEET: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><sheetData>"#;
const SHEET_END: &str = "</sheetData></worksheet>";

/// What a sheet begins with: the names of the columns.
fn sheet_start(out: &mut String, columns: &[Column]) {
	out.push_str(SHEET);
	out.push_str("<row>");
	for (i, c) in columns.iter().enumerate() {
		if c.name.is_empty() {
			text_cell(out, &format!("Column{}", i + 1), 1);
		} else {
			text_cell(out, &c.name, 1);
		}
	}
	out.push_str("</row>");
}

fn row<'a>(out: &mut String, cells: impl Iterator<Item = Cell<'a>>) {
	out.push_str("<row>");
	cells.for_each(|c| cell(out, c));
	out.push_str("</row>");
}

/// The worksheet: header row, then the rows the browser holds (at most [`MAX_ROWS`] in all).
fn sheet(grid: &Grid) -> String {
	let mut out = String::new();
	sheet_start(&mut out, &grid.columns);
	for r in 0..grid.loaded.min(MAX_ROWS - 1) {
		row(&mut out, (0..grid.columns.len()).map(|c| grid.cell(r, c)));
	}
	out.push_str(SHEET_END);
	out
}

/// The parts every workbook has: what is in it, for so many sheets.
fn about(sheets: usize) -> [(&'static str, String); 5] {
	const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
	let each = |with: &dyn Fn(usize) -> String| (1..=sheets).map(with).collect::<String>();
	let types = each(&|n| {
		format!(
			r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
		)
	});
	let names = each(&|n| {
		let name = if n == 1 {
			"Results".to_owned()
		} else {
			format!("Results {n}")
		};
		format!(r#"<sheet name="{name}" sheetId="{n}" r:id="rId{n}"/>"#)
	});
	let places = each(&|n| {
		format!(
			r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{n}.xml"/>"#
		)
	});
	[
		(
			"[Content_Types].xml",
			format!(
				r#"{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{types}<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#
			),
		),
		("_rels/.rels", RELS.to_owned()),
		(
			"xl/workbook.xml",
			format!(
				r#"{HEAD}<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{names}</sheets></workbook>"#
			),
		),
		(
			"xl/_rels/workbook.xml.rels",
			format!(
				r#"{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{places}<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
				sheets + 1
			),
		),
		("xl/styles.xml", STYLES.to_owned()),
	]
}

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
/// Style 0: plain; style 1: bold (the header).
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs></styleSheet>"#;

/// The workbook, or `None` when it would be too large for a zip.
pub(crate) fn workbook(grid: &Grid) -> Option<Vec<u8>> {
	let sheet = sheet(grid);
	let about = about(1);
	let mut files: Vec<(&str, &[u8])> = about.iter().map(|(name, text)| (*name, text.as_bytes())).collect();
	files.push(("xl/worksheets/sheet1.xml", sheet.as_bytes()));
	zip(&files)
}

/// A workbook that is written while its rows are read. Rows that don't fit on a sheet go on with the next one.
pub(crate) struct WorkbookFile {
	zip: ZipFile,
	columns: Vec<Column>,
	text: String,
	sheets: usize,
	/// On the sheet in work, with the header.
	rows: usize,
}

impl WorkbookFile {
	pub(crate) fn new(columns: Vec<Column>) -> Self {
		let mut file = Self {
			zip: ZipFile::new(),
			columns,
			text: String::new(),
			sheets: 0,
			rows: 0,
		};
		file.next_sheet();
		file
	}

	fn flush(&mut self) {
		self.zip.add(self.text.as_bytes());
		self.text.clear();
	}

	fn next_sheet(&mut self) {
		if self.sheets > 0 {
			self.text.push_str(SHEET_END);
			self.flush();
		}
		self.sheets += 1;
		self.rows = 1;
		self.zip.file(&format!("xl/worksheets/sheet{}.xml", self.sheets));
		sheet_start(&mut self.text, &self.columns);
	}

	pub(crate) fn rows(&mut self, batch: &RowBatch) {
		for r in 0..batch.len() {
			if self.rows == MAX_ROWS {
				self.next_sheet();
			}
			self.rows += 1;
			row(&mut self.text, (0..self.columns.len()).map(|c| batch.cell(r, c)));
			if self.text.len() >= 1 << 20 {
				self.flush();
			}
		}
	}

	/// The parts to save; `None`: too large for a zip.
	pub(crate) fn finish(mut self) -> Option<js_sys::Array> {
		self.text.push_str(SHEET_END);
		self.flush();
		for (name, text) in about(self.sheets) {
			self.zip.file(name);
			self.zip.add(text.as_bytes());
		}
		self.zip.finish()
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::query::{Column, RowBatch, Value};

	use super::*;

	#[test]
	fn cells_keep_numbers_exact_and_text_safe() {
		let mut grid = Grid::new(vec![
			Column::untyped("", true),
			Column::untyped("price", true),
			Column::untyped("note", true),
		]);
		let mut batch = RowBatch::new(3);
		batch.push(&[
			Value::Int(1 << 60),
			Value::Decimal("12.50".into()),
			Value::Text("a<b & \u{1}c".into()),
		]);
		batch.push(&[
			Value::Int(7),
			Value::Decimal("1234567890.1234567890".into()),
			Value::Null,
		]);
		grid.push(batch);
		let xml = sheet(&grid);
		assert!(xml.contains(r#"<t xml:space="preserve">Column1</t>"#), "{xml}");
		// Too large for a double: text. Fits: a number.
		assert!(
			xml.contains(r#"<t xml:space="preserve">1152921504606846976</t>"#),
			"{xml}"
		);
		assert!(xml.contains("<c><v>12.50</v></c>"), "{xml}");
		assert!(
			xml.contains(r#"<t xml:space="preserve">1234567890.1234567890</t>"#),
			"{xml}"
		);
		assert!(xml.contains(r#"<t xml:space="preserve">a&lt;b &amp; c</t>"#), "{xml}");
		assert!(xml.contains("<row><c><v>7</v></c>"), "{xml}");

		let file = workbook(&grid).expect("zip");
		assert_eq!(&file[..4], b"PK\x03\x04");
		// End of central directory: six entries.
		let end = &file[file.len() - 22..];
		assert_eq!(&end[..4], b"PK\x05\x06");
		assert_eq!(u16::from_le_bytes([end[10], end[11]]), 6);
	}
}
