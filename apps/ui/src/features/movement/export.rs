//! Export Data: every row of a table or view straight into a file, without a grid in between.

use std::cell::RefCell;
use std::rc::Rc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::query::{Column, QueryEvent, RowBatch};
use ssmw_protocol::ConnectionId;
use ssmw_scripting::rows::{Inserts, no_rows, select_rows};
use ssmw_tsql::quote_ident;
use ssmw_ui_kit::{icon, known};

use super::form::{Progress, progress_view, radio};
use super::reader::{Reader, Stop, table as read_table};
use crate::connection::use_link;
use crate::features::query::export::{BYTE_ORDER_MARK, json_row};
use crate::features::query::results::thousands;
use crate::features::query::results_file::ResultsFile;
use crate::features::query::table_export::file_name;
use crate::features::query::xlsx::WorkbookFile;
use crate::platform::Saved;

/// Text gathered before the browser gets it as one part of the file.
const PART: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
	Csv,
	Excel,
	Json,
	Insert,
}

impl Format {
	const fn extension(self) -> &'static str {
		match self {
			Self::Csv => "csv",
			Self::Excel => "xlsx",
			Self::Json => "json",
			Self::Insert => "sql",
		}
	}
}

/// Text that grows into the parts of a file.
struct Text {
	parts: js_sys::Array,
	text: String,
}

impl Text {
	fn new(start: impl Into<String>) -> Self {
		Self {
			parts: js_sys::Array::new(),
			text: start.into(),
		}
	}

	fn flush(&mut self, all: bool) {
		if all || self.text.len() >= PART {
			self.parts.push(&wasm_bindgen::JsValue::from_str(&self.text));
			self.text.clear();
		}
	}
}

/// The file while it is written.
enum Paper {
	Csv(ResultsFile),
	Excel(Option<WorkbookFile>),
	Json(Text, Vec<String>, u64),
	Insert(Text, Box<Inserts>),
}

impl Paper {
	fn columns(&mut self, columns: Vec<Column>) {
		match self {
			Self::Csv(file) => file.columns(&columns),
			Self::Excel(file) => *file = Some(WorkbookFile::new(columns)),
			Self::Json(_, names, _) => *names = columns.into_iter().map(|c| c.name).collect(),
			Self::Insert(..) => {}
		}
	}

	fn rows(&mut self, batch: &RowBatch) {
		match self {
			Self::Csv(file) => file.rows(batch),
			Self::Excel(file) => {
				if let Some(file) = file {
					file.rows(batch);
				}
			}
			Self::Json(out, names, rows) => {
				for r in 0..batch.len() {
					out.text.push_str(if *rows == 0 { "\n  " } else { ",\n  " });
					json_row(&mut out.text, names.iter().map(String::as_str), |c| batch.cell(r, c));
					*rows += 1;
				}
				out.flush(false);
			}
			Self::Insert(out, inserts) => {
				inserts.add(batch, &mut out.text);
				out.flush(false);
			}
		}
	}

	/// The parts to save; `None`: too large for a workbook.
	fn finish(self) -> Option<js_sys::Array> {
		match self {
			Self::Csv(file) => Some(file.finish()),
			Self::Excel(file) => file?.finish(),
			Self::Json(mut out, _, rows) => {
				out.text.push_str(if rows == 0 { "]\n" } else { "\n]\n" });
				out.flush(true);
				Some(out.parts)
			}
			Self::Insert(mut out, mut inserts) => {
				inserts.end(&mut out.text);
				out.flush(true);
				Some(out.parts)
			}
		}
	}
}

fn unexpected() -> String {
	t!("unexpected reply").to_owned()
}

fn two_part(schema: &str, name: &str) -> Result<String, String> {
	let quoted = |n: &str| quote_ident(n).map_err(|e| e.to_string());
	Ok(format!("{}.{}", quoted(schema)?, quoted(name)?))
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(super) fn ExportPage(connection: ConnectionId, database: String, schema: String, name: String) -> impl IntoView {
	let api = use_link();
	let title = format!("{schema}.{name}");
	let group = format!("export-format-{connection}-{database}-{title}");
	let place = StoredValue::new((database, schema, name));
	// Its columns, and whether it is a table.
	let columns = RwSignal::new(None::<Result<Vec<String>, String>>);
	let table = RwSignal::new(false);
	let ticked = RwSignal::new(Vec::<bool>::new());
	let format = RwSignal::new(Format::Csv);
	let progress = RwSignal::new(None::<Progress>);
	let ended = RwSignal::new(None::<Result<String, String>>);
	let stop = StoredValue::new(Stop::default());
	on_cleanup(move || {
		let _ = stop.try_with_value(|s| s.stop(api));
	});

	spawn_local(async move {
		let (database, schema, name) = place.get_value();
		let read = async {
			let from = two_part(&schema, &name)?;
			let sql = format!(
				"SELECT TOP (0) * FROM {from};\nSELECT CASE WHEN OBJECTPROPERTY(OBJECT_ID({}), 'IsUserTable') = 1 THEN 1 ELSE 0 \
				 END AS [table];",
				ssmw_tsql::quote_string(&from)
			);
			let reader = Reader::open(api, connection, &database).await?;
			let found = Rc::new(RefCell::new(None::<Vec<String>>));
			let on = {
				let found = found.clone();
				move |event: QueryEvent| {
					if let QueryEvent::ResultSet { columns } = event {
						let names = || columns.into_iter().map(|c| c.name).collect();
						found.borrow_mut().get_or_insert_with(names);
					}
				}
			};
			let ran = reader.run(&sql, &stop.get_value(), on).await;
			let is_table = match ran {
				Ok(()) => {
					let sql = sql.lines().skip(1).collect::<Vec<_>>().join("\n");
					reader.number(&sql, &stop.get_value()).await
				}
				Err(why) => Err(why),
			};
			reader.close().await;
			let names = found.borrow_mut().take().ok_or_else(unexpected);
			is_table.and_then(|is| Ok((names?, is == Some(1))))
		};
		let read = read.await;
		if let Ok((names, is_table)) = &read {
			let _ = ticked.try_set(vec![true; names.len()]);
			let _ = table.try_set(*is_table);
		}
		let _ = columns.try_set(Some(read.map(|(names, _)| names)));
	});

	let start = move |_| {
		let Some(Ok(names)) = columns.get_untracked() else {
			return;
		};
		let (database, schema, name) = place.get_value();
		let on = ticked.get_untracked();
		let names: Vec<String> = names
			.into_iter()
			.zip(on)
			.filter(|(_, on)| *on)
			.map(|(n, _)| n)
			.collect();
		let format = format.get_untracked();
		let fresh = Stop::default();
		stop.set_value(fresh.clone());
		ended.set(None);
		let step = move |done: u64| {
			let _ = progress.try_set(Some(Progress {
				what: t!("Reading rows").to_owned(),
				done,
				total: 0,
			}));
		};
		step(0);
		spawn_local(async move {
			let written = async {
				let (sql, paper) = if format == Format::Insert {
					let mut table = read_table(api, connection, &database, &schema, &name).await?;
					table.columns.retain(|c| names.contains(&c.name));
					if let Some(why) = no_rows(&table) {
						return Err(known(why));
					}
					let inserts = Inserts::new(&table, false).map_err(|e| e.to_string())?;
					let sql = select_rows(&table).map_err(|e| e.to_string())?;
					(sql, Paper::Insert(Text::new(BYTE_ORDER_MARK), Box::new(inserts)))
				} else {
					let quoted: Result<Vec<String>, _> = names.iter().map(|n| quote_ident(n)).collect();
					let quoted = quoted.map_err(|e| e.to_string())?.join(", ");
					let sql = format!("SELECT {quoted} FROM {};", two_part(&schema, &name)?);
					let paper = match format {
						Format::Excel => Paper::Excel(None),
						Format::Json => Paper::Json(Text::new("["), Vec::new(), 0),
						_ => Paper::Csv(ResultsFile::new()),
					};
					(sql, paper)
				};
				let reader = Reader::open(api, connection, &database).await?;
				let state = Rc::new(RefCell::new((paper, 0_u64)));
				let on = {
					let state = state.clone();
					move |event: QueryEvent| {
						let (paper, count) = &mut *state.borrow_mut();
						match event {
							QueryEvent::ResultSet { columns } => paper.columns(columns),
							QueryEvent::Rows(batch) => {
								paper.rows(&batch);
								*count += batch.len() as u64;
								step(*count);
							}
							_ => {}
						}
					}
				};
				let ran = reader.run(&sql, &fresh, on).await;
				reader.close().await;
				if fresh.is_stopped() {
					return Err(t!("Stopped: nothing was written.").to_owned());
				}
				ran?;
				let state = Rc::try_unwrap(state).map_err(|_| unexpected())?;
				let (paper, rows) = state.into_inner();
				let parts = paper
					.finish()
					.ok_or_else(|| t!("The rows are too many for a workbook (4 GB): choose CSV.").to_owned())?;
				Ok((parts, rows))
			};
			let written = written.await;
			// The page is gone.
			if progress.try_set(None).is_some() {
				return;
			}
			let result = match written {
				Ok((parts, rows)) => {
					let file = file_name(&format!("{schema}.{name}"), format.extension());
					match crate::platform::save(&file, &parts).await {
						Ok(Saved::Not) => Err(t!("Not saved.").to_owned()),
						Ok(_) => Ok(t!("Rows saved in {0}: {1}.", 0 = file, 1 = thousands(rows))),
						Err(why) => Err(why),
					}
				}
				Err(why) => Err(why),
			};
			let _ = ended.try_set(Some(result));
		});
	};
	let busy = move || progress.with(Option::is_some);
	let formats = move || {
		let mut list = vec![
			(Format::Csv, "CSV"),
			(Format::Excel, t!("Excel")),
			(Format::Json, "JSON"),
		];
		if table.get() {
			list.push((Format::Insert, t!("INSERT script")));
		}
		radio(t!("Format").to_owned(), group.clone(), format, list)
	};
	let list = move || match columns.get() {
		None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
		Some(Err(e)) => view! {
			<p class="auth-error" role="alert">
				{e}
			</p>
		}
		.into_any(),
		Some(Ok(names)) => {
			let boxes = names
				.into_iter()
				.enumerate()
				.map(|(i, name)| {
					view! {
						<label class="check">
							<input
								type="checkbox"
								prop:checked=move || ticked.with(|t| t.get(i).copied().unwrap_or_default())
								on:change=move |ev| ticked.update(|t| t[i] = event_target_checked(&ev))
							/>
							<bdi>{name}</bdi>
						</label>
					}
				})
				.collect_view();
			view! {
				<label class="check">
					<input
						type="checkbox"
						prop:checked=move || ticked.with(|t| t.iter().all(|on| *on))
						prop:indeterminate=move || ticked.with(|t| t.iter().any(|on| *on) && !t.iter().all(|on| *on))
						on:change=move |ev| ticked.update(|t| t.fill(event_target_checked(&ev)))
					/>
					{t!("All columns")}
				</label>
				<div class="grant-scroll">
					<div class="checks role-checks">{boxes}</div>
				</div>
			}
			.into_any()
		}
	};
	let status = move || {
		if let Some(p) = progress.get() {
			return Some(progress_view(p));
		}
		Some(match ended.get()? {
			Ok(text) => view! { <p class="success">{text}</p> }.into_any(),
			Err(e) => view! {
				<p class="auth-error" role="alert">
					{e}
				</p>
			}
			.into_any(),
		})
	};
	view! {
		<div class="page-form login-page move-page" role="form" aria-label=t!("Export Data")>
			<header class="page-head">
				<h2>{t!("Export Data · {0}", 0 = title)}</h2>
			</header>
			<fieldset class="card" disabled=busy>
				<legend>{t!("File")}</legend>
				{formats}
				<Show when=move || format.get() == Format::Csv>
					<p class="hint">
						{t!(
							"NULL is written as the word NULL, and a text that a spreadsheet would run as a formula gets a ' in front."
						)}
					</p>
				</Show>
			</fieldset>
			<fieldset class="card" disabled=busy>
				<legend>{t!("Columns")}</legend>
				{list}
			</fieldset>
			<footer class="page-actions">
				<div class="page-status" aria-live="polite">
					{status}
				</div>
				<Show
					when=busy
					fallback=move || {
						view! {
							<button class="primary" disabled=move || !ticked.with(|t| t.contains(&true)) on:click=start>
								{icon("download")}
								{t!("Export")}
							</button>
						}
					}
				>
					<button on:click=move |_| stop.with_value(|s| s.stop(api))>{t!("Cancel")}</button>
				</Show>
			</footer>
		</div>
	}
}
