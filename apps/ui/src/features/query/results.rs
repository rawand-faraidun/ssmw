//! Results grid: a virtualized view over the columnar row batches of one result set. Only the visible rows are in
//! the DOM, so hundreds of thousands of rows scroll smoothly. Cells select like SSMS (click, Shift+click, row and
//! column headers, Ctrl+A); Ctrl+C copies tab-separated, Ctrl+Shift+C with headers.

#![allow(
	clippy::cast_precision_loss,
	clippy::cast_possible_truncation,
	clippy::cast_sign_loss,
	reason = "pixel math: row counts and offsets stay far below 2^52 and are non-negative"
)]

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use leptos::html;
use leptos::prelude::*;
use ssmw_domain::query::{Cell, Column, RowBatch, TextKind, Value};
use ssmw_ui_kit::{Menu, MenuItem, icon, rtl, start_edge, takes_focus, toward};
use wasm_bindgen::JsCast;

use crate::features::query::export::{Format, export, insert_script, literal};
use crate::features::query::result_edit::{Changes, ResultEditing, Source, describe, edit_text, row_edits, typed};
use crate::files::download;
use crate::settings::rem;

/// `1284113` as `1,284,113`.
pub(crate) fn thousands(n: u64) -> String {
	let digits = n.to_string();
	let mut out = String::with_capacity(digits.len() + digits.len() / 3);
	for (i, d) in digits.chars().enumerate() {
		if i > 0 && (digits.len() - i).is_multiple_of(3) {
			out.push(',');
		}
		out.push(d);
	}
	out
}

/// Rows rendered above and below the viewport.
const OVERSCAN: usize = 8;
const ROWNUM_WIDTH: f64 = 56.0;

/// One result set as it arrives.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Grid {
	pub(crate) columns: Vec<Column>,
	batches: Vec<Arc<RowBatch>>,
	/// First row of each batch.
	starts: Vec<usize>,
	/// Rows received so far.
	pub(crate) loaded: usize,
	pub(crate) total: u64,
	pub(crate) truncated: bool,
	/// The database and batch that produced it, when it is that batch's first result (what SQL Server can describe
	/// without running it, to change cells in place).
	pub(crate) statement: Option<(String, String)>,
}

impl Grid {
	pub(crate) fn new(columns: Vec<Column>) -> Self {
		Self {
			columns,
			..Self::default()
		}
	}

	pub(crate) fn push(&mut self, batch: RowBatch) {
		if batch.is_empty() {
			return;
		}
		self.starts.push(self.loaded);
		self.loaded += batch.len();
		self.batches.push(Arc::new(batch));
	}

	/// The result with values typed over: what is shown, to copy or save. Batches without a change are shared.
	fn with_changes(&self, changes: &Changes) -> Self {
		let mut grid = self.clone();
		for (batch, &start) in grid.batches.iter_mut().zip(&self.starts) {
			let end = start + batch.len();
			if changes.range((start, 0)..(end, 0)).next().is_none() {
				continue;
			}
			let mut rows = RowBatch::new(self.columns.len());
			for r in start..end {
				let row: Vec<Value> = (0..self.columns.len())
					.map(|c| match changes.get(&(r, c)) {
						Some(value) => typed(&self.columns[c].type_name, value.as_deref()),
						None => batch.cell(r - start, c).to_value(),
					})
					.collect();
				rows.push(&row);
			}
			*batch = Arc::new(rows);
		}
		grid
	}

	pub(crate) fn cell(&self, row: usize, column: usize) -> Cell<'_> {
		let b = self.starts.partition_point(|&start| start <= row);
		if b == 0 || row >= self.loaded {
			return Cell::Null;
		}
		self.batches[b - 1].cell(row - self.starts[b - 1], column)
	}
}

pub(crate) fn cell_text(cell: Cell<'_>) -> String {
	match cell {
		Cell::Null => "NULL".into(),
		Cell::Bool(b) => if b { "1" } else { "0" }.into(),
		Cell::Int(n) => n.to_string(),
		Cell::Float(f) => f.to_string(),
		Cell::Text(_, s) => s.to_owned(),
		Cell::Binary(b) => {
			let mut out = String::with_capacity(2 + b.len() * 2);
			out.push_str("0x");
			for byte in b {
				let _ = write!(out, "{byte:02X}");
			}
			out
		}
	}
}

/// Text for a grid cell: one line, shortened (the full value is copied and shown in the viewer).
fn display_text(cell: Cell<'_>) -> String {
	const SHOWN: usize = 256;
	let text = match cell {
		Cell::Binary(b) if b.len() > SHOWN / 2 => {
			let mut t = cell_text(Cell::Binary(&b[..SHOWN / 2]));
			t.push('…');
			return t;
		}
		other => cell_text(other),
	};
	let one_line: String = text
		.chars()
		.take(SHOWN)
		.map(|c| if c.is_control() { ' ' } else { c })
		.collect();
	if text.chars().count() > SHOWN {
		format!("{one_line}…")
	} else {
		one_line
	}
}

fn number(cell: Cell<'_>) -> Option<f64> {
	match cell {
		Cell::Int(n) => Some(n as f64),
		Cell::Float(f) => Some(f),
		Cell::Bool(b) => Some(f64::from(u8::from(b))),
		Cell::Text(TextKind::Decimal, s) => s.parse().ok(),
		_ => None,
	}
}

/// Whether values of this SQL type are numbers (their columns are aligned to the end).
fn is_number(type_name: &str) -> bool {
	let base = type_name.split('(').next().unwrap_or_default().trim();
	[
		"int",
		"bigint",
		"smallint",
		"tinyint",
		"decimal",
		"numeric",
		"money",
		"smallmoney",
		"float",
		"real",
	]
	.iter()
	.any(|t| base.eq_ignore_ascii_case(t))
}

/// `14 rows`.
pub(crate) fn rows_text(n: u64) -> String {
	tn!(n, "{count} row", "{count} rows", count = thousands(n))
}

/// Sort order: NULL first, numbers numerically, text case-insensitively.
fn compare(a: Cell<'_>, b: Cell<'_>) -> Ordering {
	use Cell::{Binary, Int, Null};
	match (a, b) {
		(Null, Null) => Ordering::Equal,
		(Null, _) => Ordering::Less,
		(_, Null) => Ordering::Greater,
		(Int(x), Int(y)) => x.cmp(&y),
		(Binary(x), Binary(y)) => x.cmp(y),
		_ => match (number(a), number(b)) {
			(Some(x), Some(y)) => x.total_cmp(&y),
			_ => cell_text(a).to_lowercase().cmp(&cell_text(b).to_lowercase()),
		},
	}
}

/// Display order of rows when sorted by `column`.
fn sorted(grid: &Grid, column: usize, descending: bool) -> Vec<usize> {
	let mut order: Vec<usize> = (0..grid.loaded).collect();
	order.sort_by(|&x, &y| {
		let o = compare(grid.cell(x, column), grid.cell(y, column));
		if descending { o.reverse() } else { o }
	});
	order
}

/// An inclusive block of display rows × columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
	rows: (usize, usize),
	cols: (usize, usize),
}

impl Rect {
	fn between(a: (usize, usize), b: (usize, usize)) -> Self {
		Self {
			rows: (a.0.min(b.0), a.0.max(b.0)),
			cols: (a.1.min(b.1), a.1.max(b.1)),
		}
	}

	const fn contains(self, row: usize, col: usize) -> bool {
		row >= self.rows.0 && row <= self.rows.1 && col >= self.cols.0 && col <= self.cols.1
	}
}

/// What a copy writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyAs {
	/// Tab-separated (Ctrl+C), with column names (Ctrl+Shift+C).
	Text { headers: bool },
	/// `IN (…)` of the selected values as T-SQL literals, each once.
	InList,
	/// One `INSERT` per selected row.
	Insert,
}

/// The selected values, row by row, as `IN (1, N'a', NULL)`; a value selected twice is listed once.
fn in_list(grid: &Grid, order: Option<&[usize]>, rect: Rect) -> String {
	let mut seen = std::collections::HashSet::new();
	let mut values = Vec::new();
	for display in rect.rows.0..=rect.rows.1.min(grid.loaded.saturating_sub(1)) {
		let row = order.map_or(display, |o| o[display]);
		for c in rect.cols.0..=rect.cols.1.min(grid.columns.len().saturating_sub(1)) {
			let value = literal(grid.cell(row, c));
			if seen.insert(value.clone()) {
				values.push(value);
			}
		}
	}
	format!("IN ({})", values.join(", "))
}

/// The selection as `INSERT` statements (rows in display order).
fn insert_text(grid: &Grid, order: Option<&[usize]>, rect: Rect) -> String {
	let last = grid.loaded.saturating_sub(1);
	let rows = (rect.rows.0..=rect.rows.1.min(last)).map(|display| order.map_or(display, |o| o[display]));
	let columns: Vec<usize> = (rect.cols.0..=rect.cols.1.min(grid.columns.len().saturating_sub(1))).collect();
	insert_script(grid, rows, &columns)
}

/// Tab-separated text of a selection, rows separated by CRLF like SSMS.
fn tsv(grid: &Grid, order: Option<&[usize]>, rect: Rect, with_headers: bool) -> String {
	let mut out = String::new();
	let cols = rect.cols.0..=rect.cols.1.min(grid.columns.len().saturating_sub(1));
	if with_headers {
		let names: Vec<&str> = cols.clone().map(|c| grid.columns[c].name.as_str()).collect();
		out.push_str(&names.join("\t"));
		out.push_str("\r\n");
	}
	for display in rect.rows.0..=rect.rows.1.min(grid.loaded.saturating_sub(1)) {
		let row = order.map_or(display, |o| o[display]);
		let cells: Vec<String> = cols.clone().map(|c| cell_text(grid.cell(row, c))).collect();
		out.push_str(&cells.join("\t"));
		out.push_str("\r\n");
	}
	out
}

/// A result set as text, like SSMS's "Results to Text": padded columns, a dashed rule, then the row count.
/// Columns are at most 256 characters wide (SSMS's default for text results).
pub(crate) fn results_text(grid: &Grid) -> String {
	const MAX_WIDTH: usize = 256;
	let cols = grid.columns.len();
	let cells: Vec<Vec<(String, bool)>> = (0..grid.loaded)
		.map(|r| {
			(0..cols)
				.map(|c| {
					let cell = grid.cell(r, c);
					let numeric = matches!(cell, Cell::Int(_) | Cell::Float(_) | Cell::Text(TextKind::Decimal, _));
					(display_text(cell).chars().take(MAX_WIDTH).collect(), numeric)
				})
				.collect()
		})
		.collect();
	let widths: Vec<usize> = (0..cols)
		.map(|c| {
			let header = grid.columns[c].name.chars().count();
			cells
				.iter()
				.map(|row| row[c].0.chars().count())
				.fold(header, usize::max)
		})
		.collect();
	let mut out = String::new();
	let line = |out: &mut String, parts: Vec<String>| {
		out.push_str(parts.join(" ").trim_end());
		out.push('\n');
	};
	line(
		&mut out,
		(0..cols)
			.map(|c| format!("{:<w$}", grid.columns[c].name, w = widths[c]))
			.collect(),
	);
	line(&mut out, widths.iter().map(|w| "-".repeat(*w)).collect());
	for row in &cells {
		line(
			&mut out,
			row
				.iter()
				.zip(&widths)
				.map(|((text, numeric), w)| {
					if *numeric {
						format!("{text:>w$}")
					} else {
						format!("{text:<w$}")
					}
				})
				.collect(),
		);
	}
	let n = grid.total.max(grid.loaded as u64);
	let _ = write!(out, "\n({n} row{} affected)\n", if n == 1 { "" } else { "s" });
	out
}

/// Starting column widths from the header and the first rows (about 7 px per character, like a monospace grid).
fn estimate_widths(grid: &Grid) -> Vec<f64> {
	(0..grid.columns.len())
		.map(|c| {
			// The name, the type after it and the sort arrow.
			let column = &grid.columns[c];
			let kind = column.type_name.split('(').next().unwrap_or_default();
			let header = (column.name.chars().count() + kind.chars().count() + 5).max(9);
			let content = (0..grid.loaded.min(50))
				.map(|r| display_text(grid.cell(r, c)).chars().count())
				.max()
				.unwrap_or(4);
			let chars = header.max(content).min(60);
			(chars as f64).mul_add(7.2, 18.0)
		})
		.collect()
}

/// Browsers cut off what is taller than some 17 to 33 million pixels. A longer result is drawn in a shorter body: its
/// scroll bar goes through all rows, faster than the pointer or the wheel says.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Scale {
	/// The height of the body.
	height: f64,
	/// How much further the rows go than the scroll bar.
	by: f64,
}

impl Scale {
	const TALLEST: f64 = 15_000_000.0;

	/// `view`: the height of the part that is seen, with the line of names.
	fn of(rows: usize, row_h: f64, view: f64) -> Self {
		let full = rows as f64 * row_h;
		let height = full.min(Self::TALLEST);
		let seen = (view - row_h).max(0.0);
		let by = if full > height {
			(full - seen) / (height - seen)
		} else {
			1.0
		};
		Self { height, by }
	}

	/// Where in all rows a place of the scroll bar is.
	fn real(self, scroll_top: f64) -> f64 {
		scroll_top * self.by
	}

	/// The place of the scroll bar for one in all rows.
	fn shown(self, top: f64) -> f64 {
		top / self.by
	}

	/// How far up the rows are drawn, so that the right ones are in sight.
	fn moved(self, scroll_top: f64) -> f64 {
		self.real(scroll_top) - scroll_top
	}
}

/// One virtualized result set.
#[component]
pub(crate) fn ResultGrid(
	grids: RwSignal<Vec<Grid>>,
	index: usize,
	/// The only result set: it takes the whole pane, and the pane's bar has its Save and Copy.
	fill: Signal<bool>,
	/// Asks the only grid to copy (the pane's Copy button).
	copy_asked: Trigger,
) -> impl IntoView {
	let row_h = Memo::new(|_| crate::settings::row_height());
	let viewport = NodeRef::<html::Div>::new();
	let scroll_top = RwSignal::new(0.0_f64);
	let height = RwSignal::new(400.0_f64);
	let widths = RwSignal::new(Vec::<f64>::new());
	let sort = RwSignal::new(None::<(usize, bool)>);
	let order = RwSignal::new(None::<Vec<usize>>);
	let selection = RwSignal::new(None::<Rect>);
	let anchor = RwSignal::new((0_usize, 0_usize));
	// The grid's context menu, at the pointer.
	let menu = RwSignal::new(None::<(f64, f64)>);

	let loaded = move || grids.with(|g| g.get(index).map_or(0, |g| g.loaded));
	let columns = move || grids.with(|g| g.get(index).map(|g| g.columns.clone()).unwrap_or_default());

	// Size columns once rows arrive (header-only sizing before that).
	Effect::new(move |sized_with_rows: Option<bool>| {
		let rows = loaded();
		let width = grids.with(|g| g.get(index).map_or(0, |g| g.columns.len()));
		let has_rows = rows > 0;
		if widths.with_untracked(Vec::len) != width || (has_rows && sized_with_rows != Some(true)) {
			let estimate = grids.with_untracked(|g| g.get(index).map(estimate_widths).unwrap_or_default());
			widths.set(estimate);
			return has_rows;
		}
		sized_with_rows.unwrap_or(false)
	});
	// Re-sort when rows keep arriving into a sorted grid.
	Effect::new(move |_| {
		let _ = loaded();
		let new_order = sort
			.get()
			.and_then(|(column, desc)| grids.with_untracked(|g| g.get(index).map(|g| sorted(g, column, desc))));
		order.set(new_order);
	});

	let measure = move || {
		// The next run may have taken this grid away before the frame came.
		if let Some(el) = viewport.try_get_untracked().flatten() {
			height.set(f64::from(el.client_height()).max(row_h.get_untracked()));
		}
	};
	viewport.on_load(move |_| measure());
	// After the page took a new scale.
	Effect::new(move |_| {
		row_h.track();
		request_animation_frame(measure);
	});
	let resize = window_event_listener(leptos::ev::resize, move |_| measure());
	on_cleanup(move || resize.remove());

	let data_row = move |display: usize| order.with(|o| o.as_ref().map_or(display, |o| o[display]));
	let template = move || {
		let mut t = rem(ROWNUM_WIDTH);
		for w in widths.get() {
			let _ = write!(t, " {}", rem(w));
		}
		t
	};
	let total_width = move || ROWNUM_WIDTH + widths.with(|w| w.iter().sum::<f64>());
	let scale = move || Scale::of(loaded(), row_h.get(), height.get());
	let window_rows = move || {
		let first = ((scale().real(scroll_top.get()) / row_h.get()) as usize).saturating_sub(OVERSCAN);
		let count = (height.get() / row_h.get()) as usize + 2 * OVERSCAN;
		first..(first + count).min(loaded())
	};

	let select_cell = move |row: usize, col: usize, extend: bool| {
		if extend {
			selection.set(Some(Rect::between(anchor.get_untracked(), (row, col))));
		} else {
			anchor.set((row, col));
			selection.set(Some(Rect::between((row, col), (row, col))));
		}
	};
	let last_col = move || columns().len().saturating_sub(1);
	let last_row = move || loaded().saturating_sub(1);
	let scroll_into_view = move |row: usize| {
		let Some(el) = viewport.get_untracked() else {
			return;
		};
		let row_h = row_h.get_untracked();
		let top = row as f64 * row_h;
		let visible = f64::from(el.client_height()) - row_h * 2.0;
		let scale = untrack(scale);
		let current = scale.real(f64::from(el.scroll_top()));
		if top < current {
			el.set_scroll_top(scale.shown(top) as i32);
		} else if top > current + visible {
			el.set_scroll_top(scale.shown(top - visible).ceil() as i32);
		}
	};

	let editing = use_context::<ResultEditing>();
	// The selection in the given form.
	let selection_text = move |mode: CopyAs| {
		let rect = selection.get_untracked()?;
		grids.with_untracked(|g| {
			g.get(index).map(|grid| {
				let typed_over = as_shown(grid, editing, index);
				let grid = typed_over.as_ref().unwrap_or(grid);
				order.with_untracked(|o| {
					let o = o.as_deref();
					match mode {
						CopyAs::Text { headers } => tsv(grid, o, rect, headers),
						CopyAs::InList => in_list(grid, o, rect),
						CopyAs::Insert => insert_text(grid, o, rect),
					}
				})
			})
		})
	};
	// Ctrl+Shift+C and the menu: written through a hidden text box (works without a secure context, and no other
	// selection on the page — the editor's — can take the copy), then the grid gets the focus back.
	let copy = move |mode: CopyAs| {
		if let Some(text) = selection_text(mode) {
			crate::files::copy_text(&text);
		}
		if let Some(el) = viewport.get_untracked() {
			let _ = el.focus();
		}
	};
	let on_key = move |ev: leptos::ev::KeyboardEvent| {
		let ctrl = ev.ctrl_key() || ev.meta_key();
		let key = ev.key();
		match key.as_str() {
			"a" | "A" if ctrl => {
				ev.prevent_default();
				selection.set(Some(Rect {
					rows: (0, last_row()),
					cols: (0, last_col()),
				}));
			}
			"c" | "C" if ctrl && ev.shift_key() => {
				copy(CopyAs::Text { headers: true });
				ev.prevent_default();
			}
			"ArrowDown" | "ArrowUp" | "ArrowLeft" | "ArrowRight" | "PageDown" | "PageUp" | "Home" | "End" => {
				ev.prevent_default();
				let (row, col) = selection.get_untracked().map_or((0, 0), |_| anchor.get_untracked());
				let page = (height.get_untracked() / row_h.get_untracked()) as usize;
				let (row, col) = match toward(&key) {
					"ArrowDown" => ((row + 1).min(last_row()), col),
					"ArrowUp" => (row.saturating_sub(1), col),
					"ArrowLeft" => (row, col.saturating_sub(1)),
					"ArrowRight" => (row, (col + 1).min(last_col())),
					"PageDown" => ((row + page).min(last_row()), col),
					"PageUp" => (row.saturating_sub(page), col),
					"Home" if ctrl => (0, 0),
					"End" if ctrl => (last_row(), last_col()),
					"Home" => (row, 0),
					_ => (row, last_col()),
				};
				if ev.shift_key() {
					selection.set(Some(Rect::between(anchor.get_untracked(), (row, col))));
				} else {
					select_cell(row, col, false);
				}
				scroll_into_view(row);
			}
			_ => {}
		}
	};
	// The Copy button: the selection, or everything with its column names while nothing is selected.
	let copy_or_all = move || {
		let all = selection.with_untracked(Option::is_none);
		if all {
			selection.set(Some(Rect {
				rows: (0, last_row()),
				cols: (0, last_col()),
			}));
		}
		copy(CopyAs::Text { headers: all });
	};
	Effect::new(move |asked: Option<bool>| {
		copy_asked.track();
		if asked.is_some() && untrack(|| fill.get()) {
			copy_or_all();
		}
		true
	});
	// How far each value of the sorted number column reaches towards the largest (drawn as a bar behind it).
	let largest = Memo::new(move |_| {
		let (column, _) = sort.get()?;
		let _ = loaded();
		grids.with_untracked(|g| {
			let grid = g
				.get(index)
				.filter(|g| g.loaded > 1 && is_number(&g.columns[column].type_name))?;
			let max = (0..grid.loaded)
				.filter_map(|r| number(grid.cell(r, column)))
				.fold(0.0_f64, f64::max);
			(max > 0.0).then_some((column, max))
		})
	});
	let on_copy = move |ev: web_sys::ClipboardEvent| {
		let Some(text) = selection_text(CopyAs::Text { headers: false }) else {
			return;
		};
		if let Some(clipboard) = ev
			.dyn_ref::<web_sys::ClipboardEvent>()
			.and_then(web_sys::ClipboardEvent::clipboard_data)
		{
			let _ = clipboard.set_data("text/plain", &text);
			ev.prevent_default();
		}
	};

	let viewer = RwSignal::new(None::<crate::features::query::cell_viewer::CellValue>);
	// Opens the selected value whole (the menu; a double-click without a query window does the same).
	let open_viewer = move || {
		let (display, column) = anchor.get_untracked();
		let row = untrack(|| data_row(display));
		viewer.set(grids.with_untracked(|g| g.get(index).map(|g| full_value(g, row, column))));
	};
	// In place: the cell being typed over (shown row, row in the result, column) and the values typed over, kept by
	// the window (a grid shown as text and back still has them).
	let api = crate::connection::use_link();
	let hand_to = (crate::documents::use_documents(), crate::workspace::use_open_servers());
	let source = RwSignal::new(Source::Unknown);
	let changes = editing.map_or_else(|| RwSignal::new(BTreeMap::new()), |e| e.changes);
	let cell_edit = RwSignal::new(None::<(usize, usize, usize)>);
	let draft = RwSignal::new(String::new());
	let dirty = RwSignal::new(false);
	let note = RwSignal::new(None::<String>);
	let pending = move || changes.with(|m| m.range((index, 0, 0)..(index + 1, 0, 0)).count());
	let original =
		move |row: usize, c: usize| grids.with_untracked(|g| g.get(index).and_then(|g| edit_text(g.cell(row, c))));
	let value_at = move |row: usize, c: usize| {
		changes
			.with_untracked(|m| m.get(&(index, row, c)).cloned())
			.unwrap_or_else(|| original(row, c))
	};
	let set_value = move |row: usize, c: usize, value: Option<String>| {
		let before = original(row, c);
		changes.update(|m| {
			if value == before {
				m.remove(&(index, row, c));
			} else {
				m.insert((index, row, c), value);
			}
		});
		if let Some(e) = editing {
			e.handed.set(false);
		}
	};
	let focus_grid = move || {
		if let Some(el) = viewport.get_untracked() {
			let _ = el.focus();
		}
	};
	// Where a row of the result is shown now (sorting moves it).
	let shown_at =
		move |row: usize| order.with_untracked(|o| o.as_ref().map_or(Some(row), |o| o.iter().position(|r| *r == row)));
	// XML, JSON, long or multi-line values can't be typed over in a cell: they open whole.
	let opens_whole = move |row: usize, c: usize| {
		grids.with_untracked(|g| {
			g.get(index).is_some_and(|g| {
				let text = cell_text(g.cell(row, c));
				let kind = &g.columns[c].type_name;
				crate::features::query::pretty::detect(kind, &g.columns[c].name, &text).is_some()
					|| text.len() > 256
					|| text.contains(['\r', '\n'])
			})
		})
	};
	let start_edit = move |row: usize, c: usize| {
		let open = source.with_untracked(|s| matches!(s, Source::Ready(found) if found.1.column(c).is_some()));
		let value = value_at(row, c);
		let multiline = value.as_deref().is_some_and(|v| v.contains(['\r', '\n']));
		if !open || multiline {
			note.set(Some(if multiline {
				t!("Values with line breaks are changed with a script.").to_owned()
			} else {
				t!(
					"This column can't be changed here: it is an expression, another table's, or an identity, computed or large value."
				)
				.to_owned()
			}));
			if opens_whole(row, c) {
				viewer.set(grids.with_untracked(|g| g.get(index).map(|g| full_value(g, row, c))));
			}
			return;
		}
		let Some(display) = shown_at(row) else {
			return;
		};
		note.set(Some(
			t!("Enter keeps a value, Esc cancels, Ctrl+0 sets NULL.").to_owned(),
		));
		draft.set(value.unwrap_or_default());
		dirty.set(false);
		cell_edit.set(Some((display, row, c)));
	};
	// Double-click or F2: the first time, SQL Server is asked which table the rows come from.
	let begin_edit = move |row: usize, c: usize| {
		let Some(ctx) = editing else {
			viewer.set(grids.with_untracked(|g| g.get(index).map(|g| full_value(g, row, c))));
			return;
		};
		if ctx.busy.get_untracked() {
			note.set(Some(t!("Wait for the query to finish to change its rows.").to_owned()));
			return;
		}
		match source.get_untracked() {
			Source::Unknown => {
				let (statement, columns) = grids
					.with_untracked(|g| g.get(index).map(|g| (g.statement.clone(), g.columns.clone())))
					.unwrap_or_default();
				note.set(Some(t!("Finding the table these rows come from…").to_owned()));
				describe(api, ctx, statement, columns, source, move || {
					if let Source::ViewOnly(why) = source.get_untracked() {
						note.set(Some(why));
						if opens_whole(row, c) {
							viewer.set(grids.with_untracked(|g| g.get(index).map(|g| full_value(g, row, c))));
						}
						return;
					}
					// Only where the user still is.
					let (display, col) = anchor.get_untracked();
					if col == c && untrack(|| data_row(display)) == row {
						start_edit(row, c);
					} else {
						note.set(None);
					}
				});
			}
			Source::Asking => {}
			Source::ViewOnly(why) => {
				note.set(Some(why));
				if opens_whole(row, c) {
					viewer.set(grids.with_untracked(|g| g.get(index).map(|g| full_value(g, row, c))));
				}
			}
			Source::Ready(_) => start_edit(row, c),
		}
	};
	let commit = move || {
		let Some((_, row, c)) = cell_edit.get_untracked() else {
			return;
		};
		cell_edit.set(None);
		note.set(None);
		if dirty.get_untracked() {
			set_value(row, c, Some(draft.get_untracked()));
		}
		dirty.set(false);
	};
	let cancel = move || {
		dirty.set(false);
		cell_edit.set(None);
		note.set(None);
	};
	// Tab / Shift+Tab: keep the value and go on to the next cell of the row.
	let step = move |back: bool| {
		let Some((display, row, c)) = cell_edit.get_untracked() else {
			return;
		};
		commit();
		let next = if back {
			c.checked_sub(1)
		} else {
			Some(c + 1).filter(|n| *n <= last_col())
		};
		if let Some(next) = next {
			anchor.set((display, next));
			selection.set(Some(Rect::between((display, next), (display, next))));
			let typeable = source.with_untracked(|s| matches!(s, Source::Ready(found) if found.1.column(next).is_some()));
			if typeable {
				start_edit(row, next);
				return;
			}
		}
		focus_grid();
	};
	// A note about one cell goes when another is chosen.
	Effect::new(move |seen: Option<()>| {
		anchor.track();
		if seen.is_some() && cell_edit.with_untracked(Option::is_none) {
			note.set(None);
		}
	});
	let hand_over = move |run: bool| {
		let (Some(ctx), Source::Ready(found)) = (editing, source.get_untracked()) else {
			return;
		};
		let (found, edit) = *found;
		let width = edit.at.len();
		let edits = changes.with_untracked(|m| {
			row_edits(&edit, &ResultEditing::of(m, index), |r| {
				(0..width).map(|c| original(r, c)).collect()
			})
		});
		crate::features::query::result_edit::hand_over(hand_to, ctx, &found, edits, run, move |problem| match problem {
			Some(problem) => {
				note.set(Some(problem));
				focus_grid();
			}
			None if run => {
				ctx.handed.set(true);
				note.set(Some(
					t!(
						"Applying in a new query window. When it succeeded, run this query again to see the rows as they are now."
					)
					.to_owned(),
				));
			}
			None => {}
		});
	};
	let revert = move || {
		changes.update(|m| m.retain(|(g, _, _), _| *g != index));
		note.set(None);
		focus_grid();
	};
	// The changed cells in the selection, for the menu.
	let changed_here = move || {
		selection.get_untracked().map_or_else(Vec::new, |rect| {
			changes.with_untracked(|m| {
				ResultEditing::of(m, index)
					.into_keys()
					.filter(|(r, c)| shown_at(*r).is_some_and(|display| rect.contains(display, *c)))
					.collect()
			})
		})
	};
	let revert_selected = move || {
		let cells = changed_here();
		changes.update(|m| m.retain(|(g, r, c), _| *g != index || !cells.contains(&(*r, *c))));
		if let Some(e) = editing {
			e.handed.set(false);
		}
		focus_grid();
	};
	let select_all = move |()| {
		selection.set(Some(Rect {
			rows: (0, last_row()),
			cols: (0, last_col()),
		}));
	};
	let select_column = move |col: usize| {
		selection.set(Some(Rect {
			rows: (0, last_row()),
			cols: (col, col),
		}));
	};
	let indexed_columns = move || columns().into_iter().enumerate().collect::<Vec<(usize, Column)>>();
	let header_width = move || rem(total_width());
	let body_height = move || format!("{}px", scale().height);

	view! {
		<div
			class="vgrid"
			class:fill=move || fill.get()
			on:copy=on_copy
			on:contextmenu=move |ev| {
				if selection.with_untracked(Option::is_some) {
					ev.prevent_default();
					menu.set(Some((f64::from(ev.client_x()), f64::from(ev.client_y()))));
				}
			}
		>
			<Show when=move || !fill.get()>
				<div class="vgrid-caption">
					<span class="grow">{move || rows_text(loaded() as u64)}</span>
					<ResultActions grids=grids index=index on_copy=Callback::new(move |()| copy_or_all()) />
				</div>
			</Show>
			<div
				class="vgrid-viewport"
				role="grid"
				aria-label=t!("Results")
				aria-rowcount=move || loaded() + 1
				aria-colcount=move || columns().len() + 1
				tabindex="0"
				node_ref=viewport
				on:keydown=move |ev| {
					if ev.key() == "F2" && selection.with_untracked(Option::is_some) {
						ev.prevent_default();
						let (display, col) = anchor.get_untracked();
						begin_edit(untrack(|| data_row(display)), col);
					} else {
						on_key(ev);
					}
				}
				on:scroll=move |ev| {
					if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
						scroll_top.set(f64::from(el.scroll_top()));
					}
				}
			>
				<div class="vgrid-header" role="row" style:grid-template-columns=template style:width=header_width>
					<div
						class="vgrid-corner"
						role="columnheader"
						title=t!("Select all (Ctrl+A)")
						on:click=move |_| select_all(())
					>
						<span class="visually-hidden">{t!("Select all")}</span>
					</div>
					<For each=indexed_columns key=column_key let:item>
						{
							let (col, column) = item;
							let name = if column.name.is_empty() { t!("(No column name)").to_owned() } else { column.name.clone() };
							let numeric = is_number(&column.type_name);
							let kind = column.type_name.split('(').next().unwrap_or_default().to_owned();
							let sorted_by = move || sort.get().filter(|(c, _)| *c == col).map(|(_, desc)| desc);
							// None: not sorted by this column; Some(descending).
							view! {
								<div
									class="vgrid-colhead"
									class:num=numeric
									role="columnheader"
									aria-sort=move || match sorted_by() {
										Some(false) => Some("ascending"),
										Some(true) => Some("descending"),
										None => None,
									}
									title=column.describe()
									on:click=move |_| select_column(col)
								>
									<span class="vgrid-colname">{name.clone()}</span>
									<span class="vgrid-type">{kind}</span>
									<button
										class="vgrid-sort"
										class:sorted=move || sorted_by().is_some()
										aria-label=t!("Sort by {name}", name = name)
										on:click=move |ev| {
											ev.stop_propagation();
											sort
												.update(|s| {
													*s = match *s {
														Some((c, false)) if c == col => Some((col, true)),
														Some((c, true)) if c == col => None,
														_ => Some((col, false)),
													};
												});
										}
									>
										{move || icon(if sorted_by() == Some(true) { "arrow-down" } else { "arrow-up" })}
									</button>
									<ColumnResizer widths=widths col=col />
								</div>
							}
						}
					</For>
				</div>
				<div class="vgrid-body" style:height=body_height style:width=header_width>
					{move || {
						let range = window_rows();
						let cols = columns().len();
						let sel = selection.get();
						let at = sel.map(|_| anchor.get());
						let bars = largest.get();
						let row_h = row_h.get();
						let moved = scale().moved(scroll_top.get());
						range
							.map(|display| {
								let row = data_row(display);
								let cells: Vec<(String, bool, bool, bool, Option<f64>, bool)> = grids
									.with(|g| {
										g.get(index)
											.map(|grid| {
												(0..cols)
													.map(|c| {
														let cell = grid.cell(row, c);
														let changed = changes.with(|m| m.get(&(index, row, c)).cloned());
														let numeric = matches!(
															cell,
															Cell::Int(_) | Cell::Float(_) | Cell::Text(TextKind::Decimal, _)
														);
														(
															match &changed {
																Some(Some(v)) => display_text(Cell::Text(TextKind::Text, v)),
																Some(None) => "NULL".to_owned(),
																None => display_text(cell),
															},
															changed.as_ref().map_or(matches!(cell, Cell::Null), Option::is_none),
															numeric,
															sel.is_some_and(|s| s.contains(display, c)),
															bars
																.filter(|(column, _)| *column == c)
																.and_then(|(_, max)| number(cell).map(|n| (n / max).max(0.0))),
															changed.is_some(),
														)
													})
													.collect()
											})
									})
									.unwrap_or_default();
								let row_selected = sel
									.is_some_and(|s| s.rows.0 <= display && display <= s.rows.1 && s.cols == (0, cols.saturating_sub(1)));
								view! {
									<div
										class="vgrid-row"
										role="row"
										aria-rowindex=display + 2
										style:transform=format!("translateY({}px)", (display as f64).mul_add(row_h, -moved))
										style:grid-template-columns=template
									>
										<div
											class="vgrid-rownum"
											class:selected=row_selected
											role="rowheader"
											on:click=move |ev| {
												let start = if ev.shift_key() { anchor.get_untracked().0 } else { display };
												if !ev.shift_key() {
													anchor.set((display, 0));
												}
												selection
													.set(
														Some(Rect {
															rows: (start.min(display), start.max(display)),
															cols: (0, cols.saturating_sub(1)),
														}),
													);
											}
										>
											{display + 1}
										</div>
										{cells
											.into_iter()
											.enumerate()
											.map(|(c, (text, null, numeric, selected, share, changed))| {
												view! {
													<div
														class="vgrid-cell"
														class:changed=changed
														class:null=null
														class:num=numeric
														class:selected=selected
														class:anchor=at == Some((display, c))
														class:bar=share.is_some()
														style=("--share", share.map(|s| format!("{s:.4}")))
														role="gridcell"
														on:mousedown=move |ev| {
															let inside = selection.get_untracked().is_some_and(|s| s.contains(display, c));
															if ev.button() != 2 || !inside {
																select_cell(display, c, ev.shift_key());
															}
														}
														on:dblclick=move |_| begin_edit(row, c)
													>
														{text}
													</div>
												}
											})
											.collect_view()}
									</div>
								}
							})
							.collect_view()
					}}
					{move || {
						cell_edit
							.get()
							.map(|(display, _, c)| {
								let start = ROWNUM_WIDTH + widths.with_untracked(|w| w.iter().take(c).sum::<f64>());
								let width = widths.with_untracked(|w| w.get(c).copied().unwrap_or(100.0));
								let moved = untrack(|| scale().moved(scroll_top.get()));
								let top = (display as f64).mul_add(row_h.get_untracked(), -moved);
								let (name, numeric) = grids
									.with_untracked(|g| {
										g.get(index).and_then(|g| g.columns.get(c)).map(|col| (col.name.clone(), is_number(&col.type_name)))
									})
									.unwrap_or_default();
								view! {
									<div class="vgrid-over" role="row">
										<div class="vgrid-over" role="gridcell">
											<input
												class="vgrid-editor"
												class:num=numeric
												aria-label=t!("Value of {name}", name = name)
												use:takes_focus
												style:top=format!("{top}px")
												style:inset-inline-start=rem(start)
												style:width=rem(width)
												prop:value=move || draft.get()
												on:input=move |ev| {
													draft.set(event_target_value(&ev));
													dirty.set(true);
												}
												on:keydown=move |ev| {
													ev.stop_propagation();
													if ev.is_composing() {
														return;
													}
													match ev.key().as_str() {
														"Enter" => {
															ev.prevent_default();
															commit();
															focus_grid();
														}
														"Escape" => {
															cancel();
															focus_grid();
														}
														"Tab" => {
															ev.prevent_default();
															step(ev.shift_key());
														}
														"0" if ev.ctrl_key() || ev.meta_key() => {
															ev.prevent_default();
															if let Some((_, row, c)) = cell_edit.get_untracked() {
																cancel();
																set_value(row, c, None);
															}
															focus_grid();
														}
														"F5" => ev.prevent_default(),
														_ => {}
													}
												}
												on:blur=move |_| commit()
												on:copy=|ev| ev.stop_propagation()
												on:mousedown=|ev| ev.stop_propagation()
												on:dblclick=|ev| ev.stop_propagation()
												on:contextmenu=|ev| ev.stop_propagation()
											/>
										</div>
									</div>
								}
							})
					}}
				</div>
			</div>
			// Always there, so what it says is announced.
			<footer
				class="unsaved-bar"
				style:display=move || (pending() == 0 && note.with(Option::is_none)).then_some("none")
			>
				{icon("pencil-line")}
				<p class="grow" role="status">
					{move || {
						let n = pending();
						let count = (n > 0)
							.then(|| tn!(n, "{n} value changed, not saved yet", "{n} values changed, not saved yet"));
						count.into_iter().chain(note.get()).collect::<Vec<_>>().join(" · ")
					}}
				</p>
				<Show when=move || pending() != 0>
					<button class="flat" on:click=move |_| hand_over(false)>
						{icon("file-code")}
						{t!("See the script")}
					</button>
					<button on:click=move |_| revert()>{icon("undo-2")} {t!("Revert")}</button>
					<button class="primary" on:click=move |_| hand_over(true)>
						{icon("check")}
						{t!("Apply")}
					</button>
				</Show>
			</footer>
			{move || {
				grids
					.with(|g| g.get(index).map(|g| (g.loaded, g.total, g.truncated)))
					.filter(|(_, _, truncated)| *truncated)
					.map(|(shown, total, _)| {
						view! {
							<p class="grid-note">{t!("Showing the first {shown} of {total} rows.", shown = shown, total = total)}</p>
						}
					})
			}}
			{move || { viewer.get().map(|value| crate::lazy::cell_viewer(value, Callback::new(move |()| viewer.set(None)))) }}
			{move || {
				menu
					.get()
					.map(|at| {
						view! {
							<Menu
								items=cell_menu(copy, select_all, open_viewer, (!changed_here().is_empty()).then_some(revert_selected))
								at=at
								label=t!("Results actions")
								on_close=Callback::new(move |()| menu.set(None))
							/>
						}
					})
			}}
		</div>
	}
}

/// The grid's context menu.
fn cell_menu(
	copy: impl Fn(CopyAs) + Copy + Send + Sync + 'static,
	select_all: impl Fn(()) + Copy + Send + Sync + 'static,
	open_viewer: impl Fn() + Copy + Send + Sync + 'static,
	revert: Option<impl Fn() + Copy + Send + Sync + 'static>,
) -> Vec<MenuItem> {
	let mut items = vec![
		MenuItem::new("copy", t!("Copy"), move || copy(CopyAs::Text { headers: false })).keys("Ctrl C"),
		MenuItem::new("copy-plus", t!("Copy with Headers"), move || {
			copy(CopyAs::Text { headers: true });
		})
		.keys("Ctrl Shift C"),
		MenuItem::new("list", t!("Copy as IN list"), move || copy(CopyAs::InList)),
		MenuItem::new("file-code", t!("Copy as INSERT"), move || copy(CopyAs::Insert)),
		MenuItem::Rule,
		MenuItem::new("eye", t!("Show the whole value"), open_viewer),
		MenuItem::new("table-2", t!("Select All"), move || select_all(())).keys("Ctrl A"),
	];
	if let Some(revert) = revert {
		items.push(MenuItem::Rule);
		items.push(MenuItem::new("undo-2", t!("Revert the changed values"), revert));
	}
	items
}

/// A grid with the values typed over, when it has any: what copying and saving take.
fn as_shown(grid: &Grid, editing: Option<ResultEditing>, index: usize) -> Option<Grid> {
	let changes = editing?.changes.with_untracked(|m| ResultEditing::of(m, index));
	(!changes.is_empty()).then(|| grid.with_changes(&changes))
}

/// Save as… (a file) and Copy of one result set.
#[component]
pub(crate) fn ResultActions(grids: RwSignal<Vec<Grid>>, index: usize, on_copy: Callback<()>) -> impl IntoView {
	let menu = RwSignal::new(None::<(f64, f64)>);
	let editing = use_context::<ResultEditing>();
	let shown = move || {
		grids.with_untracked(|g| {
			g.get(index)
				.map(|g| as_shown(g, editing, index).unwrap_or_else(|| g.clone()))
		})
	};
	let items = move || {
		let mut items: Vec<MenuItem> = Format::ALL
			.into_iter()
			.map(|format| {
				MenuItem::new("file-text", format.label(), move || {
					if let Some(text) = shown().map(|g| export(&g, format)) {
						download(
							&format!("results-{}.{}", index + 1, format.extension()),
							text.as_bytes(),
						);
					}
				})
			})
			.collect();
		items.push(MenuItem::new("table", t!("Excel workbook"), move || {
			leptos::task::spawn_local(async move {
				let Some(grid) = shown() else {
					return;
				};
				if let Some(bytes) = crate::lazy::table_xlsx(grid).await {
					download(&format!("results-{}.xlsx", index + 1), &bytes);
				}
			});
		}));
		items
	};
	view! {
		<button
			class="flat"
			aria-haspopup="menu"
			title=t!("Save these results to a file")
			on:click=move |ev| {
				if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
					let rect = el.get_bounding_client_rect();
					menu.set(Some((start_edge(&rect, 0.0), rect.bottom() + 2.0)));
				}
			}
		>
			{icon("download")}
			{t!("Save as")}
		</button>
		<button
			class="flat"
			title=t!("Copy what is selected, or everything with its column names")
			on:click=move |_| on_copy.run(())
		>
			{icon("copy")}
			{t!("Copy")}
		</button>
		{move || {
			menu
				.get()
				.map(|at| {
					view! {
						<Menu items=items() at=at label=t!("Save results as") on_close=Callback::new(move |()| menu.set(None)) />
					}
				})
		}}
	}
}

/// A cell's value for the viewer. SQL Server cuts an untyped `FOR XML` / `FOR JSON` result into rows of about 2,000
/// characters: those come back joined (SSMS does the same when it opens them).
fn full_value(grid: &Grid, row: usize, column: usize) -> crate::features::query::cell_viewer::CellValue {
	let col = &grid.columns[column];
	let text = if grid.columns.len() == 1 && crate::features::query::pretty::split_result(&col.name).is_some() {
		(0..grid.loaded)
			.map(|r| grid.cell(r, column))
			.filter(|c| !matches!(c, Cell::Null))
			.map(cell_text)
			.collect()
	} else {
		cell_text(grid.cell(row, column))
	};
	crate::features::query::cell_viewer::CellValue {
		column: col.name.clone(),
		type_name: col.type_name.clone(),
		text,
	}
}

fn column_key(item: &(usize, Column)) -> (usize, String) {
	(item.0, item.1.name.clone())
}

/// Drag handle on a column header's far edge.
#[component]
fn ColumnResizer(widths: RwSignal<Vec<f64>>, col: usize) -> impl IntoView {
	let unit = crate::settings::use_unit();
	let start = StoredValue::new(None::<(f64, f64)>);
	view! {
		<span
			class="vgrid-resizer"
			aria-hidden="true"
			on:click=|ev| ev.stop_propagation()
			on:pointerdown=move |ev| {
				ev.stop_propagation();
				let width = widths.with_untracked(|w| w.get(col).copied().unwrap_or(100.0));
				start.set_value(Some((f64::from(ev.client_x()), width)));
				if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
					let _ = el.set_pointer_capture(ev.pointer_id());
				}
			}
			on:pointermove=move |ev| {
				if let Some((x, width)) = start.get_value() {
					let moved = (f64::from(ev.client_x()) - x) / unit.get_untracked();
					let new = (width + if rtl() { -moved } else { moved }).clamp(40.0, 1200.0);
					widths
						.update(|w| {
							if let Some(slot) = w.get_mut(col) {
								*slot = new;
							}
						});
				}
			}
			on:pointerup=move |_| start.set_value(None)
		/>
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::query::Value;

	use super::*;

	fn grid(rows: &[Vec<Value>], split: usize) -> Grid {
		let columns = (0..rows[0].len())
			.map(|i| Column::untyped(format!("c{i}"), true))
			.collect();
		let mut grid = Grid::new(columns);
		for chunk in rows.chunks(split) {
			let mut batch = RowBatch::new(rows[0].len());
			for row in chunk {
				batch.push(row);
			}
			grid.push(batch);
		}
		grid
	}

	fn sample() -> Grid {
		grid(
			&[
				vec![Value::Int(3), Value::Text("b".into())],
				vec![Value::Null, Value::Text("A".into())],
				vec![Value::Int(10), Value::Null],
				vec![Value::Int(-1), Value::Text("c".into())],
			],
			3,
		)
	}

	#[test]
	fn a_long_result_scrolls_to_its_last_row() {
		let short = Scale::of(1000, 23.0, 400.0);
		assert_eq!((short.height, short.by), (23_000.0, 1.0));
		assert!(short.moved(700.0).abs() < 1e-9);

		let (rows, row_h, view) = (2_000_000, 23.0, 423.0);
		let long = Scale::of(rows, row_h, view);
		assert_eq!(long.height, Scale::TALLEST);
		// The scroll bar at its end: the last row ends where the view does.
		let end = long.height - (view - row_h);
		let last = (rows as f64) * row_h - long.moved(end);
		assert!((last - (end + view - row_h)).abs() < 0.01, "{last}");
		assert!((long.shown(long.real(1234.0)) - 1234.0).abs() < 1e-6);
	}

	#[test]
	fn rows_are_found_across_batches() {
		let g = sample();
		assert_eq!(g.loaded, 4);
		assert_eq!(g.cell(0, 0), Cell::Int(3));
		assert_eq!(g.cell(3, 0), Cell::Int(-1));
		assert_eq!(g.cell(4, 0), Cell::Null);
	}

	/// More rows, and more pixels of them, than 16 bits hold; the page counts with 32.
	#[test]
	fn the_last_of_a_million_rows_is_found_and_sorted() {
		const ROWS: usize = 1_000_000;
		let mut g = Grid::new(vec![Column::untyped("n", false)]);
		for start in (0..ROWS).step_by(1000) {
			let mut batch = RowBatch::new(1);
			for n in start..start + 1000 {
				batch.push(&[Value::Int(i64::try_from(ROWS - n).expect("fits"))]);
			}
			g.push(batch);
		}
		assert_eq!(g.loaded, ROWS);
		assert_eq!(g.cell(ROWS - 1, 0), Cell::Int(1));
		assert_eq!(g.cell(ROWS, 0), Cell::Null);
		let order = sorted(&g, 0, false);
		assert_eq!((order[0], order[ROWS - 1]), (ROWS - 1, 0));
	}

	#[test]
	fn typed_values_are_copied_like_the_rest() {
		let mut g = sample();
		g.columns[0].type_name = "int".into();
		let changes = Changes::from([((0, 0), Some("7".into())), ((3, 1), None)]);
		let shown = g.with_changes(&changes);
		assert_eq!((shown.cell(0, 0), shown.cell(3, 1)), (Cell::Int(7), Cell::Null));
		assert_eq!(shown.cell(2, 0), Cell::Int(10));
		assert_eq!((g.cell(0, 0), shown.loaded), (Cell::Int(3), 4));
	}

	#[test]
	fn sorting_puts_nulls_first_and_numbers_in_order() {
		let g = sample();
		assert_eq!(sorted(&g, 0, false), vec![1, 3, 0, 2]);
		assert_eq!(sorted(&g, 0, true), vec![2, 0, 3, 1]);
		assert_eq!(sorted(&g, 1, false), vec![2, 1, 0, 3]);
	}

	#[test]
	fn copies_like_ssms() {
		let g = sample();
		let all = Rect {
			rows: (0, 3),
			cols: (0, 1),
		};
		assert_eq!(tsv(&g, None, all, false), "3\tb\r\nNULL\tA\r\n10\tNULL\r\n-1\tc\r\n");
		let order = sorted(&g, 0, false);
		let top = Rect {
			rows: (0, 1),
			cols: (0, 0),
		};
		assert_eq!(tsv(&g, Some(&order), top, true), "c0\r\nNULL\r\n-1\r\n");
	}

	#[test]
	fn results_to_text_pads_like_ssms() {
		let g = grid(
			&[
				vec![Value::Int(7), Value::Text("ab".into())],
				vec![Value::Int(123), Value::Null],
			],
			10,
		);
		assert_eq!(
			results_text(&g),
			"c0  c1\n--- ----\n  7 ab\n123 NULL\n\n(2 rows affected)\n"
		);
	}

	#[test]
	fn counts_are_grouped_in_thousands() {
		assert_eq!(thousands(7), "7");
		assert_eq!(thousands(1_284), "1,284");
		assert_eq!(thousands(284_113_000), "284,113,000");
		assert_eq!(rows_text(1), "1 row");
	}

	#[test]
	fn numbers_by_type() {
		assert!(is_number("decimal(18,2)") && is_number("int"));
		assert!(!is_number("nvarchar(50)") && !is_number("bit") && !is_number(""));
	}

	#[test]
	fn display_text_is_one_short_line() {
		assert_eq!(display_text(Cell::Text(TextKind::Text, "a\r\nb")), "a  b");
		let long = "x".repeat(300);
		assert_eq!(display_text(Cell::Text(TextKind::Text, &long)).chars().count(), 257);
		assert_eq!(display_text(Cell::Binary(&[0x0A, 0x1B])), "0x0A1B");
	}

	#[test]
	fn copy_as_in_list_and_insert() {
		let g = sample();
		let all = Rect {
			rows: (0, 3),
			cols: (0, 1),
		};
		assert_eq!(in_list(&g, None, all), "IN (3, N'b', NULL, N'A', 10, -1, N'c')");
		let ints = Rect {
			rows: (0, 3),
			cols: (0, 0),
		};
		// In display order (sorted descending here).
		assert_eq!(in_list(&g, Some(&[2, 0, 3, 1]), ints), "IN (10, 3, -1, NULL)");
		let script = insert_text(
			&g,
			None,
			Rect {
				rows: (1, 1),
				cols: (1, 1),
			},
		);
		assert!(
			script.ends_with("INSERT INTO [Results] ([c1]) VALUES (N'A');\n"),
			"{script}"
		);
	}
}
