//! The rows of the tables two databases have in common: how many differ, which, and the script.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::outline::{Outline, PartKind};
use ssmw_domain::query::{QueryEvent, RowBatch};
use ssmw_scripting::compare::Found;
use ssmw_scripting::data::{Changes, MOST_ROWS, Pair, Rows, begin, end, in_order};
use ssmw_scripting::rows::select_rows;
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, known, sort_rows};

use super::super::reader::{Reader, Stop, outline, table as read_table};
use super::structure::found_text;
use super::{Notes, Place, Places, Work};
use crate::features::query::results::{cell_text, thousands};

const COLUMNS: [HeadColumn; 6] = [
	HeadColumn::hidden(n!("Compare")),
	HeadColumn::text(n!("Table")),
	HeadColumn::number(n!("Rows in the source")),
	HeadColumn::number(n!("Rows in the target")),
	HeadColumn::text(n!("Difference")),
	HeadColumn::hidden(n!("Rows")),
];

/// Rows of the list shown at once: the filter finds the rest.
const SHOWN: usize = 500;
/// Different rows that are shown, and that are read by their keys.
const FIRST: usize = 100;

/// A table both databases have.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Common {
	label: String,
	source: (String, String),
	target: (String, String),
	/// As the catalogs count them.
	rows: (Option<u64>, Option<u64>),
}

fn common(source: &Outline, target: &Outline) -> Vec<Common> {
	let name = |p: &ssmw_domain::outline::Part| (p.schema.clone().unwrap_or_default(), p.name.clone());
	let low = |(a, b): &(String, String)| (a.to_lowercase(), b.to_lowercase());
	let count = |rows: Option<i64>| rows.and_then(|n| u64::try_from(n).ok());
	let tables = |o: &Outline| {
		o.parts
			.iter()
			.filter(|p| p.kind == PartKind::Table)
			.cloned()
			.collect::<Vec<_>>()
	};
	let there: HashMap<_, _> = tables(target).into_iter().map(|p| (low(&name(&p)), p)).collect();
	let here = tables(source).into_iter();
	here
		.filter_map(|p| {
			let other = there.get(&low(&name(&p)))?;
			Some(Common {
				label: p.label(),
				source: name(&p),
				target: name(other),
				rows: (count(p.rows), count(other.rows)),
			})
		})
		.collect()
}

/// What came of one table.
#[derive(Clone)]
enum Outcome {
	Compared(Arc<Rows>),
	Not(String),
}

impl Outcome {
	fn text(&self) -> String {
		match self {
			Self::Not(why) => format!("{}: {}", t!("Can't be compared"), known(why)),
			Self::Compared(rows) if rows.are_same() => t!("The same").to_owned(),
			Self::Compared(rows) => {
				let (different, left, right) = rows.counts();
				let one = |found: Found, n: usize| (n > 0).then(|| format!("{}: {}", found_text(found), thousands(n as u64)));
				let all = [
					one(Found::Different, different),
					one(Found::OnlyLeft, left),
					one(Found::OnlyRight, right),
				];
				all.into_iter().flatten().collect::<Vec<_>>().join(" · ")
			}
		}
	}

	fn differs(&self) -> bool {
		matches!(self, Self::Compared(rows) if !rows.are_same())
	}
}

/// A connection to each of the two.
struct Readers {
	source: Reader,
	target: Reader,
}

impl Readers {
	async fn open(work: Work, places: &Places) -> Result<Self, String> {
		let open = |p: &Place| {
			let p = p.clone();
			async move { Reader::open(work.api, p.connection, &p.database).await }
		};
		let source = open(&places.source).await?;
		match open(&places.target).await {
			Ok(target) => Ok(Self { source, target }),
			Err(why) => {
				source.close().await;
				Err(why)
			}
		}
	}

	async fn close(self) {
		self.source.close().await;
		self.target.close().await;
	}
}

/// Reads rows and hands them over.
async fn each(reader: &Reader, sql: &str, stop: &Stop, on: impl Fn(&RowBatch) + 'static) -> Result<(), String> {
	reader
		.run(sql, stop, move |event| {
			if let QueryEvent::Rows(batch) = event {
				on(&batch);
			}
		})
		.await
}

/// Compares one table. The inner error is about this table only.
async fn one(
	work: Work,
	places: &Places,
	readers: &Readers,
	t: &Common,
	stop: &Stop,
	step: impl Fn(u64) + Clone + 'static,
) -> Result<Rows, String> {
	let too_many = || t!("it has more than {0} rows", 0 = thousands(MOST_ROWS as u64));
	let most = MOST_ROWS as u64;
	if t.rows.0.is_some_and(|n| n > most) || t.rows.1.is_some_and(|n| n > most) {
		return Err(too_many());
	}
	let (from, to) = (&places.source, &places.target);
	let left = read_table(work.api, from.connection, &from.database, &t.source.0, &t.source.1).await?;
	let right = read_table(work.api, to.connection, &to.database, &t.target.0, &t.target.1).await?;
	let pair = Pair::new(&left, &right).map_err(str::to_owned)?;
	let read_left = select_rows(&pair.left).map_err(|e| e.to_string())?;
	let read_right = select_rows(&pair.right).map_err(|e| e.to_string())?;
	let rows = Rc::new(RefCell::new(Rows::new(pair)));
	let fits = Rc::new(Cell::new(true));
	for (reader, sql, is_left) in [(&readers.source, read_left, true), (&readers.target, read_right, false)] {
		let (rows, fits, step) = (rows.clone(), fits.clone(), step.clone());
		each(reader, &sql, stop, move |batch| {
			// The catalog counted fewer: the rest is read, but not kept.
			if fits.get() {
				let mut rows = rows.borrow_mut();
				fits.set(if is_left {
					rows.add_left(batch)
				} else {
					rows.add_right(batch)
				});
			}
			step(batch.len() as u64);
		})
		.await?;
	}
	if !fits.get() {
		return Err(too_many());
	}
	let rows = Rc::try_unwrap(rows).map_err(|_| t!("unexpected reply").to_owned())?;
	Ok(rows.into_inner())
}

/// What the script does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Does {
	insert: bool,
	update: bool,
	delete: bool,
}

/// The script for these tables. `None`: stopped.
async fn write(
	work: Work,
	places: &Places,
	tables: Vec<Arc<Rows>>,
	does: Does,
	stop: &Stop,
) -> Result<Option<String>, String> {
	let definitions: Vec<_> = tables.iter().map(|r| r.pair.right.clone()).collect();
	let order = in_order(&definitions);
	let mut deletes = String::new();
	let mut updates = String::new();
	let mut inserts = String::new();
	let reader = Reader::open(work.api, places.source.connection, &places.source.database).await?;
	let written = async {
		for (done, at) in order.iter().enumerate() {
			if stop.is_stopped() {
				return Ok(false);
			}
			work.step(t!("Writing the script"), done as u64, order.len() as u64);
			let rows = &tables[*at];
			let (different, only_left, _) = rows.counts();
			let wanted = if does.update { different } else { 0 } + if does.insert { only_left } else { 0 };
			if wanted == 0 {
				continue;
			}
			let sql = if different + only_left <= FIRST {
				let keys = rows.first(FIRST);
				let keys: Vec<&str> = keys
					.iter()
					.filter(|(f, _)| *f != Found::OnlyRight)
					.map(|(_, k)| k.as_str())
					.collect();
				rows.select(true, &keys)
			} else {
				select_rows(&rows.pair.left)
			};
			let sql = sql.map_err(|e| e.to_string())?;
			let changes = Rc::new(RefCell::new(Changes::new(rows).map_err(|e| e.to_string())?));
			let failed = Rc::new(RefCell::new(None));
			let on = {
				let (changes, failed, rows) = (changes.clone(), failed.clone(), rows.clone());
				move |batch: &RowBatch| {
					if let Err(e) = changes.borrow_mut().add(&rows, batch) {
						*failed.borrow_mut() = Some(e.to_string());
					}
				}
			};
			each(&reader, &sql, stop, on).await?;
			if let Some(why) = failed.borrow_mut().take() {
				return Err(why);
			}
			let mut changes = changes.borrow_mut();
			changes.end();
			if does.update {
				updates.push_str(&changes.update);
			}
			if does.insert {
				inserts.push_str(&changes.insert);
			}
		}
		Ok(true)
	};
	let written = written.await;
	reader.close().await;
	if stop.is_stopped() || !written? {
		return Ok(None);
	}
	if does.delete {
		// Rows that point at others go before those.
		for at in order.iter().rev() {
			let rows = &tables[*at];
			let changes = Changes::new(rows).map_err(|e| e.to_string())?;
			deletes.push_str(&changes.deletes(rows).map_err(|e| e.to_string())?);
		}
	}
	let body = format!("{deletes}{updates}{inserts}");
	if body.is_empty() {
		return Err(t!("There is nothing to change with what is ticked.").to_owned());
	}
	Ok(Some(format!("{}{body}{}", begin(&places.target.database), end())))
}

/// A row that differs: what it is, and each value in the source and the target.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
	found: Found,
	cells: Vec<(Option<String>, Option<String>)>,
}

/// Reads the first rows that differ, from both sides.
async fn look(work: Work, places: Places, rows: Arc<Rows>, stop: Stop) -> Result<Vec<Shown>, String> {
	let first = rows.first(FIRST);
	let readers = Readers::open(work, &places).await?;
	let width = rows.pair.right.columns.len();
	let mut sides = Vec::new();
	let mut failed = None;
	for (reader, is_left) in [(&readers.source, true), (&readers.target, false)] {
		let without = if is_left { Found::OnlyRight } else { Found::OnlyLeft };
		let keys: Vec<&str> = first
			.iter()
			.filter(|(f, _)| *f != without)
			.map(|(_, k)| k.as_str())
			.collect();
		let got = Rc::new(RefCell::new(HashMap::<String, Vec<String>>::new()));
		if !keys.is_empty() {
			let on = {
				let (got, rows) = (got.clone(), rows.clone());
				move |batch: &RowBatch| {
					for row in 0..batch.len() {
						let cells = (0..width).map(|at| cell_text(batch.cell(row, at))).collect();
						got.borrow_mut().insert(rows.key(batch, row), cells);
					}
				}
			};
			let ran = match rows.select(is_left, &keys) {
				Ok(sql) => each(reader, &sql, &stop, on).await,
				Err(e) => Err(e.to_string()),
			};
			if let Err(why) = ran {
				failed = Some(why);
				break;
			}
		}
		sides.push(got.take());
	}
	readers.close().await;
	if let Some(why) = failed {
		return Err(why);
	}
	let cell = |side: usize, key: &str, at: usize| sides[side].get(key).and_then(|c| c.get(at)).cloned();
	let shown = first.iter().map(|(found, key)| Shown {
		found: *found,
		cells: (0..width).map(|at| (cell(0, key, at), cell(1, key, at))).collect(),
	});
	Ok(shown.collect())
}

/// The rows of one table that show.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Looked {
	at: usize,
	names: Vec<String>,
	rows: Option<Result<Vec<Shown>, String>>,
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(super) fn RowsOf(work: Work, places: Memo<Option<Places>>) -> impl IntoView {
	let tables = RwSignal::new(None::<Result<Vec<Common>, String>>);
	let ticked = RwSignal::new(BTreeSet::<usize>::new());
	let outcomes = RwSignal::new(BTreeMap::<usize, Outcome>::new());
	let looked = RwSignal::new(None::<Looked>);
	let filter = RwSignal::new(String::new());
	let sort = RwSignal::new(None::<Sort>);
	let does = RwSignal::new(Does {
		insert: true,
		update: true,
		delete: false,
	});

	Effect::new(move |_| {
		let both = places.get();
		tables.set(None);
		ticked.set(BTreeSet::new());
		outcomes.set(BTreeMap::new());
		looked.set(None);
		work.said.set(None);
		work.notes.set(Notes::default());
		let Some(both) = both else { return };
		spawn_local(async move {
			let (from, to) = (&both.source, &both.target);
			let read = async {
				let source = outline(work.api, from.connection, from.database.clone()).await?;
				let target = outline(work.api, to.connection, to.database.clone()).await?;
				Ok::<_, String>(common(&source, &target))
			};
			let read = read.await;
			if places.try_get_untracked().flatten().as_ref() != Some(&both) {
				return;
			}
			if let Ok(list) = &read {
				ticked.set((0..list.len()).collect());
			}
			tables.set(Some(read));
		});
	});

	let matching = Memo::new(move |_| {
		let needle = filter.with(|f| f.trim().to_lowercase());
		tables.with(|t| {
			let Some(Ok(all)) = t else { return Vec::new() };
			let all = all.iter().cloned().enumerate();
			let mut list: Vec<(usize, Common)> = all.filter(|(_, t)| t.label.to_lowercase().contains(&needle)).collect();
			#[allow(clippy::cast_precision_loss, reason = "only sorts")]
			let number = |n: Option<u64>| n.map_or(SortKey::Missing, |n| SortKey::Number(n as f64));
			sort_rows(&mut list, sort.get(), |(at, t), column| match column {
				1 => SortKey::text(&t.label),
				2 => number(t.rows.0),
				3 => number(t.rows.1),
				_ => SortKey::text(&outcomes.with(|o| o.get(at).map(Outcome::text).unwrap_or_default())),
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
		let (Some(both), Some(Ok(all))) = (places.get_untracked(), tables.get_untracked()) else {
			return;
		};
		let chosen: Vec<(usize, Common)> = ticked.with_untracked(|t| {
			let all = all.into_iter().enumerate();
			all.filter(|(i, _)| t.contains(i)).collect()
		});
		outcomes.set(BTreeMap::new());
		looked.set(None);
		let total = chosen
			.iter()
			.map(|(_, t)| t.rows.0.unwrap_or(0) + t.rows.1.unwrap_or(0))
			.sum::<u64>();
		let stop = work.start(t!("Reading rows"));
		spawn_local(async move {
			let run = async {
				let readers = Readers::open(work, &both).await?;
				let read = Rc::new(Cell::new(0_u64));
				for (at, table) in &chosen {
					if stop.is_stopped() {
						break;
					}
					let what = t!("Reading rows of {0}", 0 = table.label);
					let step = {
						let read = read.clone();
						move |n: u64| {
							read.set(read.get() + n);
							work.step(&what, read.get(), total.max(read.get()));
						}
					};
					step(0);
					let outcome = match one(work, &both, &readers, table, &stop, step).await {
						Ok(rows) => Outcome::Compared(Arc::new(rows)),
						Err(why) => Outcome::Not(why),
					};
					if stop.is_stopped() {
						break;
					}
					if outcomes.try_update(|o| o.insert(*at, outcome)).is_none() {
						break;
					}
				}
				readers.close().await;
				Ok::<_, String>(())
			};
			let said = match run.await {
				Ok(()) if stop.is_stopped() => Some(Err(t!("Stopped.").to_owned())),
				Ok(()) => {
					let differ = outcomes.try_with_untracked(|o| o.values().filter(|o| o.differs()).count());
					let Some(differ) = differ else { return };
					Some(Ok(t!(
						"Tables compared: {0}, with different rows: {1}.",
						0 = thousands(chosen.len() as u64),
						1 = thousands(differ as u64)
					)))
				}
				Err(why) => Some(Err(why)),
			};
			work.end(said);
		});
	};
	// The compared tables that are ticked and differ.
	let changed = move || {
		outcomes.with(|o| {
			ticked.with(|t| {
				let all = o.iter().filter(|(i, _)| t.contains(i));
				all
					.filter_map(|(_, o)| match o {
						Outcome::Compared(rows) if !rows.are_same() => Some(rows.clone()),
						_ => None,
					})
					.collect::<Vec<_>>()
			})
		})
	};
	let script = move |_| {
		let Some(both) = places.get_untracked() else { return };
		let tables = untrack(changed);
		let stop = work.start(t!("Writing the script"));
		let skipped: Vec<(String, String)> = tables
			.iter()
			.filter(|r| !r.pair.skipped.is_empty())
			.map(|r| {
				let name = format!("{}.{}", r.pair.right.schema, r.pair.right.name);
				(
					name,
					t!("columns that aren't compared: {0}", 0 = r.pair.skipped.join(", ")),
				)
			})
			.collect();
		let does = does.get_untracked();
		spawn_local(async move {
			let said = match write(work, &both, tables, does, &stop).await {
				Ok(Some(text)) => work.hand_over(&both.target, text).await,
				Ok(None) => Err(t!("Stopped: nothing was written.").to_owned()),
				Err(why) => Err(why),
			};
			if work.end(Some(said)) {
				work.notes.set(Notes {
					left_out: skipped,
					..Notes::default()
				});
			}
		});
	};
	let show = move |at: usize| {
		if looked.with_untracked(|l| l.as_ref().is_some_and(|l| l.at == at)) {
			looked.set(None);
			return;
		}
		let (Some(both), Some(Outcome::Compared(rows))) =
			(places.get_untracked(), outcomes.with_untracked(|o| o.get(&at).cloned()))
		else {
			return;
		};
		looked.set(Some(Looked {
			at,
			names: rows.pair.right.columns.iter().map(|c| c.name.clone()).collect(),
			rows: None,
		}));
		let stop = Stop::default();
		work.stop.set_value(stop.clone());
		spawn_local(async move {
			let read = look(work, both, rows, stop).await;
			let _ = looked.try_update(|l| {
				if let Some(l) = l.as_mut().filter(|l| l.at == at) {
					l.rows = Some(read);
				}
			});
		});
	};

	let row = move |(at, t): (usize, Common)| {
		let label = t.label.clone();
		view! {
			<tr class:selected=move || looked.with(|l| l.as_ref().is_some_and(|l| l.at == at))>
				<td>
					<input
						type="checkbox"
						aria-label=t!("Compare {0}", 0 = t.label)
						prop:checked=move || ticked.with(|t| t.contains(&at))
						on:change=move |ev| set_all(vec![at], event_target_checked(&ev))
					/>
				</td>
				<th scope="row">
					<bdi dir="ltr">{t.label.clone()}</bdi>
				</th>
				<td class="num">{t.rows.0.map(thousands)}</td>
				<td class="num">{t.rows.1.map(thousands)}</td>
				<td class="reason">{move || outcomes.with(|o| o.get(&at).map(Outcome::text))}</td>
				<td>
					{move || {
						let label = label.clone();
						outcomes
							.with(|o| o.get(&at).is_some_and(Outcome::differs))
							.then(|| {
								view! {
									<button
										class="link"
										type="button"
										aria-label=t!("Show the rows of {0}", 0 = label)
										aria-expanded=move || { looked.with(|l| l.as_ref().is_some_and(|l| l.at == at)).to_string() }
										on:click=move |_| show(at)
									>
										{t!("Rows")}
									</button>
								}
							})
					}}
				</td>
			</tr>
		}
	};
	let list = move || {
		if places.with(Option::is_none) {
			return None;
		}
		Some(
			match tables.with(|t| t.as_ref().map(|t| t.as_ref().map(Vec::len).map_err(Clone::clone))) {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => view! {
					<p class="auth-error" role="alert">
						{e}
					</p>
				}
				.into_any(),
				Some(Ok(0)) => view! { <p class="empty">{t!("The two databases have no table in common.")}</p> }.into_any(),
				Some(Ok(count)) => view! {
					<fieldset class="card" disabled=move || work.is_busy()>
						<legend>{t!("Tables")}</legend>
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
							<span class="hint">{move || t!("{0} of {1} ticked", 0 = ticked.with(BTreeSet::len), 1 = count)}</span>
						</div>
						<div class="grant-scroll">
							<table class="details-table static-rows">
								<caption class="visually-hidden">{t!("Tables")}</caption>
								<thead>
									<SortHead columns=COLUMNS.to_vec() sort=sort />
								</thead>
								<tbody>
									<For
										each=move || matching.with(|m| m.iter().take(SHOWN).cloned().collect::<Vec<_>>())
										key=|(i, _)| *i
										children=row
									/>
								</tbody>
							</table>
						</div>
						<Show when=move || matching.with(|m| m.len() > SHOWN)>
							<p class="hint">{t!("The first {0} show: filter for the others.", 0 = SHOWN)}</p>
						</Show>
					</fieldset>
				}
				.into_any(),
			},
		)
	};
	let tick = move |label: &'static str, get: fn(&Does) -> bool, set: fn(&mut Does, bool)| {
		view! {
			<label class="check">
				<input
					type="checkbox"
					prop:checked=move || does.with(get)
					on:change=move |ev| does.update(|d| set(d, event_target_checked(&ev)))
				/>
				{label}
			</label>
		}
	};
	let has = Memo::new(move |_| !changed().is_empty());
	view! {
		{list}
		{move || looked.get().map(rows_view)}
		<Show when=move || has.get()>
			<fieldset class="card" disabled=move || work.is_busy()>
				<legend>{t!("Script")}</legend>
				<div class="checks">
					{tick(t!("Insert rows only the source has"), |d| d.insert, |d, on| d.insert = on)}
					{tick(t!("Update rows that differ"), |d| d.update, |d, on| d.update = on)}
					{tick(t!("Delete rows only the target has"), |d| d.delete, |d, on| d.delete = on)}
				</div>
				<p class="hint">{t!("It runs in one transaction: all of it happens, or nothing.")}</p>
			</fieldset>
		</Show>
		{work.notes_view()}
		{work
			.footer(move || {
				view! {
					<button class:primary=move || !has.get() disabled=move || ticked.with(BTreeSet::is_empty) on:click=start>
						{icon("columns-2")}
						{t!("Compare")}
					</button>
					<Show when=move || has.get()>
						<button class="primary" disabled=move || does.with(|d| !(d.insert || d.update || d.delete)) on:click=script>
							{icon("file-code")}
							{t!("Script")}
						</button>
					</Show>
				}
					.into_any()
			})}
	}
}

/// Rows that differ, each value as it is in the source and, where it differs, in the target.
fn rows_view(l: Looked) -> AnyView {
	let rows = match l.rows {
		None => return view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
		Some(Err(e)) => {
			return view! {
				<p class="auth-error" role="alert">
					{e}
				</p>
			}
			.into_any();
		}
		Some(Ok(rows)) => rows,
	};
	let more = rows.len() == FIRST;
	let cell = |found: Found, (source, target): (Option<String>, Option<String>)| match found {
		Found::OnlyLeft => view! { <td>{source.map(|s| view! { <ins>{s}</ins> })}</td> }.into_any(),
		Found::OnlyRight => view! { <td>{target.map(|t| view! { <del>{t}</del> })}</td> }.into_any(),
		_ if source == target => view! { <td>{source}</td> }.into_any(),
		_ => view! {
			<td class="is-changed">
				{target.map(|t| view! { <del>{t}</del> })} " " {source.map(|s| view! { <ins>{s}</ins> })}
			</td>
		}
		.into_any(),
	};
	let lines = rows
		.into_iter()
		.map(|r| {
			let cells = r.cells.into_iter().map(|c| cell(r.found, c)).collect_view();
			view! {
				<tr>
					<th scope="row">{found_text(r.found)}</th>
					{cells}
				</tr>
			}
		})
		.collect_view();
	let names = l
		.names
		.into_iter()
		.map(|n| view! { <th scope="col">{n}</th> })
		.collect_view();
	view! {
		<section class="card" aria-label=t!("Rows that differ")>
			<h3>{t!("Rows that differ")}</h3>
			<div class="grant-scroll compare-rows" tabindex="0" role="region" aria-label=t!("Rows that differ")>
				<table class="details-table static-rows">
					<thead>
						<tr>
							<th scope="col">{t!("Difference")}</th>
							{names}
						</tr>
					</thead>
					<tbody>{lines}</tbody>
				</table>
			</div>
			<p class="hint">
				{t!("Struck through: the value in the target. Underlined: the value in the source.")}
				{more.then(|| format!(" {}", t!("Only the first {0} rows show.", 0 = FIRST)))}
			</p>
		</section>
	}
	.into_any()
}
