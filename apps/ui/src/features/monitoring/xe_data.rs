//! Watch Live Data (SSMS: an Extended Events session's live viewer): the events a session keeps in its event files or
//! ring buffer, oldest first, read again every few seconds while live; pick one to see all its fields. Each event
//! gets a number when it arrives, so rows, the picked one and keyboard focus stay put as more come and old ones go.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::xevents::{XeCursor, XeEventBatch, XeEventRow, XeRead};
use ssmw_protocol::{ConnectionId, DiagnosticsCall, Reply};
use ssmw_ui_kit::icon;

use crate::connection::use_link;
use crate::documents::use_documents;

/// Events kept on the page (the oldest go first).
const KEPT: usize = 5000;
/// Rows drawn (the newest).
const SHOWN: usize = 500;
/// Columns besides time and event.
const COLUMNS: usize = 6;
/// A cell's text in the table, at most.
const CELL: usize = 160;
/// File reads in one go before the page draws and waits for the next tick.
const READS: usize = 5;
/// Fields worth a column first, when the events have them.
const PREFERRED: [&str; 14] = [
	"statement",
	"sql_text",
	"batch_text",
	"duration",
	"cpu_time",
	"logical_reads",
	"error_number",
	"severity",
	"message",
	"database_name",
	"username",
	"client_app_name",
	"object_name",
	"wait_type",
];

/// `2026-12-25T14:23:23.099Z` → `2026-12-25 14:23:23.099`.
fn when(timestamp: &str) -> String {
	timestamp.replace('T', " ").trim_end_matches('Z').to_owned()
}

fn cut(text: &str) -> String {
	let first = text.lines().next().unwrap_or_default();
	if first.chars().count() > CELL || first.len() < text.len() {
		format!("{}…", first.chars().take(CELL).collect::<String>())
	} else {
		first.to_owned()
	}
}

/// The columns: the preferred fields the events have, then the others in the order they first come, at most
/// `COLUMNS`.
fn columns(events: &[(u64, XeEventRow)]) -> Vec<String> {
	let mut seen: Vec<&str> = Vec::new();
	for (_, e) in events {
		for (name, _) in &e.fields {
			if !seen.contains(&name.as_str()) {
				seen.push(name);
			}
		}
	}
	let mut out: Vec<String> = PREFERRED
		.iter()
		.filter(|p| seen.contains(p))
		.map(|p| (*p).to_owned())
		.collect();
	for name in seen {
		if out.len() >= COLUMNS {
			break;
		}
		if !out.iter().any(|o| o == name) {
			out.push(name.to_owned());
		}
	}
	out.truncate(COLUMNS);
	out
}

/// The events of a ring buffer read that came after `last` (all of them when it rotated past it).
fn after_last(batch: Vec<XeEventRow>, last: Option<&XeEventRow>) -> Vec<XeEventRow> {
	match last.and_then(|l| batch.iter().rposition(|e| e == l)) {
		Some(at) => batch.into_iter().skip(at + 1).collect(),
		None => batch,
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page")]
pub(crate) fn XeDataView(doc: u32, connection: ConnectionId, name: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let session = StoredValue::new(name);
	// Read from the event files (else the ring buffer).
	let from_file = RwSignal::new(true);
	// Where the files were read up to; the last ring buffer event seen.
	let after = StoredValue::new(XeCursor::default());
	// The files rolled over past where the read was: some events were never shown.
	let gap = RwSignal::new(false);
	let last_ring = StoredValue::new(None::<XeEventRow>);
	let events = RwSignal::new(Vec::<(u64, XeEventRow)>::new());
	let next_id = StoredValue::new(0_u64);
	let error = RwSignal::new(None::<String>);
	let running = RwSignal::new(None::<bool>);
	// The targets it has: (event file, ring buffer).
	let targets = RwSignal::new((false, false));
	let live = RwSignal::new(true);
	let reading = RwSignal::new(false);
	// Bumped by a change of target: a read still going for the old one drops what it brings.
	let generation = StoredValue::new(0_u64);
	let filter = RwSignal::new(String::new());
	let picked = RwSignal::new(None::<u64>);
	let table = NodeRef::<leptos::html::Div>::new();
	let at_bottom = StoredValue::new(true);
	let take = move |batch: Vec<XeEventRow>| {
		if batch.is_empty() {
			return true;
		}
		let first = next_id.get_value();
		next_id.set_value(first + batch.len() as u64);
		events
			.try_update(|list| {
				list.extend((first..).zip(batch));
				let extra = list.len().saturating_sub(KEPT);
				list.drain(..extra);
			})
			.is_some()
	};
	let read = move || {
		if reading.get_untracked() {
			return;
		}
		reading.set(true);
		let mine = generation.get_value();
		let name = session.get_value();
		spawn_local(async move {
			for _ in 0..READS {
				let what = if from_file.get_untracked() {
					XeRead::EventFile {
						after: after.get_value(),
					}
				} else {
					XeRead::RingBuffer
				};
				let reply = api
					.call(DiagnosticsCall::XeRead {
						connection,
						name: name.clone(),
						read: what.clone(),
					})
					.await
					.map(|r| match r {
						Reply::XeEvents(p) => p.open().map_err(|_| ()),
						_ => Err(()),
					});
				if generation.try_get_value() != Some(mine) {
					break;
				}
				let batch: XeEventBatch = match reply {
					Ok(Ok(b)) => b,
					failed => {
						let message = match failed {
							Err(e) => e.message,
							_ => t!("unexpected reply").to_owned(),
						};
						if error.try_get_untracked().flatten().as_deref() != Some(message.as_str()) {
							let _ = error.try_set(Some(message));
						}
						break;
					}
				};
				if error.try_get_untracked().flatten().is_some() {
					let _ = error.try_set(None);
				}
				let _ = running.try_set(Some(batch.running));
				let _ = targets.try_set((batch.has_file, batch.has_ring));
				let file = matches!(what, XeRead::EventFile { .. });
				// No event file: its ring buffer instead.
				if file && !batch.has_file && batch.has_ring {
					let _ = from_file.try_set(false);
					continue;
				}
				if file {
					after.set_value(batch.after.clone());
					if batch.restarted {
						let _ = gap.try_set(true);
					}
					if !take(batch.events) || !batch.more || docs.active.get_untracked() != doc {
						break;
					}
				} else {
					// A stopped session's ring buffer is empty: the events seen stay.
					if batch.running {
						let new = after_last(batch.events, last_ring.get_value().as_ref());
						if let Some(l) = new.last() {
							last_ring.set_value(Some(l.clone()));
						}
						take(new);
					}
					break;
				}
			}
			// A read for an older target leaves the flag to the one that replaced it.
			if generation.try_get_value() == Some(mine) {
				let _ = reading.try_set(false);
			}
		});
	};
	read();
	let switch = move |file: bool| {
		generation.set_value(generation.get_value() + 1);
		reading.set(false);
		from_file.set(file);
		after.set_value(XeCursor::default());
		gap.set(false);
		last_ring.set_value(None);
		events.set(Vec::new());
		picked.set(None);
		read();
	};
	// F5, and coming back to this tab, read at once.
	Effect::new(move |seen: Option<(u32, bool)>| {
		let now = (docs.refresh.get(), docs.active.get() == doc);
		if let Some((n, was_active)) = seen
			&& now.1
			&& (now.0 != n || !was_active)
		{
			read();
		}
		now
	});
	// Every 3 s while live and in front (every 15 s while the session is stopped, to notice it start).
	let ticks = StoredValue::new(0_u32);
	if let Ok(handle) = set_interval_with_handle(
		move || {
			if !live.get_untracked() || docs.active.get_untracked() != doc {
				return;
			}
			let n = ticks.get_value() + 1;
			ticks.set_value(n);
			let every = if running.get_untracked() == Some(false) { 15 } else { 3 };
			if n.is_multiple_of(every) {
				read();
			}
		},
		std::time::Duration::from_secs(1),
	) {
		on_cleanup(move || handle.clear());
	}
	// The events that pass the filter: how many, and the ids of the newest `SHOWN`.
	let shown = Memo::new(move |_| {
		let wanted = filter.get().trim().to_lowercase();
		events.with(|list| {
			let all: Vec<u64> = list
				.iter()
				.filter(|(_, e)| {
					wanted.is_empty()
						|| e.name.to_lowercase().contains(&wanted)
						|| e.fields.iter().any(|(_, v)| v.to_lowercase().contains(&wanted))
				})
				.map(|(id, _)| *id)
				.collect();
			let skip = all.len().saturating_sub(SHOWN);
			(all.len(), all[skip..].to_vec())
		})
	});
	let heads = Memo::new(move |_| events.with(|list| columns(list)));
	let event = move |id: u64| events.with_untracked(|list| list.iter().find(|(i, _)| *i == id).map(|(_, e)| e.clone()));
	// New rows keep the newest in sight while the table was scrolled to its end.
	Effect::new(move |_| {
		shown.track();
		if at_bottom.get_value() {
			request_animation_frame(move || {
				if let Some(el) = table.try_get_untracked().flatten() {
					el.set_scroll_top(el.scroll_height());
				}
			});
		}
	});
	let focus_row = move |id: u64| {
		picked.set(Some(id));
		request_animation_frame(move || {
			use wasm_bindgen::JsCast as _;
			if let Some(el) = document()
				.query_selector(&format!("#xe-row-{doc}-{id}"))
				.ok()
				.flatten()
				.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
			{
				let _ = el.focus();
			}
		});
	};
	// Up / Down / Home / End move the picked row.
	let move_pick = move |key: &str| {
		let ids = shown.with_untracked(|(_, ids)| ids.clone());
		let at = picked.get_untracked().and_then(|p| ids.iter().position(|i| *i == p));
		let to = match (key, at) {
			("ArrowUp", Some(a)) => a.checked_sub(1),
			("ArrowDown", Some(a)) => Some((a + 1).min(ids.len().saturating_sub(1))),
			("ArrowUp" | "ArrowDown" | "End", None) | ("End", _) => ids.len().checked_sub(1),
			("Home", _) => (!ids.is_empty()).then_some(0),
			_ => None,
		};
		if let Some(id) = to.and_then(|t| ids.get(t)) {
			focus_row(*id);
		}
	};

	view! {
		<div class="page-form xe-data" role="region" aria-label=move || t!("Live data · {0}", 0 = session.get_value())>
			<header class="page-head">
				<h2>{move || t!("Live data · {0}", 0 = session.get_value())}</h2>
				<span class="hint" aria-live="polite">
					{move || match running.get() {
						Some(true) => t!("Running").to_owned(),
						Some(false) => t!("Stopped: nothing new comes.").to_owned(),
						None => String::new(),
					}}
					{move || {
						gap
							.get()
							.then(|| format!(" {}", t!("Older files rolled over before they were read: some events are missing.")))
					}}
				</span>
			</header>
			<div class="toolbar">
				<Show when=move || targets.with(|(f, r)| *f && *r)>
					<label>
						{t!("Read from")} <select on:change=move |ev| switch(event_target_value(&ev) == "file")>
							<option value="file" prop:selected=move || from_file.get()>
								{t!("Event files")}
							</option>
							<option value="ring" prop:selected=move || !from_file.get()>
								{t!("Ring buffer")}
							</option>
						</select>
					</label>
				</Show>
				<label class="check">
					<input
						type="checkbox"
						prop:checked=move || live.get()
						on:change=move |ev| live.set(event_target_checked(&ev))
					/>
					{t!("Live (every 3 s)")}
				</label>
				<button class="flat" disabled=move || reading.get() on:click=move |_| read()>
					{icon("refresh-cw")}
					{move || if reading.get() { t!("Reading…") } else { t!("Read now") }}
				</button>
				<button
					class="flat"
					on:click=move |_| {
						events.set(Vec::new());
						picked.set(None);
					}
				>
					{icon("eraser")}
					{t!("Clear")}
				</button>
				<label>
					{t!("Filter")}
					<input type="search" prop:value=move || filter.get() on:input=move |ev| filter.set(event_target_value(&ev)) />
				</label>
				<span class="hint" aria-live="polite">
					{move || {
						shown
							.with(|(matching, rows)| {
								if rows.len() < *matching {
									t!("The newest {0} of {1} events", 0 = rows.len(), 1 = *matching)
								} else {
									t!("{0} events", 0 = *matching)
								}
							})
					}}
				</span>
			</div>
			{move || {
				error
					.get()
					.map(|e| {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
					})
			}}
			{move || {
				(running.get().is_some() && targets.with(|(f, r)| !*f && !*r))
					.then(|| view! { <p class="hint">{t!("This session has no event file or ring buffer to read.")}</p> })
			}}
			<div
				class="table-scroll xe-table"
				node_ref=table
				on:scroll=move |_| {
					if let Some(el) = table.get_untracked() {
						at_bottom.set_value(el.scroll_top() + el.client_height() >= el.scroll_height() - 24);
					}
				}
			>
				<table class="details-table" aria-label=t!("Events")>
					<thead>
						<tr>
							<th scope="col">{t!("Time (UTC)")}</th>
							<th scope="col">{t!("Event")}</th>
							{move || heads.get().into_iter().map(|h| view! { <th scope="col">{h}</th> }).collect_view()}
						</tr>
					</thead>
					<tbody>
						<For each=move || shown.with(|(_, ids)| ids.clone()) key=|id| *id let(id)>
							{
								let e = event(id).unwrap_or_default();
								let stamp = when(&e.timestamp);
								let name = e.name.clone();
								let fields = StoredValue::new(e.fields);
								let last = move || shown.with(|(_, ids)| ids.last().copied());
								view! {
									<tr
										id=format!("xe-row-{doc}-{id}")
										class:selected=move || picked.get() == Some(id)
										aria-selected=move || (picked.get() == Some(id)).to_string()
										tabindex=move || {
											let mine = picked.get().map_or_else(|| last() == Some(id), |p| p == id);
											if mine { "0" } else { "-1" }
										}
										on:click=move |_| picked.set(Some(id))
										on:keydown=move |ev| {
											let key = ev.key();
											if matches!(key.as_str(), "ArrowUp" | "ArrowDown" | "Home" | "End") {
												ev.prevent_default();
												move_pick(&key);
											} else if key == "Enter" || key == " " {
												ev.prevent_default();
												picked.set(Some(id));
											}
										}
									>
										<td>{stamp}</td>
										<td>{name}</td>
										{move || {
											heads
												.get()
												.into_iter()
												.map(|h| {
													let text = fields
														.with_value(|f| f.iter().find(|(n, _)| *n == h).map(|(_, v)| cut(v)))
														.unwrap_or_default();
													view! { <td>{text}</td> }
												})
												.collect_view()
										}}
									</tr>
								}
							}
						</For>
					</tbody>
				</table>
			</div>
			{move || {
				let id = picked.get()?;
				let e = event(id)?;
				Some(
					view! {
						<section class="card xe-details" aria-label=t!("Event details")>
							<h3>{format!("{} · {}", e.name, when(&e.timestamp))}</h3>
							<dl class="properties-list">
								{e
									.fields
									.into_iter()
									.map(|(n, v)| {
										let long = v.contains('\n') || v.chars().count() > CELL;
										view! {
											<dt>{n}</dt>
											<dd>{if long { view! { <pre>{v}</pre> }.into_any() } else { v.into_any() }}</dd>
										}
									})
									.collect_view()}
							</dl>
						</section>
					},
				)
			}}
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn row(name: &str, at: &str, fields: &[(&str, &str)]) -> XeEventRow {
		XeEventRow {
			name: name.into(),
			timestamp: at.into(),
			fields: fields.iter().map(|(n, v)| ((*n).into(), (*v).into())).collect(),
		}
	}

	#[test]
	fn a_ring_buffer_read_brings_only_what_came_after_the_last_one_seen() {
		let (a, b, c) = (row("a", "1", &[]), row("b", "2", &[]), row("c", "3", &[]));
		assert_eq!(
			after_last(vec![a.clone(), b.clone(), c.clone()], Some(&b)),
			vec![c.clone()]
		);
		assert_eq!(
			after_last(vec![c.clone()], Some(&a)),
			vec![c.clone()],
			"rotated past it"
		);
		assert_eq!(after_last(vec![a.clone(), b.clone()], None).len(), 2);
	}

	#[test]
	fn preferred_fields_come_first() {
		let e = row(
			"rpc_completed",
			"1",
			&[("cpu_time", "1"), ("x", "2"), ("statement", "s"), ("duration", "9")],
		);
		assert_eq!(columns(&[(0, e)]), vec!["statement", "duration", "cpu_time", "x"]);
		assert_eq!(cut("one\ntwo"), "one…");
	}
}
