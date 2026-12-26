//! Query history: every script the user ran, newest first, searchable, reopenable in a new query window.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::query::HistoryEntry;
use ssmw_protocol::{QueryCall, Reply};
use ssmw_ui_kit::icon;

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// Entries fetched per search.
const LIMIT: u32 = 200;

/// Local date and time of a timestamp, as the browser formats it.
pub(crate) fn when(ms: i64) -> String {
	#[allow(clippy::cast_precision_loss, reason = "milliseconds since 1970 fit in f64 exactly")]
	let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
	date
		.to_locale_string("default", &wasm_bindgen::JsValue::UNDEFINED)
		.into()
}

/// The first lines of a script, for the list.
fn preview(text: &str, truncated: bool) -> String {
	let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(4).collect();
	let mut out = lines.join("\n");
	if truncated || text.lines().filter(|l| !l.trim().is_empty()).count() > 4 {
		out.push_str("\n…");
	}
	out
}

#[component]
pub(crate) fn HistoryView(doc: u32) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let search = RwSignal::new(String::new());
	let entries = RwSignal::new(Vec::<HistoryEntry>::new());
	let error = RwSignal::new(None::<String>);

	let load = move || {
		let search = search.get_untracked();
		spawn_local(async move {
			match api.call(QueryCall::History { search, limit: LIMIT }).await {
				Ok(Reply::QueryHistory(list)) => {
					entries.set(list);
					error.set(None);
				}
				Ok(_) => {}
				Err(e) => error.set(Some(e.message)),
			}
		});
	};
	// Refresh when the tab is shown, and 250 ms after typing stops.
	let typed = StoredValue::new(0_u32);
	Effect::new(move |_| {
		if docs.active.get() == doc {
			load();
		}
	});
	let on_search = move |value: String| {
		search.set(value);
		let generation = typed.get_value().wrapping_add(1);
		typed.set_value(generation);
		set_timeout(
			move || {
				if typed.try_get_value() == Some(generation) {
					load();
				}
			},
			std::time::Duration::from_millis(250),
		);
	};
	// Lists carry previews; a long script is fetched whole before it opens.
	let reopen = move |server: Option<crate::workspace::OpenServer>,
	                   database: String,
	                   preview: String,
	                   id: ssmw_domain::Id,
	                   truncated: bool| {
		let Some(server) = server else {
			return;
		};
		let database = Some(database).filter(|d| !d.is_empty());
		spawn_local(async move {
			let text = if truncated {
				match api.call(QueryCall::HistoryEntry { id }).await {
					Ok(Reply::QueryHistoryEntry(full)) => full.text,
					_ => preview,
				}
			} else {
				preview
			};
			docs.open_query(server.connection, server.name, database, Some(text));
		});
	};
	let confirm = ssmw_ui_kit::use_confirm();
	let clear = move |_| {
		let question = ssmw_ui_kit::Question::new(
			t!("Delete your whole query history? It can't be brought back."),
			t!("Delete history"),
		)
		.danger();
		confirm.ask(question, move || {
			spawn_local(async move {
				if api.call(QueryCall::ClearHistory).await.is_ok() {
					let _ = entries.try_set(Vec::new());
				}
			});
		});
	};

	view! {
		<section class="page-form activity-monitor history" aria-label=t!("Query History")>
			<header class="page-head">
				<h2>{t!("History")}</h2>
				<p class="hint">{t!("Everything you ran, newest first.")}</p>
			</header>
			<div class="toolbar">
				<input
					type="search"
					placeholder=t!("Search scripts…")
					aria-label=t!("Search query history")
					on:input=move |ev| on_search(event_target_value(&ev))
				/>
				<button on:click=clear>{icon("trash-2")} {t!("Clear history")}</button>
			</div>
			<Show when=move || error.get().is_some()>
				<p class="auth-error" role="alert">
					{move || error.get()}
				</p>
			</Show>
			<Show when=move || entries.with(Vec::is_empty) && error.get().is_none()>
				<p class="empty">{t!("No scripts yet. Everything you run in a query window shows up here.")}</p>
			</Show>
			<ol class="history-list">
				<For each=move || entries.get() key=|e| e.id let:entry>
					{
						let target = move || open.with(|o| o.iter().find(|s| s.server == entry.server).cloned());
						let text = entry.text.clone();
						let truncated = entry.truncated;
						let database = entry.database.clone();
						let failed = entry.errors > 0 || entry.cancelled;
						let status = if entry.cancelled {
							t!("cancelled").to_owned()
						} else if entry.errors > 0 {
							tn!(entry.errors, "{n} error", "{n} errors")
						} else {
							"ok".to_owned()
						};
						view! {
							<li class="history-entry" class:failed=failed>
								<div class="history-meta">
									{icon(if failed { "circle-x" } else { "circle-check" })} <strong>{when(entry.started_at.0)}</strong>
									<span>{format!("{} · {}", entry.server_name, entry.database)}</span>
									<span>{format!("{} ms", entry.elapsed_ms)}</span> <span class="history-status">{status}</span>
									<button
										class="history-open"
										disabled=move || target().is_none()
										title=move || {
											if target().is_some() {
												t!("Open in a new query window").to_owned()
											} else {
												t!("Connect to {0} first", 0 = entry.server_name)
											}
										}
										on:click=move |_| reopen(target(), database.clone(), text.clone(), entry.id, truncated)
									>
										{icon("file-code")}
										{t!("Open in New Query")}
									</button>
								</div>
								<pre class="history-text">{preview(&entry.text, entry.truncated)}</pre>
							</li>
						}
					}
				</For>
			</ol>
		</section>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn preview_shows_the_first_lines() {
		assert_eq!(preview("SELECT 1", false), "SELECT 1");
		assert_eq!(preview("SELECT 1", true), "SELECT 1\n…");
		assert_eq!(preview("a\n\nb\nc\nd\ne", false), "a\nb\nc\nd\n…");
	}
}
