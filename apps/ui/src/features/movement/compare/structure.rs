//! The structure of two databases: a list of what differs, the two definitions beside each other, and the script.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::outline::{Part, PartKind};
use ssmw_scripting::compare::{Compared, Found, Ignore, Side, compare, lines, sync, texts};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, known, sort_rows};

use super::super::kinds_label;
use super::super::reader::{Stop, outline, parts};
use super::{Notes, Place, Places, Work};
use crate::features::query::results::thousands;

const COLUMNS: [HeadColumn; 4] = [
	HeadColumn::hidden(n!("Into the script")),
	HeadColumn::text(n!("Name")),
	HeadColumn::text(n!("Kind")),
	HeadColumn::text(n!("Difference")),
];

/// Rows of the list shown at once: the filter finds the rest.
const SHOWN: usize = 500;
/// Lines of the two definitions.
const LINES: usize = 5_000;

/// Names one line of the list, whatever is ignored.
type Key = (PartKind, String);

fn key(c: &Compared) -> Key {
	(c.kind, c.label.clone())
}

pub(super) fn found_text(found: Found) -> &'static str {
	match found {
		Found::Different => t!("Different"),
		Found::OnlyLeft => t!("Only in the source"),
		Found::OnlyRight => t!("Only in the target"),
		Found::Unknown => t!("Can't be compared"),
		Found::Same => t!("The same"),
	}
}

/// Everything about a database. `None`: stopped.
async fn read(work: Work, place: &Place, stop: &Stop) -> Result<Option<Side>, String> {
	let what = t!("Reading {0}", 0 = place.label);
	work.step(&what, 0, 0);
	let outline = outline(work.api, place.connection, place.database.clone()).await?;
	let list: Vec<(usize, Part)> = outline.parts.iter().cloned().enumerate().collect();
	let mut side = Side {
		outline,
		..Side::default()
	};
	let done = Cell::new(0_u64);
	let finished = parts(
		work.api,
		place.connection,
		&place.database,
		&list,
		stop,
		|index, fetched| {
			side.parts.insert(index, fetched);
			done.set(done.get() + 1);
			work.step(&what, done.get(), list.len() as u64);
		},
	)
	.await;
	Ok(finished.then_some(side))
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(super) fn Structure(work: Work, places: Memo<Option<Places>>) -> impl IntoView {
	let ignore = RwSignal::new(Ignore::default());
	let sides = RwSignal::new(None::<Arc<(Side, Side)>>);
	let ticked = RwSignal::new(BTreeSet::<Key>::new());
	let shown = RwSignal::new(None::<Key>);
	let filter = RwSignal::new(String::new());
	let with_same = RwSignal::new(false);
	let sort = RwSignal::new(None::<Sort>);

	let found = Memo::new(move |_| {
		let ignore = ignore.get();
		sides.with(|s| s.as_ref().map(|s| compare(&s.0, &s.1, ignore)))
	});
	Effect::new(move |_| {
		// Nothing is lost by itself, and a user needs a login that the other server may not have.
		let wanted =
			|c: &&Compared| c.found == Found::Different || (c.found == Found::OnlyLeft && c.kind != PartKind::User);
		let all = found.with(|f| f.iter().flatten().filter(wanted).map(key).collect());
		ticked.set(all);
	});
	Effect::new(move |_| {
		places.track();
		sides.set(None);
		shown.set(None);
		work.said.set(None);
		work.notes.set(Notes::default());
	});

	let matching = Memo::new(move |_| {
		let needle = filter.with(|f| f.trim().to_lowercase());
		let with_same = with_same.get();
		found.with(|f| {
			let all = f.iter().flatten();
			let mut list: Vec<Compared> = all
				.filter(|c| (with_same || c.found != Found::Same) && c.label.to_lowercase().contains(&needle))
				.cloned()
				.collect();
			sort_rows(&mut list, sort.get(), |c, column| match column {
				1 => SortKey::text(&c.label),
				2 => SortKey::text(kinds_label(c.kind)),
				_ => SortKey::text(found_text(c.found)),
			});
			list
		})
	});
	let can_tick = |c: &Compared| matches!(c.found, Found::Different | Found::OnlyLeft | Found::OnlyRight);
	let set_all = move |of: Vec<Key>, on: bool| {
		ticked.update(|t| {
			for k in of {
				if on {
					t.insert(k);
				} else {
					t.remove(&k);
				}
			}
		});
	};

	let start = move |_| {
		let Some(both) = places.get_untracked() else { return };
		sides.set(None);
		shown.set(None);
		let stop = work.start(t!("Reading objects"));
		spawn_local(async move {
			let read = async {
				let Some(source) = read(work, &both.source, &stop).await? else {
					return Ok(None);
				};
				let target = read(work, &both.target, &stop).await?;
				Ok::<_, String>(target.map(|target| (source, target)))
			};
			let said = match read.await {
				Ok(Some(both)) => {
					let cut = both.0.outline.truncated || both.1.outline.truncated;
					if sides.try_set(Some(Arc::new(both))).is_some() {
						return;
					}
					cut.then(|| Err(t!("A database has more objects than one page takes: the last ones are missing.").to_owned()))
				}
				Ok(None) => Some(Err(t!("Stopped.").to_owned())),
				Err(why) => Some(Err(why)),
			};
			work.end(said);
		});
	};
	let script = move |_| {
		let (Some(both), Some(places)) = (sides.get_untracked(), places.get_untracked()) else {
			return;
		};
		let chosen: Vec<Compared> = found.with_untracked(|f| {
			let all = f.iter().flatten();
			all
				.filter(|c| ticked.with_untracked(|t| t.contains(&key(c))))
				.cloned()
				.collect()
		});
		let made = sync(&both.0, &both.1, &chosen, ignore.get_untracked());
		work.start(t!("Writing the script"));
		work.notes.set(Notes {
			left_out: made.left_out,
			warnings: made.warnings,
		});
		spawn_local(async move {
			let said = work.hand_over(&places.target, made.script).await;
			work.end(Some(said));
		});
	};

	let tick = move |label: &'static str, get: fn(&Ignore) -> bool, set: fn(&mut Ignore, bool)| {
		view! {
			<label class="check">
				<input
					type="checkbox"
					prop:checked=move || ignore.with(get)
					on:change=move |ev| ignore.update(|i| set(i, event_target_checked(&ev)))
				/>
				{label}
			</label>
		}
	};
	let row = move |c: Compared| {
		let (this, that, name) = (key(&c), key(&c), c.label.clone());
		let current = key(&c);
		let current = Memo::new(move |_| shown.with(|s| s.as_ref() == Some(&current)));
		view! {
			<tr class:selected=current>
				<td>
					{can_tick(&c)
						.then(|| {
							view! {
								<input
									type="checkbox"
									aria-label=t!("{0} into the script", 0 = name)
									prop:checked=move || ticked.with(|t| t.contains(&this))
									on:change=move |ev| set_all(vec![that.clone()], event_target_checked(&ev))
								/>
							}
						})}
				</td>
				<th scope="row">
					<button
						class="link"
						type="button"
						aria-expanded=move || current.get().to_string()
						on:click={
							let of = key(&c);
							move |_| shown.update(|s| *s = (s.as_ref() != Some(&of)).then(|| of.clone()))
						}
					>
						<bdi dir="ltr">{c.label.clone()}</bdi>
					</button>
				</th>
				<td>{kinds_label(c.kind)}</td>
				<td class="reason">
					{found_text(c.found)} {c.why.as_ref().map(|why| view! { <span class="hint">": " {known(why)}</span> })}
				</td>
			</tr>
		}
	};
	let list = move || {
		let (total, differ) = found.with(|f| {
			let f = f.as_ref()?;
			Some((f.len(), f.iter().filter(|c| c.found != Found::Same).count()))
		})?;
		Some(view! {
			<fieldset class="card" disabled=move || work.is_busy()>
				<legend>{t!("Differences")}</legend>
				<div class="list-tools">
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || {
								matching
									.with(|m| {
										let mut all = m.iter().filter(|c| can_tick(c)).peekable();
										all.peek().is_some() && ticked.with(|t| all.all(|c| t.contains(&key(c))))
									})
							}
							on:change=move |ev| {
								let of = matching.with_untracked(|m| m.iter().filter(|c| can_tick(c)).map(key).collect());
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
					<label class="check">
						<input type="checkbox" bind:checked=with_same />
						{t!("Also what is the same")}
					</label>
					<span class="hint">
						{t!("{0} of {1} objects differ", 0 = thousands(differ as u64), 1 = thousands(total as u64))}
					</span>
				</div>
				<Show
					when=move || !matching.with(Vec::is_empty)
					fallback=move || {
						view! {
							<p class="empty">
								{if differ == 0 { t!("The two databases are the same.") } else { t!("Nothing matches.") }}
							</p>
						}
					}
				>
					<div class="grant-scroll">
						<table class="details-table static-rows">
							<caption class="visually-hidden">{t!("Differences")}</caption>
							<thead>
								<SortHead columns=COLUMNS.to_vec() sort=sort />
							</thead>
							<tbody>
								<For
									each=move || matching.with(|m| m.iter().take(SHOWN).cloned().collect::<Vec<_>>())
									key=|c| (c.kind, c.label.clone(), c.found)
									children=row
								/>
							</tbody>
						</table>
					</div>
				</Show>
				<Show when=move || matching.with(|m| m.len() > SHOWN)>
					<p class="hint">{t!("The first {0} show: filter for the others.", 0 = SHOWN)}</p>
				</Show>
			</fieldset>
		})
	};
	let beside = move || {
		let this = shown.get()?;
		let c = found.with(|f| f.iter().flatten().find(|c| key(c) == this).cloned())?;
		let (left, right) = sides.with_untracked(|s| s.as_ref().map(|s| texts(&s.0, &s.1, &c, ignore.get_untracked())))?;
		Some(definitions(&c.label, &places.get_untracked()?, &left, &right))
	};
	view! {
		<fieldset class="card" disabled=move || work.is_busy()>
			<legend>{t!("Ignore")}</legend>
			<div class="checks">
				{tick(t!("Spaces and comments in code"), |i| i.spaces, |i, on| i.spaces = on)}
				{tick(t!("Names of keys and constraints"), |i| i.names, |i, on| i.names = on)}
				{tick(t!("Collations"), |i| i.collations, |i, on| i.collations = on)}
				{tick(t!("Filegroups and partitions"), |i| i.storage, |i, on| i.storage = on)}
				{tick(t!("Order of columns"), |i| i.column_order, |i, on| i.column_order = on)}
			</div>
		</fieldset>
		{list}
		{beside}
		{work.notes_view()}
		{work
			.footer(move || {
				let has = found.with(Option::is_some);
				view! {
					<button class:primary=!has disabled=move || places.with(Option::is_none) on:click=start>
						{icon("columns-2")}
						{t!("Compare")}
					</button>
					<Show when=move || has>
						<button class="primary" disabled=move || ticked.with(BTreeSet::is_empty) on:click=script>
							{icon("file-code")}
							{t!("Script")}
						</button>
					</Show>
				}
					.into_any()
			})}
	}
}

/// The two definitions, line by line.
fn definitions(name: &str, places: &Places, left: &str, right: &str) -> AnyView {
	let pairs = lines(left, right);
	let more = pairs.len() > LINES;
	let rows = pairs
		.into_iter()
		.take(LINES)
		.map(|(a, b)| {
			if a == b {
				let (a, b) = (a.unwrap_or_default().to_owned(), b.unwrap_or_default().to_owned());
				return view! {
					<tr>
						<td>{a}</td>
						<td>{b}</td>
					</tr>
				}
				.into_any();
			}
			let (a, b) = (a.map(str::to_owned), b.map(str::to_owned));
			view! {
				<tr class="is-changed">
					<td>{a.map(|a| view! { <ins>{a}</ins> })}</td>
					<td>{b.map(|b| view! { <del>{b}</del> })}</td>
				</tr>
			}
			.into_any()
		})
		.collect_view();
	let title = t!("Definitions of {0}", 0 = name);
	view! {
		<section class="card" aria-label=name.to_owned()>
			<h3>{title.clone()}</h3>
			<div class="grant-scroll compare-text" tabindex="0" role="region" aria-label=title dir="ltr">
				<table>
					<thead>
						<tr>
							<th scope="col">
								<bdi>{t!("Source")} ": " {places.source.label.clone()}</bdi>
							</th>
							<th scope="col">
								<bdi>{t!("Target")} ": " {places.target.label.clone()}</bdi>
							</th>
						</tr>
					</thead>
					<tbody>{rows}</tbody>
				</table>
			</div>
			{more.then(|| view! { <p class="hint">{t!("Only the first {0} lines show.", 0 = LINES)}</p> })}
		</section>
	}
	.into_any()
}
