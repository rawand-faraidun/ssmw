//! Generate Scripts: a database, or what is ticked of it, as a script that makes it again: in a query window, in one
//! file, or a file for each object. Structure, rows, or both.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::outline::{Outline, Part, PartKind};
use ssmw_domain::query::QueryEvent;
use ssmw_protocol::ConnectionId;
use ssmw_scripting::rows::{Inserts, no_rows, select_rows};
use ssmw_scripting::whole::{Choices, Rows, Whole};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, known, sort_rows};

use super::form::{Progress, progress_view, radio};
use super::kinds_label;
use super::reader::{Reader, Stop, outline, parts};
use crate::connection::{Api, use_link};
use crate::documents::use_documents;
use crate::features::query::export::BYTE_ORDER_MARK;
use crate::features::query::results::thousands;
use crate::features::query::table_export::file_name;
use crate::platform::Saved;
use crate::workspace::use_open_servers;
use crate::zip::ZipFile;

const COLUMNS: [HeadColumn; 5] = [
	HeadColumn::hidden(n!("Script")),
	HeadColumn::text(n!("Name")),
	HeadColumn::text(n!("Kind")),
	HeadColumn::number(n!("Rows")),
	HeadColumn::text(n!("Changed")),
];

/// Rows of the list shown at once: the filter finds the rest.
const SHOWN: usize = 500;
/// What an editor takes without getting slow.
pub(super) const WINDOW: usize = 8 << 20;
/// Text gathered before the browser gets it as one part of a file.
const PART: usize = 1 << 20;

/// Where the script goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
	Window,
	File,
	Files,
}

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ended {
	text: String,
	left_out: Vec<(String, String)>,
}

/// The script while it is written.
enum Paper {
	Window(String),
	File { parts: js_sys::Array, text: String },
	Files(Box<ZipFile>, String),
}

impl Paper {
	fn new(target: Target) -> Self {
		match target {
			Target::Window => Self::Window(String::new()),
			Target::File => Self::File {
				parts: js_sys::Array::new(),
				text: BYTE_ORDER_MARK.into(),
			},
			Target::Files => Self::Files(Box::new(ZipFile::new()), String::new()),
		}
	}

	/// What was written since the last time goes to the browser.
	fn flush(&mut self, all: bool) {
		match self {
			Self::Window(_) => {}
			Self::File { parts, text } => {
				if all || text.len() >= PART {
					parts.push(&wasm_bindgen::JsValue::from_str(text));
					text.clear();
				}
			}
			Self::Files(zip, text) => {
				if all || text.len() >= PART {
					zip.add(text.as_bytes());
					text.clear();
				}
			}
		}
	}

	fn write(&mut self, with: impl FnOnce(&mut String)) {
		match self {
			Self::Window(text) | Self::File { text, .. } | Self::Files(_, text) => with(text),
		}
		self.flush(false);
	}

	/// The next file of several.
	fn file(&mut self, name: &str) {
		self.flush(true);
		if let Self::Files(zip, text) = self {
			zip.file(name);
			text.push(BYTE_ORDER_MARK);
		}
	}
}

/// What to do, as the page said when the button was pressed.
struct Job {
	api: Api,
	connection: ConnectionId,
	database: String,
	outline: Outline,
	ticked: BTreeSet<usize>,
	choices: Choices,
	target: Target,
	stop: Stop,
	progress: RwSignal<Option<Progress>>,
}

/// The script, written.
struct Written {
	paper: Paper,
	objects: usize,
	rows: u64,
	left_out: Vec<(String, String)>,
}

/// `None`: stopped.
async fn write(job: &Job) -> Result<Option<Written>, String> {
	let whole = Whole::new(job.outline.clone(), &job.ticked, job.choices.clone());
	let list: Vec<(usize, Part)> = whole
		.order()
		.iter()
		.filter_map(|&i| whole.part(i).map(|p| (i, p.clone())))
		.collect();
	let objects = list.len();
	let whole = RefCell::new(whole);
	let mut done = 0;
	let finished = parts(
		job.api,
		job.connection,
		&job.database,
		&list,
		&job.stop,
		|index, fetched| {
			whole.borrow_mut().add(index, fetched);
			done += 1;
			let _ = job.progress.try_set(Some(Progress {
				what: t!("Reading objects").to_owned(),
				done,
				total: list.len() as u64,
			}));
		},
	)
	.await;
	if !finished {
		return Ok(None);
	}
	let whole = whole.into_inner();
	let paper = Rc::new(RefCell::new(Paper::new(job.target)));
	if job.target == Target::Files {
		for (name, text) in whole.files() {
			let mut paper = paper.borrow_mut();
			paper.file(&name);
			paper.write(|out| out.push_str(&text));
		}
	} else {
		paper.borrow_mut().write(|out| out.push_str(&whole.head()));
	}
	let mut left_out = whole.left_out().to_vec();
	let objects = objects - left_out.len();
	let Some(rows) = write_rows(job, &whole, &paper, &mut left_out).await? else {
		return Ok(None);
	};
	if job.target != Target::Files {
		paper.borrow_mut().write(|out| out.push_str(&whole.tail()));
	}
	paper.borrow_mut().flush(true);
	let paper = Rc::try_unwrap(paper).map_err(|_| t!("unexpected reply").to_owned())?;
	Ok(Some(Written {
		paper: paper.into_inner(),
		objects,
		rows,
		left_out,
	}))
}

/// The rows of every table, read over a connection of their own. `None`: stopped.
async fn write_rows(
	job: &Job,
	whole: &Whole,
	paper: &Rc<RefCell<Paper>>,
	left_out: &mut Vec<(String, String)>,
) -> Result<Option<u64>, String> {
	let tables = whole.tables();
	if tables.is_empty() {
		return Ok(Some(0));
	}
	let expected = |schema: &str, name: &str| {
		let of = |p: &&Part| p.kind == PartKind::Table && p.name == name && p.schema.as_deref() == Some(schema);
		let part = job.outline.parts.iter().find(of);
		part
			.and_then(|p| p.rows)
			.and_then(|n| u64::try_from(n).ok())
			.unwrap_or(0)
	};
	let total: u64 = tables.iter().map(|t| expected(&t.schema, &t.name)).sum();
	let reader = Reader::open(job.api, job.connection, &job.database).await?;
	let count = Rc::new(std::cell::Cell::new(0_u64));
	for table in &tables {
		if job.stop.is_stopped() {
			break;
		}
		let label = format!("{}.{}", table.schema, table.name);
		if let Some(why) = no_rows(table) {
			left_out.push((t!("Rows of {0}", 0 = label), why.to_owned()));
			continue;
		}
		let (Ok(sql), Ok(inserts)) = (select_rows(table), Inserts::new(table, job.choices.if_missing)) else {
			continue;
		};
		if job.target == Target::Files {
			let mut paper = paper.borrow_mut();
			paper.file(&file_name(&format!("{label}.Rows"), "sql"));
			paper.write(|out| out.push_str(&whole.use_database()));
		}
		let inserts = Rc::new(RefCell::new(inserts));
		let on = {
			let (inserts, paper, count, progress) = (inserts.clone(), paper.clone(), count.clone(), job.progress);
			move |event: QueryEvent| {
				if let QueryEvent::Rows(batch) = event {
					paper.borrow_mut().write(|out| inserts.borrow_mut().add(&batch, out));
					count.set(count.get() + batch.len() as u64);
					let _ = progress.try_set(Some(Progress {
						what: t!("Reading rows of {0}", 0 = label),
						done: count.get(),
						total: total.max(count.get()),
					}));
				}
			}
		};
		let ran = reader.run(&sql, &job.stop, on).await;
		paper.borrow_mut().write(|out| inserts.borrow_mut().end(out));
		if let Err(why) = ran
			&& !job.stop.is_stopped()
		{
			let label = format!("{}.{}", table.schema, table.name);
			left_out.push((t!("Some rows of {0}", 0 = label), why));
		}
		if matches!(&*paper.borrow(), Paper::Window(text) if text.len() > WINDOW) {
			break;
		}
	}
	reader.close().await;
	Ok((!job.stop.is_stopped()).then(|| count.get()))
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(crate) fn ScriptsPage(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let database = StoredValue::new(database);
	let form = RwSignal::new(None::<Result<Outline, String>>);
	let ticked = RwSignal::new(BTreeSet::<usize>::new());
	let filter = RwSignal::new(String::new());
	let sort = RwSignal::new(None::<Sort>);
	let choices = RwSignal::new(Choices::default());
	let rows = RwSignal::new(Rows::Without);
	let target = RwSignal::new(Target::Window);
	let progress = RwSignal::new(None::<Progress>);
	let stop = StoredValue::new(Stop::default());
	let ended = RwSignal::new(None::<Result<Ended, String>>);

	let load = move || {
		form.set(None);
		spawn_local(async move {
			let read = outline(api, connection, database.get_value()).await;
			if let Ok(o) = &read {
				let _ = ticked.try_set((0..o.parts.len()).collect());
			}
			let _ = form.try_set(Some(read));
		});
	};
	load();
	on_cleanup(move || {
		let _ = stop.try_with_value(|s| s.stop(api));
	});

	// The kinds that are here, with the numbers of their parts.
	let kinds = Memo::new(move |_| {
		form.with(|f| {
			let Some(Ok(o)) = f else { return Vec::new() };
			PartKind::ALL
				.into_iter()
				.map(|kind| {
					let of = o.parts.iter().enumerate().filter(|(_, p)| p.kind == kind);
					(kind, of.map(|(i, _)| i).collect::<Vec<_>>())
				})
				.filter(|(_, of)| !of.is_empty())
				.collect::<Vec<_>>()
		})
	});
	let matching = Memo::new(move |_| {
		let needle = filter.with(|f| f.trim().to_lowercase());
		form.with(|f| {
			let Some(Ok(o)) = f else { return Vec::new() };
			let mut list: Vec<(usize, Part)> = o
				.parts
				.iter()
				.enumerate()
				.filter(|(_, p)| needle.is_empty() || p.label().to_lowercase().contains(&needle))
				.map(|(i, p)| {
					(
						i,
						Part {
							text: None,
							..p.clone()
						},
					)
				})
				.collect();
			sort_rows(&mut list, sort.get(), |(_, p), column| match column {
				1 => SortKey::text(&p.label()),
				2 => SortKey::text(kinds_label(p.kind)),
				#[allow(clippy::cast_precision_loss, reason = "only sorts")]
				3 => SortKey::Number(p.rows.unwrap_or(-1) as f64),
				_ => SortKey::text(p.modified.as_deref().unwrap_or_default()),
			});
			list
		})
	});
	let set_all = move |of: Vec<usize>, on: bool| {
		ticked.update(|t| {
			for i in of {
				if on {
					t.insert(i);
				} else {
					t.remove(&i);
				}
			}
		});
	};

	let start = move |_| {
		let Some(Ok(outline)) = form.get_untracked() else {
			return;
		};
		let fresh = Stop::default();
		stop.set_value(fresh.clone());
		ended.set(None);
		progress.set(Some(Progress {
			what: t!("Reading objects").to_owned(),
			done: 0,
			total: 1,
		}));
		let job = Job {
			api,
			connection,
			database: database.get_value(),
			outline,
			ticked: ticked.get_untracked(),
			choices: Choices {
				rows: rows.get_untracked(),
				..choices.get_untracked()
			},
			target: target.get_untracked(),
			stop: fresh,
			progress,
		};
		spawn_local(async move {
			let written = write(&job).await;
			// The page is gone.
			if progress.try_set(None).is_some() {
				return;
			}
			let result = match written {
				Ok(Some(w)) => {
					deliver(&job, w, |text| {
						crate::workspace::open_script(open, docs, connection, Some(database.get_value()), text);
					})
					.await
				}
				Ok(None) => Err(t!("Stopped: nothing was written.").to_owned()),
				Err(e) => Err(e),
			};
			let _ = ended.try_set(Some(result));
		});
	};

	let tick = move |label: &'static str, get: fn(&Choices) -> bool, set: fn(&mut Choices, bool)| {
		view! {
			<label class="check">
				<input
					type="checkbox"
					disabled=move || rows.get() == Rows::Only
					prop:checked=move || choices.with(get)
					on:change=move |ev| choices.update(|c| set(c, event_target_checked(&ev)))
				/>
				{label}
			</label>
		}
	};
	let busy = move || progress.with(Option::is_some);

	let what = move |truncated: bool| {
		view! {
			<fieldset class="card" disabled=busy>
				<legend>{t!("What to script")}</legend>
				<div class="checks">
					{move || {
						kinds
							.get()
							.into_iter()
							.map(|(kind, of)| {
								let count = of.len();
								let (all, some, of) = (of.clone(), of.clone(), StoredValue::new(of));
								view! {
									<label class="check">
										<input
											type="checkbox"
											prop:checked=move || ticked.with(|t| all.iter().all(|i| t.contains(i)))
											prop:indeterminate=move || {
												ticked
													.with(|t| {
														let on = some.iter().filter(|i| t.contains(i)).count();
														on > 0 && on < count
													})
											}
											on:change=move |ev| set_all(of.get_value(), event_target_checked(&ev))
										/>
										{kinds_label(kind)}
										<span class="hint">{thousands(count as u64)}</span>
									</label>
								}
							})
							.collect_view()
					}}
				</div>
				<div class="list-tools">
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || {
								matching.with(|m| !m.is_empty() && ticked.with(|t| m.iter().all(|(i, _)| t.contains(i))))
							}
							on:change=move |ev| {
								let of = matching.with_untracked(|m| m.iter().map(|(i, _)| *i).collect());
								set_all(of, event_target_checked(&ev));
							}
						/>
						{t!("All that match")}
					</label>
					<input
						class="mapping-filter"
						type="search"
						autocomplete="off"
						aria-label=t!("Filter by name")
						placeholder=t!("Filter")
						prop:value=move || filter.get()
						on:input=move |ev| filter.set(event_target_value(&ev))
					/>
					<span class="hint">
						{move || {
							let all: usize = kinds.with(|k| k.iter().map(|(_, of)| of.len()).sum());
							t!("{0} of {1} ticked", 0 = ticked.with(BTreeSet::len), 1 = all)
						}}
					</span>
				</div>
				<div class="grant-scroll">
					<table class="details-table static-rows">
						<caption class="visually-hidden">{t!("What to script")}</caption>
						<thead>
							<SortHead columns=COLUMNS.to_vec() sort=sort />
						</thead>
						<tbody>
							<For
								each=move || matching.with(|m| m.iter().take(SHOWN).cloned().collect::<Vec<_>>())
								key=|(i, _)| *i
								let:((index, p))
							>
								<tr>
									<td>
										<input
											type="checkbox"
											aria-label=t!("Script {0}", 0 = p.label())
											prop:checked=move || ticked.with(|t| t.contains(&index))
											on:change=move |ev| set_all(vec![index], event_target_checked(&ev))
										/>
									</td>
									<th scope="row">
										<bdi dir="ltr">{p.label()}</bdi>
									</th>
									<td>{kinds_label(p.kind)}</td>
									<td class="num">{p.rows.and_then(|n| u64::try_from(n).ok()).map(thousands)}</td>
									<td class="nowrap">{p.modified.clone()}</td>
								</tr>
							</For>
						</tbody>
					</table>
				</div>
				<Show when=move || matching.with(|m| m.len() > SHOWN)>
					<p class="hint">{t!("The first {0} show: filter for the others.", 0 = SHOWN)}</p>
				</Show>
				{truncated
					.then(|| {
						view! {
							<p class="warning">{t!("This database has more objects than one page takes: the last ones are missing.")}</p>
						}
					})}
			</fieldset>
		}
	};
	let how = move || {
		view! {
			<fieldset class="card" disabled=busy>
				<legend>{t!("Script")}</legend>
				{radio(
					t!("What goes into the script").to_owned(),
					format!("script-rows-{connection}"),
					rows,
					[(Rows::Without, t!("Structure")), (Rows::With, t!("Structure and rows")), (Rows::Only, t!("Rows"))],
				)}
				<div class="checks">
					{tick(t!("Indexes"), |c| c.indexes, |c, on| c.indexes = on)}
					{tick(t!("Foreign keys"), |c| c.foreign_keys, |c, on| c.foreign_keys = on)}
					{tick(t!("Permissions"), |c| c.permissions, |c, on| c.permissions = on)}
					{tick(t!("Descriptions"), |c| c.descriptions, |c, on| c.descriptions = on)}
					{tick(t!("Filegroups and partitions"), |c| c.storage, |c, on| c.storage = on)}
				</div>
				<div class="checks">
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || choices.with(|c| c.use_database)
							on:change=move |ev| choices.update(|c| c.use_database = event_target_checked(&ev))
						/>
						{t!("Begin with USE")}
					</label>
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || choices.with(|c| c.if_missing)
							on:change=move |ev| choices.update(|c| c.if_missing = event_target_checked(&ev))
						/>
						{t!("Only what isn't there yet")}
					</label>
					{tick(t!("Drop everything first"), |c| c.drop_first, |c, on| c.drop_first = on)}
				</div>
				<Show when=move || choices.with(|c| c.drop_first) && rows.get() != Rows::Only>
					<p class="warning">
						{t!("The script drops the ticked objects, and the rows in them, before it makes them again.")}
					</p>
				</Show>
			</fieldset>
			<fieldset class="card" disabled=busy>
				<legend>{t!("Destination")}</legend>
				{radio(
					t!("Destination").to_owned(),
					format!("script-target-{connection}"),
					target,
					[
						(Target::Window, t!("Query window")),
						(Target::File, t!("One file")),
						(Target::Files, t!("A file for each object (.zip)")),
					],
				)}
			</fieldset>
		}
	};
	let status = move || {
		if let Some(p) = progress.get() {
			return Some(progress_view(p));
		}
		match ended.get()? {
			Ok(e) => Some(view! { <p class="success">{e.text}</p> }.into_any()),
			Err(e) => Some(
				view! {
					<p class="auth-error" role="alert">
						{e}
					</p>
				}
				.into_any(),
			),
		}
	};
	let left_out = move || {
		let list = ended.with(|e| {
			e.as_ref()
				.and_then(|e| e.as_ref().ok())
				.map(|e| e.left_out.clone())
				.unwrap_or_default()
		});
		(!list.is_empty()).then(|| {
			view! {
				<section class="card" aria-label=t!("Left out")>
					<h3>{t!("Left out")}</h3>
					<ul class="problems">
						{list
							.into_iter()
							.map(|(name, why)| {
								view! {
									<li>
										<bdi>{name}</bdi>
										": "
										{known(&why)}
									</li>
								}
							})
							.collect_view()}
					</ul>
				</section>
			}
		})
	};

	view! {
		<div class="page-form login-page move-page" role="form" aria-label=t!("Generate Scripts")>
			<header class="page-head">
				<h2>{move || t!("Generate Scripts · {0}", 0 = database.get_value())}</h2>
			</header>
			{move || match form
				.with(|f| f.as_ref().map(|f| f.as_ref().map(|o| (o.parts.is_empty(), o.truncated)).map_err(Clone::clone)))
			{
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok((true, _))) => view! { <p class="empty">{t!("This database has nothing to script.")}</p> }.into_any(),
				Some(Ok((false, truncated))) => {
					view! {
						{what(truncated)}
						{how()}
					}
						.into_any()
				}
			}}
			{left_out}
			<footer class="page-actions">
				<button class="flat" disabled=busy on:click=move |_| load()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<div class="page-status" aria-live="polite">
					{status}
				</div>
				<Show
					when=busy
					fallback=move || {
						view! {
							<button class="primary" disabled=move || ticked.with(BTreeSet::is_empty) on:click=start>
								{t!("Generate")}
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

/// Hands the script over and says what became of it.
async fn deliver(job: &Job, written: Written, show: impl FnOnce(String)) -> Result<Ended, String> {
	let mut text = if job.choices.rows == Rows::Without {
		t!("Objects scripted: {0}.", 0 = thousands(written.objects as u64))
	} else {
		t!(
			"Objects scripted: {0}, rows: {1}.",
			0 = thousands(written.objects as u64),
			1 = thousands(written.rows)
		)
	};
	let (name, parts) = match written.paper {
		Paper::Window(script) if script.len() > WINDOW => {
			return Err(t!("The script is too long for a query window: save it as a file.").to_owned());
		}
		Paper::Window(script) => {
			show(script);
			return Ok(Ended {
				text,
				left_out: written.left_out,
			});
		}
		Paper::File { parts, .. } => (file_name(&job.database, "sql"), parts),
		Paper::Files(zip, _) => {
			let parts = zip
				.finish()
				.ok_or_else(|| t!("The files are too large for one zip (4 GB, 65,535 files).").to_owned())?;
			(file_name(&job.database, "zip"), parts)
		}
	};
	match crate::platform::save(&name, &parts).await? {
		Saved::Not => return Err(t!("Not saved.").to_owned()),
		Saved::Downloads | Saved::At(_) => {
			text.push(' ');
			text.push_str(&t!("Saved {0}.", 0 = name));
		}
	}
	Ok(Ended {
		text,
		left_out: written.left_out,
	})
}
