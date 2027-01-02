//! The file of an import: which kind it is, and its rows, read a piece at a time. A text file may have any size; JSON and
//! workbooks are held in memory.

use std::collections::HashMap;
use std::rc::Rc;

use ssmw_tabular::csv::{Dialect, Reader, guess, names_like};
use ssmw_tabular::kinds::Guess;
use ssmw_tabular::xlsx::{self, Book, Entry};
use ssmw_tabular::{Row, Unreadable, json};
use ssmw_ui_kit::known;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, File, Response, TextDecodeOptions, TextDecoder};

use super::reader::Stop;

/// Bytes of a text file that are read at once.
const PIECE: f64 = 1_048_576.0;
/// What a page can hold of a file that has to be read as a whole.
const WHOLE: f64 = 200.0 * 1_048_576.0;
/// Rows shown before the import.
pub(super) const PREVIEW: usize = 20;
/// SQL Server's limit for a table.
pub(super) const MOST_COLUMNS: usize = 1024;

/// What a text file can be written in: the browser's name for it, and what people call it.
pub(super) const ENCODINGS: [(&str, &str); 9] = [
	("utf-8", "UTF-8"),
	("utf-16le", "UTF-16 LE"),
	("utf-16be", "UTF-16 BE"),
	("windows-1252", "Windows 1252 (Western)"),
	("windows-1250", "Windows 1250 (Central European)"),
	("windows-1251", "Windows 1251 (Cyrillic)"),
	("windows-1254", "Windows 1254 (Turkish)"),
	("windows-1256", "Windows 1256 (Arabic)"),
	("shift_jis", "Shift JIS"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FileKind {
	Text,
	Json,
	Workbook,
}

/// How a file is read.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct How {
	pub(super) kind: FileKind,
	pub(super) encoding: &'static str,
	pub(super) dialect: Dialect,
	/// The first row has the names.
	pub(super) header: bool,
	/// The word `NULL` in a text file stands for no value.
	pub(super) null_word: bool,
	/// The sheet of a workbook.
	pub(super) sheet: usize,
}

/// A workbook that is open.
struct Workbook {
	bytes: Vec<u8>,
	entries: Vec<Entry>,
	sheets: Vec<(String, String)>,
	book: Book,
}

/// The rows of a file that is in memory, with the names of their columns when it has some.
struct Held {
	names: Option<Vec<String>>,
	rows: Vec<Row>,
}

/// A file that was chosen.
#[derive(Clone)]
pub(super) struct Source {
	file: File,
	workbook: Option<Rc<Workbook>>,
}

/// What is in a file, after reading all of it once.
#[derive(Debug, Clone, Default)]
pub(super) struct Contents {
	pub(super) names: Vec<String>,
	pub(super) guesses: Vec<Guess>,
	/// Without the row of the names.
	pub(super) rows: u64,
	pub(super) first: Vec<Row>,
}

fn unreadable(why: Unreadable) -> String {
	match why {
		Unreadable::OpenQuote { line } => t!("Line {0}: a quoted text doesn't end.", 0 = line),
		Unreadable::Json { line, what } => format!("{}: {}", t!("Line {0}", 0 = line), known(what)),
		Unreadable::NotAWorkbook => t!("This isn't an Excel workbook (.xlsx).").to_owned(),
		Unreadable::Damaged => t!("The workbook is damaged.").to_owned(),
		Unreadable::Packed => t!("The workbook is encrypted, or packed in a way SSMW doesn't read.").to_owned(),
		Unreadable::TooLarge => t!("The workbook is too large for a page.").to_owned(),
	}
}

fn failed(_: wasm_bindgen::JsValue) -> String {
	t!("The file can't be read. Was it changed or moved?").to_owned()
}

async fn bytes(file: &Blob, from: f64, to: f64) -> Result<Vec<u8>, String> {
	let piece = file.slice_with_f64_and_f64(from, to.min(file.size())).map_err(failed)?;
	let buffer = JsFuture::from(piece.array_buffer()).await.map_err(failed)?;
	Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

async fn all_bytes(file: &Blob) -> Result<Vec<u8>, String> {
	if file.size() > WHOLE {
		return Err(t!("Files of this kind can have 200 MB. CSV files can be larger.").to_owned());
	}
	bytes(file, 0.0, file.size()).await
}

/// Unpacks what a zip has packed with deflate: the browser can.
async fn inflate(packed: &[u8]) -> Result<Vec<u8>, String> {
	let damaged = |_| unreadable(Unreadable::Damaged);
	// `web-sys` doesn't have it yet.
	let stream = js_sys::Reflect::get(&js_sys::global(), &"DecompressionStream".into())
		.and_then(JsCast::dyn_into::<js_sys::Function>)
		.and_then(|make| js_sys::Reflect::construct(&make, &js_sys::Array::of1(&"deflate-raw".into())))
		.map_err(damaged)?;
	let blob = Blob::new_with_u8_array_sequence(&crate::files::parts_of(packed)).map_err(damaged)?;
	let packed = blob.stream();
	let unpacked = js_sys::Reflect::get(&packed, &"pipeThrough".into())
		.and_then(JsCast::dyn_into::<js_sys::Function>)
		.and_then(|pipe| pipe.call1(&packed, &stream))
		.map_err(damaged)?;
	let response = Response::new_with_opt_readable_stream(Some(unpacked.unchecked_ref())).map_err(damaged)?;
	let buffer = JsFuture::from(response.array_buffer().map_err(damaged)?)
		.await
		.map_err(damaged)?;
	Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

impl Workbook {
	async fn part(&self, name: &str) -> Result<String, String> {
		let Some(entry) = self.entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)) else {
			return Ok(String::new());
		};
		let packed = &self.bytes[entry.start..entry.start + entry.packed];
		let bytes = if entry.deflated {
			inflate(packed).await?
		} else {
			packed.to_vec()
		};
		Ok(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
	}

	async fn open(bytes: Vec<u8>) -> Result<Self, String> {
		let entries = xlsx::entries(&bytes).map_err(unreadable)?;
		let mut book = Self {
			bytes,
			entries,
			sheets: Vec::new(),
			book: Book::default(),
		};
		let workbook = book.part("xl/workbook.xml").await?;
		let relations = book.part("xl/_rels/workbook.xml.rels").await?;
		(book.sheets, book.book.from_1904) = xlsx::sheets(&workbook, &relations);
		if book.sheets.is_empty() {
			return Err(unreadable(Unreadable::NotAWorkbook));
		}
		book.book.shared = xlsx::shared_strings(&book.part("xl/sharedStrings.xml").await?);
		book.book.styles = xlsx::styles(&book.part("xl/styles.xml").await?);
		Ok(book)
	}
}

/// The encoding of a text from its first bytes.
fn encoding(first: &[u8], whole: bool) -> &'static str {
	match first {
		[0xEF, 0xBB, 0xBF, ..] => return "utf-8",
		[0xFF, 0xFE, ..] => return "utf-16le",
		[0xFE, 0xFF, ..] => return "utf-16be",
		_ => {}
	}
	// Latin letters in UTF-16 have a zero beside them.
	let zeros = |odd: usize| {
		first
			.iter()
			.take(2000)
			.skip(odd)
			.step_by(2)
			.filter(|b| **b == 0)
			.count()
	};
	let half = first.len().min(2000) / 2;
	if half > 1 && zeros(1) * 10 > half * 4 {
		return "utf-16le";
	}
	if half > 1 && zeros(0) * 10 > half * 4 {
		return "utf-16be";
	}
	match std::str::from_utf8(first) {
		Ok(_) => "utf-8",
		// Cut inside a letter.
		Err(e) if !whole && e.error_len().is_none() => "utf-8",
		Err(_) => "windows-1252",
	}
}

fn decode(decoder: &TextDecoder, bytes: &[u8], more: bool) -> Result<String, String> {
	let options = TextDecodeOptions::new();
	options.set_stream(more);
	let decoded = decoder.decode_with_js_u8_array_and_options(&js_sys::Uint8Array::from(bytes), &options);
	decoded.map_err(failed)
}

fn decoder(encoding: &str) -> Result<TextDecoder, String> {
	TextDecoder::new_with_label(encoding).map_err(failed)
}

impl Source {
	/// Opens a file and looks at its beginning.
	pub(super) async fn open(file: File) -> Result<(Self, How), String> {
		let name = file.name().to_lowercase();
		let first = bytes(&file, 0.0, 262_144.0).await?;
		let whole = file.size() <= 262_144.0;
		let mut how = How {
			kind: FileKind::Text,
			encoding: encoding(&first, whole),
			dialect: Dialect::default(),
			header: true,
			null_word: true,
			sheet: 0,
		};
		if first.starts_with(b"PK\x03\x04") {
			how.kind = FileKind::Workbook;
			let workbook = Workbook::open(all_bytes(&file).await?).await?;
			let source = Self {
				file,
				workbook: Some(Rc::new(workbook)),
			};
			let first = source.sheet(0).await?.rows;
			how.header = first.first().is_some_and(|r| names_like(&r.fields));
			return Ok((source, how));
		}
		if first.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
			return Err(
				t!("Old workbooks (.xls) and those with a password can't be read: save it as .xlsx without one.").to_owned(),
			);
		}
		let text = decode(&decoder(how.encoding)?, &first, true)?;
		let begins = text.trim_start_matches('\u{feff}').trim_start().chars().next();
		if matches!(name.rsplit_once('.'), Some((_, "json" | "jsonl" | "ndjson"))) || begins == Some('{') {
			how.kind = FileKind::Json;
		} else {
			how.dialect = guess(&text, whole);
			how.header = ssmw_tabular::csv::has_header(&text, how.dialect, whole);
		}
		Ok((Self { file, workbook: None }, how))
	}

	pub(super) fn name(&self) -> String {
		self.file.name()
	}

	pub(super) fn size(&self) -> f64 {
		self.file.size()
	}

	pub(super) fn sheets(&self) -> Vec<String> {
		let sheets = self
			.workbook
			.as_ref()
			.map(|w| w.sheets.iter().map(|(name, _)| name.clone()));
		sheets.map(Iterator::collect).unwrap_or_default()
	}

	async fn sheet(&self, at: usize) -> Result<Held, String> {
		let mut rows = Vec::new();
		if let Some(workbook) = &self.workbook
			&& let Some((_, path)) = workbook.sheets.get(at)
		{
			let xml = workbook.part(path).await?;
			xlsx::rows(&xml, &workbook.book, &mut |row| {
				rows.push(row);
				true
			});
		}
		Ok(Held { names: None, rows })
	}

	async fn json(&self, encoding: &str) -> Result<Held, String> {
		let text = decode(&decoder(encoding)?, &all_bytes(&self.file).await?, false)?;
		let mut names: Vec<String> = Vec::new();
		let mut places: HashMap<String, usize> = HashMap::new();
		let mut rows = Vec::new();
		let read = json::read(&text, &mut |line, pairs| {
			let mut fields = vec![None; names.len()];
			for (name, value) in pairs {
				let at = *places.entry(name).or_insert_with_key(|name| {
					names.push(name.clone());
					names.len() - 1
				});
				if at >= MOST_COLUMNS {
					return false;
				}
				if fields.len() <= at {
					fields.resize(at + 1, None);
				}
				fields[at] = value;
			}
			rows.push(Row { line, fields });
			true
		});
		read.map_err(unreadable)?;
		Ok(Held {
			names: Some(names),
			rows,
		})
	}

	/// Reads the whole file. `each` gets some rows at a time and how much of the file was read (of 1).
	/// The row of the names isn't among them: they are the answer, with `None` where the file has none.
	pub(super) async fn read(
		&self,
		how: &How,
		stop: &Stop,
		mut each: impl AsyncFnMut(Vec<Row>, f64) -> Result<(), String>,
	) -> Result<Option<Vec<String>>, String> {
		let named = |row: &Row| -> Vec<String> { row.fields.iter().map(|f| f.clone().unwrap_or_default()).collect() };
		if how.kind != FileKind::Text {
			let held = if how.kind == FileKind::Json {
				self.json(how.encoding).await?
			} else {
				self.sheet(how.sheet).await?
			};
			let mut rows = held.rows;
			let mut names = held.names;
			if how.kind == FileKind::Workbook && how.header && !rows.is_empty() {
				names = Some(named(&rows.remove(0)));
			}
			let all = rows.len().max(1);
			let mut done = 0;
			let mut rows = rows.into_iter();
			loop {
				let some: Vec<Row> = rows.by_ref().take(5_000).collect();
				if some.is_empty() || stop.is_stopped() {
					return Ok(names);
				}
				done += some.len();
				#[allow(clippy::cast_precision_loss, reason = "a share")]
				each(some, done as f64 / all as f64).await?;
			}
		}
		let decoder = decoder(how.encoding)?;
		let mut reader = Reader::new(how.dialect);
		let mut names = None;
		let mut waits_for_names = how.header;
		let size = self.file.size();
		let mut at = 0.0;
		loop {
			let some = bytes(&self.file, at, at + PIECE).await?;
			at += PIECE;
			let last = at >= size;
			let text = decode(&decoder, &some, !last)?;
			let mut rows = Vec::new();
			reader.read(&text, &mut |row| rows.push(row));
			if last {
				let mut end = Reader::new(how.dialect);
				std::mem::swap(&mut end, &mut reader);
				end.finish(&mut |row| rows.push(row)).map_err(unreadable)?;
			}
			if waits_for_names && !rows.is_empty() {
				names = Some(named(&rows.remove(0)));
				waits_for_names = false;
			}
			if stop.is_stopped() {
				return Ok(names);
			}
			if how.null_word {
				let fields = rows.iter_mut().flat_map(|r| &mut r.fields);
				fields.filter(|f| f.as_deref() == Some("NULL")).for_each(|f| *f = None);
			}
			each(rows, (at / size).min(1.0)).await?;
			if last {
				return Ok(names);
			}
		}
	}

	/// Reads everything once: the columns, what they can be, and the first rows.
	pub(super) async fn look(&self, how: &How, stop: &Stop, progress: impl Fn(f64)) -> Result<Contents, String> {
		let mut out = Contents::default();
		let names = self
			.read(how, stop, async |rows, part| {
				for row in rows {
					if row.fields.len() > out.guesses.len() {
						if row.fields.len() > MOST_COLUMNS {
							return Err(t!(
								"Line {0} has {1} columns; a table can have 1,024. Is the separator right?",
								0 = row.line,
								1 = row.fields.len()
							));
						}
						// Columns the rows before didn't have were empty in them.
						let mut new = Guess::default();
						if out.rows > 0 {
							new.see(None);
						}
						out.guesses.resize(row.fields.len(), new);
					}
					let guesses = out.guesses.iter_mut().enumerate();
					for (i, guess) in guesses {
						guess.see(row.fields.get(i).and_then(Option::as_deref).filter(|v| !v.is_empty()));
					}
					out.rows += 1;
					if out.first.len() < PREVIEW {
						out.first.push(row);
					}
				}
				progress(part);
				Ok(())
			})
			.await?;
		let names = names.unwrap_or_default();
		out.guesses.resize(out.guesses.len().max(names.len()), Guess::default());
		out.names = columns(&names, out.guesses.len());
		Ok(out)
	}
}

/// Names for all columns: those of the file, `Column3` where one has none, and none twice.
fn columns(names: &[String], count: usize) -> Vec<String> {
	let mut taken = std::collections::HashSet::new();
	(0..count)
		.map(|i| {
			let given = names.get(i).map(|n| n.trim()).filter(|n| !n.is_empty());
			let name: String = given.map_or_else(|| format!("Column{}", i + 1), |n| n.chars().take(120).collect());
			let mut out = name.clone();
			let mut more = 2;
			while !taken.insert(out.to_lowercase()) {
				out = format!("{name}_{more}");
				more += 1;
			}
			out
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn encodings_are_found() {
		assert_eq!(encoding(b"\xEF\xBB\xBFa", true), "utf-8");
		assert_eq!(encoding(b"\xFF\xFEa\0", true), "utf-16le");
		assert_eq!(encoding(b"a\0b\0c\0", true), "utf-16le");
		assert_eq!(encoding(b"\0a\0b\0c", true), "utf-16be");
		assert_eq!(encoding("گۆڤار".as_bytes(), true), "utf-8");
		assert_eq!(encoding(&"گۆڤار".as_bytes()[..3], false), "utf-8");
		assert_eq!(encoding(b"\xE9t\xE9, x", true), "windows-1252");
	}

	#[test]
	fn every_column_has_a_name_of_its_own() {
		let names = ["Id", "", " id ", "Name"].map(str::to_owned);
		assert_eq!(columns(&names, 5), ["Id", "Column2", "id_2", "Name", "Column5"]);
	}
}
