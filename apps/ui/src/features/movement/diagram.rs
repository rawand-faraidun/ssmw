//! Database Diagram: tables with their columns, and the foreign keys between them as lines. Which tables show, and
//! where, is kept in this browser (or by the app). The picture can be saved as SVG or PNG; nothing here changes the
//! database.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use futures_channel::oneshot;
use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::diagram::Diagram;
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_ui_kit::icon;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen_futures::JsFuture;

use super::drawing::{Columns, HEAD, NAME_AT, ROW, Table, arrange, extent, path, svg, tables};
use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::query::table_export::file_name;
use crate::workspace::use_open_servers;

/// Tables that show at first, when there are more: those with the most keys.
const AT_FIRST: usize = 60;
/// Rows of the list shown at once: the filter finds the rest.
const SHOWN: usize = 300;
const ZOOMS: std::ops::RangeInclusive<f64> = 0.1..=3.0;
/// The largest side of a picture in pixels that browsers still draw.
const PICTURE: f64 = 16_000.0;

/// What is kept: which columns show, and the tables with their places.
fn to_text(d: &Diagram, on: &BTreeMap<usize, Table>, columns: Columns) -> String {
	let mut out = String::from(match columns {
		Columns::All => "all",
		Columns::Keys => "keys",
		Columns::None => "none",
	});
	for (i, t) in on {
		if let Some(table) = d.tables.get(*i) {
			let _ = write!(out, "\n{:.0} {:.0} {}", t.x, t.y, table.label().replace('\n', " "));
		}
	}
	out
}

/// Places by the number of the table.
type Places = BTreeMap<usize, (f64, f64)>;

fn from_text(d: &Diagram, text: &str) -> (Columns, Places) {
	let mut lines = text.lines();
	let columns = match lines.next() {
		Some("keys") => Columns::Keys,
		Some("none") => Columns::None,
		_ => Columns::All,
	};
	let numbers: BTreeMap<String, usize> = d.tables.iter().enumerate().map(|(i, t)| (t.label(), i)).collect();
	let places = lines.filter_map(|line| {
		let mut parts = line.splitn(3, ' ');
		let at = (parts.next()?.parse::<f64>().ok()?, parts.next()?.parse::<f64>().ok()?);
		(at.0.is_finite() && at.1.is_finite()).then_some(())?;
		Some((*numbers.get(parts.next()?)?, (at.0.max(0.0), at.1.max(0.0))))
	});
	(columns, places.collect())
}

/// The chosen tables: those with a place stay there, the others are arranged below them.
fn lay_out(d: &Diagram, chosen: &BTreeSet<usize>, columns: Columns, kept: &Places) -> BTreeMap<usize, Table> {
	let mut all = tables(d, chosen, columns);
	let mut new: BTreeMap<usize, Table> = BTreeMap::new();
	for (i, t) in &mut all {
		if let Some(at) = kept.get(i) {
			(t.x, t.y) = *at;
		} else {
			new.insert(*i, t.clone());
		}
	}
	arrange(d, &mut new);
	let below = all
		.iter()
		.filter(|(i, _)| !new.contains_key(i))
		.map(|(_, t)| t.y + t.h)
		.fold(0.0, f64::max);
	for (i, t) in new {
		all.insert(i, Table { y: t.y + below, ..t });
	}
	all
}

/// The picture as pixels, twice as fine as on the screen where that isn't too much.
async fn png(picture: &str, (w, h): (f64, f64)) -> Result<js_sys::Array, String> {
	let failed = |_| t!("This browser couldn't draw the picture: save it as SVG.").to_owned();
	let scale = (PICTURE / w.max(h)).min(2.0);
	let image = web_sys::HtmlImageElement::new().map_err(failed)?;
	let source = String::from(js_sys::encode_uri_component(picture));
	image.set_src(&format!("data:image/svg+xml;charset=utf-8,{source}"));
	JsFuture::from(image.decode()).await.map_err(failed)?;
	let canvas = document()
		.create_element("canvas")
		.map_err(failed)?
		.dyn_into::<web_sys::HtmlCanvasElement>()
		.map_err(|_| failed(wasm_bindgen::JsValue::NULL))?;
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "between 1 and 16,000"
	)]
	let pixels = |side: f64| (side * scale).clamp(1.0, PICTURE) as u32;
	canvas.set_width(pixels(w));
	canvas.set_height(pixels(h));
	let context = canvas
		.get_context("2d")
		.map_err(failed)?
		.and_then(|c| c.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())
		.ok_or_else(|| failed(wasm_bindgen::JsValue::NULL))?;
	context
		.draw_image_with_html_image_element_and_dw_and_dh(&image, 0.0, 0.0, w * scale, h * scale)
		.map_err(failed)?;
	let (tx, rx) = oneshot::channel();
	let done = Closure::once(move |blob: Option<web_sys::Blob>| {
		let _ = tx.send(blob);
	});
	canvas.to_blob(done.as_ref().unchecked_ref()).map_err(failed)?;
	let blob = rx.await.ok().flatten();
	blob
		.map(|b| js_sys::Array::of1(&b))
		.ok_or_else(|| failed(wasm_bindgen::JsValue::NULL))
}

/// What the pointer moves.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
	/// A table; where the pointer and the table began.
	Table(usize, (f64, f64), (f64, f64)),
	/// The sheet: where the pointer and the scrolling began.
	Sheet((f64, f64), (i32, i32)),
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(crate) fn DiagramPage(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let server = use_open_servers().with_untracked(|o| {
		let mine = o.iter().find(|s| s.connection == connection);
		mine.map(|s| s.server.to_string()).unwrap_or_default()
	});
	let kept_as = StoredValue::new(format!("ssmw.diagram.{server}.{database}"));
	let database = StoredValue::new(database);
	let form = RwSignal::new(None::<Result<Arc<Diagram>, String>>);
	let on = RwSignal::new(BTreeMap::<usize, Table>::new());
	let columns = RwSignal::new(Columns::All);
	let zoom = RwSignal::new(1.0_f64);
	let selected = RwSignal::new(None::<usize>);
	let list_open = RwSignal::new(true);
	let filter = RwSignal::new(String::new());
	let drag = StoredValue::new(None::<Drag>);
	let status = RwSignal::new(None::<String>);
	let sheet = NodeRef::<leptos::html::Div>::new();
	let unit = crate::settings::use_unit();
	let data = move || form.with(|f| f.as_ref()?.as_ref().ok().cloned());
	let data_now = move || form.with_untracked(|f| f.as_ref()?.as_ref().ok().cloned());

	let keep = move || {
		if let Some(d) = data_now() {
			let text = on.with_untracked(|on| to_text(&d, on, columns.get_untracked()));
			kept_as.with_value(|key| crate::platform::keep(key, &text));
		}
	};
	let set_zoom = move |to: f64, at: Option<(f64, f64)>| {
		let Some(area) = sheet.get_untracked() else { return };
		let was = zoom.get_untracked();
		let to = to.clamp(*ZOOMS.start(), *ZOOMS.end());
		// What is under the pointer (or in the middle) stays there.
		let (x, y) = at.unwrap_or_else(|| {
			(
				f64::from(area.client_width()) / 2.0,
				f64::from(area.client_height()) / 2.0,
			)
		});
		let (left, top) = (f64::from(area.scroll_left()) + x, f64::from(area.scroll_top()) + y);
		zoom.set(to);
		#[allow(clippy::cast_possible_truncation, reason = "pixels on a screen")]
		request_animation_frame(move || {
			area.set_scroll_left((left * to / was - x) as i32);
			area.set_scroll_top((top * to / was - y) as i32);
		});
	};
	let fit = move || {
		let Some(area) = sheet.get_untracked() else { return };
		let (w, h) = on.with_untracked(extent);
		let one = unit.get_untracked();
		let to = (f64::from(area.client_width()) / (w * one)).min(f64::from(area.client_height()) / (h * one));
		zoom.set(to.clamp(*ZOOMS.start(), 1.0));
	};
	let load = move || {
		form.set(None);
		status.set(None);
		spawn_local(async move {
			let call = ExplorerCall::Diagram {
				connection,
				database: database.get_value(),
			};
			let read = match api.call(call).await {
				Ok(Reply::Diagram(p)) => p.open().map(Arc::new).map_err(|_| t!("unexpected reply").to_owned()),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(d) = &read {
				let kept = kept_as.try_with_value(|key| crate::platform::recall(key)).flatten();
				let (show, places) = kept.map(|text| from_text(d, &text)).unwrap_or_default();
				let chosen = if places.is_empty() {
					d.most_connected(AT_FIRST).into_iter().collect()
				} else {
					places.keys().copied().collect()
				};
				let _ = on.try_set(lay_out(d, &chosen, show, &places));
				let _ = columns.try_set(show);
			}
			if form.try_set(Some(read)).is_none() {
				request_animation_frame(fit);
			}
		});
	};
	load();

	// Other tables or columns: what is there stays where it is.
	let choose = move |chosen: BTreeSet<usize>| {
		let Some(d) = data_now() else { return };
		let places = on.with_untracked(|on| on.iter().map(|(i, t)| (*i, (t.x, t.y))).collect());
		on.set(lay_out(&d, &chosen, columns.get_untracked(), &places));
		keep();
	};
	let chosen_now = move || on.with_untracked(|on| on.keys().copied().collect::<BTreeSet<_>>());
	let show_tables = move |of: Vec<usize>, show: bool| {
		let mut chosen = chosen_now();
		for i in of {
			if show {
				chosen.insert(i);
			} else {
				chosen.remove(&i);
			}
		}
		choose(chosen);
	};
	let arrange_all = move || {
		let Some(d) = data_now() else { return };
		on.set(lay_out(&d, &chosen_now(), columns.get_untracked(), &Places::new()));
		keep();
		request_animation_frame(fit);
	};
	let design = move |i: usize| {
		if let Some(t) = data_now().and_then(|d| d.tables.get(i).cloned()) {
			docs.open_table_design(connection, database.get_value(), t.schema, Some(t.name));
		}
	};
	let shift = move |i: usize, x: f64, y: f64| {
		on.update(|on| {
			if let Some(t) = on.get_mut(&i) {
				(t.x, t.y) = ((t.x + x).max(0.0), (t.y + y).max(0.0));
			}
		});
	};

	let down = move |ev: leptos::ev::PointerEvent, table: Option<usize>| {
		if ev.button() != 0 {
			return;
		}
		let at = (f64::from(ev.client_x()), f64::from(ev.client_y()));
		let what = if let Some(i) = table {
			ev.stop_propagation();
			selected.set(Some(i));
			on.with_untracked(|on| on.get(&i).map(|t| Drag::Table(i, at, (t.x, t.y))))
		} else {
			// A finger scrolls by itself.
			let area = sheet.get_untracked().filter(|_| ev.pointer_type() != "touch");
			area.map(|a| Drag::Sheet(at, (a.scroll_left(), a.scroll_top())))
		};
		drag.set_value(what);
		if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
			let _ = el.set_pointer_capture(ev.pointer_id());
		}
	};
	let moved = move |ev: leptos::ev::PointerEvent| {
		let at = (f64::from(ev.client_x()), f64::from(ev.client_y()));
		match drag.get_value() {
			Some(Drag::Table(i, from, was)) => {
				ev.stop_propagation();
				let scale = zoom.get_untracked() * unit.get_untracked();
				on.update(|on| {
					if let Some(t) = on.get_mut(&i) {
						t.x = (was.0 + (at.0 - from.0) / scale).max(0.0);
						t.y = (was.1 + (at.1 - from.1) / scale).max(0.0);
					}
				});
			}
			Some(Drag::Sheet(from, was)) => {
				if let Some(area) = sheet.get_untracked() {
					#[allow(clippy::cast_possible_truncation, reason = "pixels on a screen")]
					let by = ((at.0 - from.0) as i32, (at.1 - from.1) as i32);
					area.set_scroll_left(was.0 - by.0);
					area.set_scroll_top(was.1 - by.1);
				}
			}
			None => {}
		}
	};
	let up = move |_: leptos::ev::PointerEvent| {
		if let Some(Drag::Table(i, _, was)) = drag.get_value()
			&& on.with_untracked(|on| on.get(&i).is_some_and(|t| (t.x, t.y) != was))
		{
			keep();
		}
		drag.set_value(None);
	};
	let key = move |ev: leptos::ev::KeyboardEvent, i: usize| {
		let step = if ev.shift_key() { 1.0 } else { 10.0 };
		match ev.key().as_str() {
			"ArrowLeft" => shift(i, -step, 0.0),
			"ArrowRight" => shift(i, step, 0.0),
			"ArrowUp" => shift(i, 0.0, -step),
			"ArrowDown" => shift(i, 0.0, step),
			"Enter" => {
				ev.prevent_default();
				return design(i);
			}
			"Delete" => {
				ev.prevent_default();
				return show_tables(vec![i], false);
			}
			_ => return,
		}
		ev.prevent_default();
		keep();
	};
	let wheel = move |ev: leptos::ev::WheelEvent| {
		if !(ev.ctrl_key() || ev.meta_key()) {
			return;
		}
		ev.prevent_default();
		let Some(area) = sheet.get_untracked() else { return };
		let area = area.get_bounding_client_rect();
		let at = (
			f64::from(ev.client_x()) - area.left(),
			f64::from(ev.client_y()) - area.top(),
		);
		set_zoom(zoom.get_untracked() * (-ev.delta_y() / 400.0).exp(), Some(at));
	};

	let save = move |as_png: bool| {
		let Some(d) = data_now() else { return };
		let (picture, size) = on.with_untracked(|on| (svg(&d, on), extent(on)));
		status.set(None);
		spawn_local(async move {
			let parts = if as_png {
				png(&picture, size).await
			} else {
				Ok(js_sys::Array::of1(&picture.into()))
			};
			let name = file_name(&database.get_value(), if as_png { "png" } else { "svg" });
			let saved = match parts {
				Ok(parts) => crate::platform::save(&name, &parts).await.map(|_| ()),
				Err(e) => Err(e),
			};
			let _ = status.try_set(saved.err());
		});
	};

	// One table. Its size and columns are set when it is made; its place can change.
	let table = move |(i, t): (usize, Table)| {
		let place = Memo::new(move |was: Option<&(f64, f64)>| {
			let now = on.with(|on| on.get(&i).map(|t| (t.x, t.y)));
			now.or_else(|| was.copied()).unwrap_or_default()
		});
		let label = data_now()
			.and_then(|d| d.tables.get(i).map(ssmw_domain::diagram::DiagramTable::label))
			.unwrap_or_default();
		// For screen readers, which don't look inside a button: its columns.
		let columns: Vec<String> = t
			.lines
			.iter()
			.map(|line| {
				format!("{} {} {}", line.name, line.kind, line.mark)
					.trim_end()
					.to_owned()
			})
			.collect();
		let lines = t
			.lines
			.into_iter()
			.zip(0_u32..)
			.map(|(line, row)| {
				let y = HEAD + f64::from(row) * ROW + 14.0;
				view! {
					<text class="diagram-mark" x="8" y=y>
						{line.mark}
					</text>
					<text x=NAME_AT y=y>
						{line.name}
					</text>
					<text class="diagram-type" x=t.w - 8.0 y=y text-anchor="end">
						{line.kind}
					</text>
				}
			})
			.collect_view();
		view! {
			<g
				class="diagram-table"
				class:is-active=move || selected.get() == Some(i)
				role="button"
				tabindex="0"
				aria-label=label
				aria-description=columns.join(", ")
				transform=move || {
					let (x, y) = place.get();
					format!("translate({x:.1} {y:.1})")
				}
				on:pointerdown=move |ev| down(ev, Some(i))
				on:pointermove=moved
				on:pointerup=up
				on:pointercancel=up
				on:keydown=move |ev| key(ev, i)
				on:focus=move |_| selected.set(Some(i))
				on:dblclick=move |_| design(i)
			>
				<rect class="diagram-box" width=t.w height=t.h />
				<rect class="diagram-head" width=t.w height=HEAD />
				<text class="diagram-title" x="8" y="17">
					{t.title}
				</text>
				{lines}
			</g>
		}
	};
	let line = move |at: usize| {
		let run = Memo::new(move |_| {
			let d = data()?;
			let r = d.relations.get(at)?;
			on.with(|on| Some(path(&d, r, on.get(&(r.from as usize))?, on.get(&(r.to as usize))?)))
		});
		let relation = data_now().and_then(|d| d.relations.get(at).cloned());
		relation.map(|r| {
			let ends = [r.from as usize, r.to as usize];
			let title = match r.on_delete.as_str() {
				"CASCADE" => t!("{0}: rows are deleted with the row they point at", 0 = r.name),
				_ => r.name,
			};
			view! {
				<path
					class="diagram-line"
					class:is-disabled=r.disabled
					class:is-active=move || selected.get().is_some_and(|s| ends.contains(&s))
					d=move || run.get()
				>
					<title>{title}</title>
				</path>
			}
		})
	};
	let lines_shown = Memo::new(move |_| {
		let Some(d) = data() else { return Vec::new() };
		let chosen: BTreeSet<usize> = on.with(|on| on.keys().copied().collect());
		d.relations
			.iter()
			.enumerate()
			.filter(|(_, r)| chosen.contains(&(r.from as usize)) && chosen.contains(&(r.to as usize)))
			.map(|(i, _)| i)
			.collect::<Vec<_>>()
	});
	let matching = Memo::new(move |_| {
		let Some(d) = data() else { return Vec::new() };
		let needle = filter.with(|f| f.trim().to_lowercase());
		d.tables
			.iter()
			.enumerate()
			.map(|(i, t)| (i, t.label()))
			.filter(|(_, label)| needle.is_empty() || label.to_lowercase().contains(&needle))
			.collect::<Vec<_>>()
	});
	let has = move |i: usize| on.with(|on| on.contains_key(&i));
	let neighbours = move |_| {
		if let (Some(d), Some(i)) = (data_now(), selected.get_untracked()) {
			show_tables(d.neighbours(i).collect(), true);
		}
	};

	let side = move || {
		view! {
			<aside class="diagram-list" aria-label=t!("Tables")>
				<input
					type="search"
					autocomplete="off"
					aria-label=t!("Filter by name")
					placeholder=t!("Filter")
					prop:value=move || filter.get()
					on:input=move |ev| filter.set(event_target_value(&ev))
				/>
				<label class="check">
					<input
						type="checkbox"
						prop:checked=move || matching.with(|m| !m.is_empty() && m.iter().all(|(i, _)| has(*i)))
						on:change=move |ev| {
							let of = matching.with_untracked(|m| m.iter().map(|(i, _)| *i).collect());
							show_tables(of, event_target_checked(&ev));
						}
					/>
					{t!("All that match")}
				</label>
				<ul role="list">
					<For
						each=move || matching.with(|m| m.iter().take(SHOWN).cloned().collect::<Vec<_>>())
						key=|(i, _)| *i
						let:((i, label))
					>
						<li title=label.clone()>
							<label class="check">
								<input
									type="checkbox"
									prop:checked=move || has(i)
									on:change=move |ev| show_tables(vec![i], event_target_checked(&ev))
								/>
								<bdi dir="ltr">{label.clone()}</bdi>
							</label>
						</li>
					</For>
				</ul>
				<Show when=move || matching.with(|m| m.len() > SHOWN)>
					<p class="hint">{t!("The first {0} show: filter for the others.", 0 = SHOWN)}</p>
				</Show>
			</aside>
		}
	};
	let toolbar = move || {
		view! {
			<div class="diagram-toolbar" role="toolbar" aria-label=t!("Diagram")>
				<button
					class="ghost"
					aria-pressed=move || list_open.get().to_string()
					on:click=move |_| list_open.update(|o| *o = !*o)
				>
					{icon("list-checks")}
					{move || {
						let all = data().map_or(0, |d| d.tables.len());
						t!("Tables: {0} of {1}", 0 = on.with(BTreeMap::len), 1 = all)
					}}
				</button>
				<label>
					{t!("Columns")}
					<select on:change=move |ev| {
						columns
							.set(
								match event_target_value(&ev).as_str() {
									"keys" => Columns::Keys,
									"none" => Columns::None,
									_ => Columns::All,
								},
							);
						arrange_all();
					}>
						{[
							("all", Columns::All, t!("All")),
							("keys", Columns::Keys, t!("Keys")),
							("none", Columns::None, t!("None")),
						]
							.map(|(value, me, text)| {
								view! {
									<option value=value selected=move || columns.get() == me>
										{text}
									</option>
								}
							})
							.collect_view()}
					</select>
				</label>
				<button class="ghost" disabled=move || selected.get().is_none_or(|i| !has(i)) on:click=neighbours>
					{icon("git-fork")}
					{t!("Add its neighbours")}
				</button>
				<button class="ghost" on:click=move |_| arrange_all()>
					{icon("workflow")}
					{t!("Arrange")}
				</button>
				<span class="diagram-zoom">
					<button
						class="icon-button"
						aria-label=t!("Zoom out")
						title=t!("Zoom out")
						on:click=move |_| set_zoom(zoom.get_untracked() / 1.25, None)
					>
						{icon("zoom-out")}
					</button>
					<button class="ghost" title=t!("Actual size") on:click=move |_| set_zoom(1.0, None)>
						{move || format!("{:.0}%", zoom.get() * 100.0)}
					</button>
					<button
						class="icon-button"
						aria-label=t!("Zoom in")
						title=t!("Zoom in")
						on:click=move |_| set_zoom(zoom.get_untracked() * 1.25, None)
					>
						{icon("zoom-in")}
					</button>
					<button class="icon-button" aria-label=t!("Fit") title=t!("Fit") on:click=move |_| fit()>
						{icon("maximize")}
					</button>
				</span>
				<button class="ghost" title=t!("Save as SVG") on:click=move |_| save(false)>
					{icon("download")}
					"SVG"
				</button>
				<button class="ghost" title=t!("Save as PNG") on:click=move |_| save(true)>
					{icon("download")}
					"PNG"
				</button>
				<button class="icon-button" aria-label=t!("Refresh") title=t!("Refresh") on:click=move |_| load()>
					{icon("refresh-cw")}
				</button>
				{move || {
					status
						.get()
						.map(|e| {
							view! {
								<span class="auth-error" role="alert">
									{e}
								</span>
							}
						})
				}}
				{move || {
					data()
						.filter(|d| d.truncated)
						.map(|_| {
							view! { <span class="warning">{t!("This database is larger than one diagram takes.")}</span> }
						})
				}}
			</div>
		}
	};
	let canvas = move || {
		let size = Memo::new(move |_| on.with(extent));
		view! {
			<div
				class="diagram-sheet"
				node_ref=sheet
				on:pointerdown=move |ev| down(ev, None)
				on:pointermove=moved
				on:pointerup=up
				on:pointercancel=up
				on:wheel=wheel
			>
				<svg
					role="group"
					aria-label=move || t!("Database Diagram · {0}", 0 = database.get_value())
					width=move || format!("{:.0}", size.get().0 * zoom.get() * unit.get())
					height=move || format!("{:.0}", size.get().1 * zoom.get() * unit.get())
					viewBox=move || {
						let (w, h) = size.get();
						format!("0 0 {w:.0} {h:.0}")
					}
				>
					<For each=move || lines_shown.get() key=|i| *i let:i>
						{line(i)}
					</For>
					<For
						each=move || on.with(|on| on.iter().map(|(i, t)| (*i, t.clone())).collect::<Vec<_>>())
						key=|(i, t)| (*i, t.lines.len(), t.title.clone())
						let:it
					>
						{table(it)}
					</For>
				</svg>
				<Show when=move || on.with(BTreeMap::is_empty)>
					<p class="empty">{t!("Tick the tables to show.")}</p>
				</Show>
			</div>
		}
	};

	view! {
		<div class="diagram-page" role="region" aria-label=t!("Database Diagram")>
			{move || match form.with(|f| f.as_ref().map(|f| f.as_ref().map(|d| d.tables.is_empty()).map_err(Clone::clone))) {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(true)) => view! { <p class="empty">{t!("This database has no tables.")}</p> }.into_any(),
				Some(Ok(false)) => {
					view! {
						{toolbar()}
						<div class="diagram-body">
							<Show when=move || list_open.get()>{side()}</Show>
							{canvas()}
						</div>
					}
						.into_any()
				}
			}}
		</div>
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::diagram::DiagramTable;

	use super::*;

	#[test]
	fn places_are_kept_by_name() {
		let table = |name: &str| DiagramTable {
			schema: "dbo".into(),
			name: name.into(),
			columns: Vec::new(),
		};
		let mut d = Diagram {
			tables: vec![table("Order line"), table("Customer"), table("New")],
			..Diagram::default()
		};
		let places = Places::from([(0, (10.0, 20.0)), (1, (300.0, 40.0))]);
		let on = lay_out(&d, &BTreeSet::from([0, 1, 2]), Columns::Keys, &places);
		assert_eq!((on[&0].x, on[&0].y), (10.0, 20.0));
		assert!(on[&2].y > on[&1].y + on[&1].h);
		let text = to_text(&d, &on, Columns::Keys);
		// The table has another number now, and one is gone.
		d.tables.swap(0, 2);
		d.tables.remove(1);
		let (columns, places) = from_text(&d, &text);
		assert_eq!(columns, Columns::Keys);
		assert_eq!(places.get(&1), Some(&(10.0, 20.0)));
		assert_eq!(places.len(), 2);
		assert_eq!(from_text(&d, "").1.len(), 0);
	}
}
