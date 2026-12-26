//! "Save as… Excel": a result set as an `.xlsx` workbook built in the browser — one sheet, a bold, frozen header
//! row, numbers as numbers and everything else as text. The zip is written without compression (no deflate code in
//! the page); spreadsheet programs open it as usual.

use std::fmt::Write as _;

use ssmw_domain::query::{Cell, TextKind};

use crate::features::query::results::{Grid, cell_text};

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

/// The worksheet: header row, then the rows the browser holds (at most [`MAX_ROWS`] in all).
fn sheet(grid: &Grid) -> String {
	let mut out = String::from(
		r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><sheetData><row>"#,
	);
	for (i, c) in grid.columns.iter().enumerate() {
		let name = if c.name.is_empty() {
			format!("Column{}", i + 1)
		} else {
			c.name.clone()
		};
		text_cell(&mut out, &name, 1);
	}
	out.push_str("</row>");
	for r in 0..grid.loaded.min(MAX_ROWS - 1) {
		out.push_str("<row>");
		for c in 0..grid.columns.len() {
			cell(&mut out, grid.cell(r, c));
		}
		out.push_str("</row>");
	}
	out.push_str("</sheetData></worksheet>");
	out
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;
const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const WORKBOOK: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Results" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const WORKBOOK_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
/// Style 0: plain; style 1: bold (the header).
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs></styleSheet>"#;

/// CRC-32 (IEEE), as zip wants it.
fn crc32(bytes: &[u8]) -> u32 {
	let mut crc = !0_u32;
	for &b in bytes {
		crc ^= u32::from(b);
		for _ in 0..8 {
			crc = if crc & 1 == 1 {
				(crc >> 1) ^ 0xEDB8_8320
			} else {
				crc >> 1
			};
		}
	}
	!crc
}

/// A zip of stored (uncompressed) files. `None` past the 4 GiB a zip without its 64-bit extension can hold.
fn zip(files: &[(&str, &[u8])]) -> Option<Vec<u8>> {
	let mut out = Vec::new();
	let mut central = Vec::new();
	for (name, data) in files {
		let offset = u32::try_from(out.len()).ok()?;
		let size = u32::try_from(data.len()).ok()?;
		let name_len = u16::try_from(name.len()).ok()?;
		let crc = crc32(data);
		// Local header: signature, version 2.0, no flags, stored, no time, CRC, sizes, name.
		out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
		out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
		out.extend_from_slice(&crc.to_le_bytes());
		out.extend_from_slice(&size.to_le_bytes());
		out.extend_from_slice(&size.to_le_bytes());
		out.extend_from_slice(&name_len.to_le_bytes());
		out.extend_from_slice(&0_u16.to_le_bytes());
		out.extend_from_slice(name.as_bytes());
		out.extend_from_slice(data);
		// Central directory entry.
		central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
		central.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
		central.extend_from_slice(&crc.to_le_bytes());
		central.extend_from_slice(&size.to_le_bytes());
		central.extend_from_slice(&size.to_le_bytes());
		central.extend_from_slice(&name_len.to_le_bytes());
		central.extend_from_slice(&[0; 12]);
		central.extend_from_slice(&offset.to_le_bytes());
		central.extend_from_slice(name.as_bytes());
	}
	let at = u32::try_from(out.len()).ok()?;
	let count = u16::try_from(files.len()).ok()?;
	let central_len = u32::try_from(central.len()).ok()?;
	out.extend_from_slice(&central);
	out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
	out.extend_from_slice(&[0; 4]);
	out.extend_from_slice(&count.to_le_bytes());
	out.extend_from_slice(&count.to_le_bytes());
	out.extend_from_slice(&central_len.to_le_bytes());
	out.extend_from_slice(&at.to_le_bytes());
	out.extend_from_slice(&[0; 2]);
	u32::try_from(out.len()).ok()?;
	Some(out)
}

/// The workbook, or `None` when it would be too large for a zip.
pub(crate) fn workbook(grid: &Grid) -> Option<Vec<u8>> {
	let sheet = sheet(grid);
	zip(&[
		("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
		("_rels/.rels", RELS.as_bytes()),
		("xl/workbook.xml", WORKBOOK.as_bytes()),
		("xl/_rels/workbook.xml.rels", WORKBOOK_RELS.as_bytes()),
		("xl/styles.xml", STYLES.as_bytes()),
		("xl/worksheets/sheet1.xml", sheet.as_bytes()),
	])
}

#[cfg(test)]
mod tests {
	use ssmw_domain::query::{Column, RowBatch, Value};

	use super::*;

	#[test]
	fn crc_matches_the_standard_check_value() {
		assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
	}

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
