//! Results to File: result sets written as CSV while they stream in, kept by the browser as file parts instead of
//! grids, so a run can save far more rows than a window shows (up to the server's row limit).

use ssmw_domain::query::{Column, RowBatch};

use crate::features::query::export::field;
use crate::features::query::results::cell_text;

/// Text gathered before it is handed to the browser as one part.
const PART: usize = 1 << 20;

pub(crate) struct ResultsFile {
	parts: js_sys::Array,
	buffer: String,
	columns: usize,
	pub(crate) result_sets: u32,
	pub(crate) rows: u64,
}

impl ResultsFile {
	pub(crate) fn new() -> Self {
		Self {
			parts: js_sys::Array::new(),
			buffer: String::new(),
			columns: 0,
			result_sets: 0,
			rows: 0,
		}
	}

	fn line(&mut self, fields: impl Iterator<Item = String>) {
		for (i, f) in fields.enumerate() {
			if i > 0 {
				self.buffer.push(',');
			}
			self.buffer.push_str(&f);
		}
		self.buffer.push_str("\r\n");
		if self.buffer.len() >= PART {
			self.flush();
		}
	}

	fn flush(&mut self) {
		if !self.buffer.is_empty() {
			self.parts.push(&wasm_bindgen::JsValue::from_str(&self.buffer));
			self.buffer.clear();
		}
	}

	/// A result set starts: a blank line after the one before, then its column names.
	pub(crate) fn columns(&mut self, columns: &[Column]) {
		if self.result_sets > 0 {
			self.buffer.push_str("\r\n");
		}
		self.result_sets += 1;
		self.columns = columns.len();
		self.line(columns.iter().map(|c| field(&c.name, ',')));
	}

	pub(crate) fn rows(&mut self, batch: &RowBatch) {
		for r in 0..batch.len() {
			self.line((0..self.columns).map(|c| field(&cell_text(batch.cell(r, c)), ',')));
		}
		self.rows += batch.len() as u64;
	}

	/// The parts to download.
	pub(crate) fn finish(mut self) -> js_sys::Array {
		self.flush();
		self.parts
	}
}
