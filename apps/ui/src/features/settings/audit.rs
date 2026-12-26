//! Settings → Audit, for administrators: who did what through SSMW, newest first — a search, older entries on
//! request, and the whole trail as a CSV file.

use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos::wasm_bindgen::JsCast as _;
use ssmw_domain::audit::{AuditLevel, AuditRecord, utc_text};
use ssmw_protocol::{AccountCall, Reply};
use ssmw_ui_kit::icon;

use crate::connection::use_link;
use crate::features::query::history::when;

/// What is recorded, and for how long.
fn recording(level: AuditLevel, keep_days: u32) -> String {
	let kept = if keep_days == 0 {
		t!("Entries are kept for good (SSMW_AUDIT_KEEP_DAYS=0).").to_owned()
	} else {
		t!(
			"Entries are kept {0} days (SSMW_AUDIT_KEEP_DAYS).",
			0 = keep_days.to_string()
		)
	};
	let what = match level {
		AuditLevel::Off => t!("Nothing new is recorded (SSMW_AUDIT=off)."),
		AuditLevel::Admin => t!(
			"SSMW records sign-ins, account changes, exported saved servers, sessions killed, backup files moved and jobs started (SSMW_AUDIT=admin)."
		),
		AuditLevel::All => t!(
			"SSMW records sign-ins, account changes and other administrative actions, and every script run in a query window with its text (SSMW_AUDIT=all)."
		),
	};
	format!("{what} {kept}")
}

/// Focuses the row of record `seq` once it is drawn (the first of the older entries just shown).
fn focus_row(seq: u64) {
	request_animation_frame(move || {
		if let Some(el) = document()
			.query_selector(&format!("[data-audit=\"{seq}\"]"))
			.ok()
			.flatten()
			.and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
		{
			let _ = el.focus();
		}
	});
}

#[component]
pub(crate) fn AuditPage() -> impl IntoView {
	let api = use_link();
	let records = RwSignal::new(Vec::<AuditRecord>::new());
	let more = RwSignal::new(false);
	let loaded = RwSignal::new(false);
	let about = RwSignal::new(None::<String>);
	let busy = RwSignal::new(false);
	let failed = RwSignal::new(None::<String>);
	let text = RwSignal::new(String::new());
	// What the list shown was found with: older entries are asked for with the same.
	let found_with = StoredValue::new(String::new());
	// What "Try again" repeats: older entries or a new search.
	let last_older = StoredValue::new(false);
	let load = move |older: bool| {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		last_older.set_value(older);
		let (before, query) = if older {
			(
				records.with_untracked(|r| r.last().map(|r| r.seq)),
				found_with.get_value(),
			)
		} else {
			(None, text.get_untracked().trim().to_owned())
		};
		spawn_local(async move {
			match api
				.call(AccountCall::Audit {
					before,
					text: query.clone(),
				})
				.await
			{
				Ok(Reply::Audit(page)) => {
					found_with.set_value(query);
					let first_new = page.records.first().map(|r| r.seq);
					let _ = records.try_update(|r| {
						if !older {
							r.clear();
						}
						r.extend(page.records);
					});
					let _ = more.try_set(page.more);
					let _ = about.try_set(Some(recording(page.level, page.keep_days)));
					let _ = failed.try_set(None);
					if let (true, Some(seq)) = (older, first_new) {
						focus_row(seq);
					}
				}
				Ok(_) => {
					let _ = failed.try_set(Some(t!("unexpected reply").to_owned()));
				}
				Err(e) => {
					let _ = failed.try_set(Some(e.message));
				}
			}
			let _ = loaded.try_set(true);
			let _ = busy.try_set(false);
		});
	};
	load(false);
	let status = move || {
		if busy.get() || !loaded.get() {
			t!("Loading…").to_owned()
		} else if failed.with(Option::is_some) {
			String::new()
		} else {
			match records.with(Vec::len) {
				0 => t!("No entries.").to_owned(),
				n => t!("{0} entries shown.", 0 = n.to_string()),
			}
		}
	};
	view! {
		<section class="account audit-page">
			<div class="section-head">
				<h2 id="audit-heading">{t!("Audit")}</h2>
				<a
					class="button-like"
					href="/api/audit.csv"
					download="ssmw-audit.csv"
					on:click=move |ev| {
						ev.prevent_default();
						crate::platform::download("/api/audit.csv".into(), "ssmw-audit.csv".into());
					}
				>
					{icon("download")}
					{t!("Export all (CSV)")}
				</a>
			</div>
			<p class="hint">{move || about.get()}</p>
			<form
				class="audit-search"
				role="search"
				on:submit=move |ev| {
					ev.prevent_default();
					load(false);
				}
			>
				<input
					type="search"
					aria-label=t!("Find in the audit trail")
					placeholder=t!("User, action or details")
					prop:value=move || text.get()
					on:input=move |ev| text.set(event_target_value(&ev))
				/>
				<button type="submit" aria-disabled=move || busy.get().to_string()>
					{icon("search")}
					{t!("Find")}
				</button>
			</form>
			<div role="alert">
				{move || {
					failed
						.get()
						.map(|e| {
							view! {
								<div class="callout">
									<p class="auth-error">{e}</p>
									<button on:click=move |_| load(last_older.get_value())>{t!("Try again")}</button>
								</div>
							}
						})
				}}
			</div>
			<p class="empty" role="status">
				{status}
			</p>
			<table
				class="details-table boxed audit-table"
				aria-labelledby="audit-heading"
				hidden=move || records.with(Vec::is_empty)
			>
				<thead>
					<tr>
						<th scope="col">{t!("When")}</th>
						<th scope="col">{t!("User")}</th>
						<th scope="col">{t!("Action")}</th>
						<th scope="col">{t!("Details")}</th>
					</tr>
				</thead>
				<tbody>
					<For each=move || records.get() key=|r| r.seq let:record>
						{row(record)}
					</For>
				</tbody>
			</table>
			{move || {
				more
					.get()
					.then(|| {
						view! {
							<button class="audit-older" aria-disabled=move || busy.get().to_string() on:click=move |_| load(true)>
								{t!("Show older entries")}
							</button>
						}
					})
			}}
		</section>
	}
}

fn row(record: AuditRecord) -> impl IntoView {
	let outcome = if record.refused {
		t!("Refused or failed")
	} else {
		t!("Done")
	};
	view! {
		<tr class:refused=record.refused>
			<th scope="row" class="audit-when" tabindex="-1" data-audit=record.seq.to_string()>
				<bdi>
					<time datetime=utc_text(record.at)>{when(record.at.0)}</time>
				</bdi>
			</th>
			<td class="audit-user">
				<bdi>{record.user}</bdi>
			</td>
			<td class="audit-action">
				{icon(if record.refused { "circle-x" } else { "circle-check" })} <span class="visually-hidden">{outcome}</span>
				<bdi>{record.action}</bdi>
			</td>
			<td class="audit-details">
				<code>
					<bdi>{record.details}</bdi>
				</code>
				{record.statement.map(script)}
			</td>
		</tr>
	}
}

fn script(text: String) -> impl IntoView {
	let cut = text.ends_with("\n…");
	view! {
		<details>
			<summary>{t!("Script")}</summary>
			<pre tabindex="0" aria-label=t!("Script")>
				{text}
			</pre>
			{cut.then(|| view! { <p class="hint">{t!("Cut short here: the CSV export has the whole script.")}</p> })}
		</details>
	}
}
