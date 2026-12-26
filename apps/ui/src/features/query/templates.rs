//! Template Browser: SSMW's templates and the user's own (saved scripts in their `Templates` folder). A template opens
//! in a new query window on the workspace's server; Ctrl+Shift+M there fills in its parameters (Specify Values).
//! Loaded on first use (see `lazy.rs`).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::scripts::Template;
use ssmw_protocol::{QueryCall, Reply};
use ssmw_tsql::template::{TemplateParameter, fill_template, template_parameters};
use ssmw_ui_kit::{Dialog, icon, takes_focus_if};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The user's templates: saved scripts in this folder (and the folders under it).
const MINE: &str = n!("Templates");

/// One row of the browser: a built-in template (with its text) or one of the user's (opened by id).
#[derive(Debug, Clone, PartialEq)]
struct Row {
	folder: String,
	name: String,
	source: Source,
}

#[derive(Debug, Clone, PartialEq)]
enum Source {
	BuiltIn(String),
	Mine(ssmw_domain::Id),
}

/// The rows whose folder or name contains every word of `filter` (any case).
fn matching(rows: &[Row], filter: &str) -> Vec<Row> {
	let words = filter.to_lowercase();
	rows
		.iter()
		.filter(|r| {
			let text = format!("{} {}", r.folder, r.name).to_lowercase();
			words.split_whitespace().all(|w| text.contains(w))
		})
		.cloned()
		.collect()
}

#[component]
pub(crate) fn TemplatesView(doc: u32) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let rows = RwSignal::new(Vec::<Row>::new());
	let filter = RwSignal::new(String::new());
	let error = RwSignal::new(None::<String>);

	// The server of this tab's workspace: templates open there.
	let server = move || {
		let owner = docs
			.docs
			.with(|d| d.iter().find(|x| x.id == doc).and_then(|x| x.owner))?;
		open.with(|o| o.iter().find(|s| s.connection == owner).cloned())
	};

	let load = move || {
		spawn_local(async move {
			let built_in = match api.call(QueryCall::Templates).await {
				Ok(Reply::Templates(list)) => list,
				Ok(_) => Vec::new(),
				Err(e) => {
					let _ = error.try_set(Some(e.message));
					return;
				}
			};
			let mine = match api.call(QueryCall::Scripts).await {
				Ok(Reply::Scripts(list)) => list,
				_ => Vec::new(),
			};
			let mut list = mine
				.into_iter()
				.filter(|s| {
					let folder = s.path.folder();
					folder.eq_ignore_ascii_case(MINE)
						|| folder
							.get(..MINE.len() + 1)
							.is_some_and(|f| f.eq_ignore_ascii_case(&format!("{MINE}/")))
				})
				.map(|s| Row {
					folder: t!("My {0}", 0 = s.path.folder()),
					name: s.path.name().trim_end_matches(".sql").to_owned(),
					source: Source::Mine(s.id),
				})
				.collect::<Vec<_>>();
			list.extend(built_in.into_iter().map(|Template { folder, name, text }| Row {
				folder,
				name,
				source: Source::BuiltIn(text),
			}));
			let _ = rows.try_set(list);
			let _ = error.try_set(None);
		});
	};
	// Fresh every time the tab comes to the front (a window may have saved a template meanwhile).
	Effect::new(move |_| {
		if docs.active.get() == doc {
			load();
		}
	});

	let open_row = move |row: Row| {
		let Some(target) = server() else {
			return;
		};
		match row.source {
			Source::BuiltIn(text) => docs.open_query(target.connection, target.name, None, Some(text)),
			Source::Mine(id) => spawn_local(async move {
				match api.call(QueryCall::OpenScript { id }).await {
					Ok(Reply::Script(script)) => {
						docs.open_query(target.connection, target.name, None, Some(script.text));
					}
					Ok(_) => {}
					Err(e) => {
						let _ = error.try_set(Some(e.message));
					}
				}
			}),
		}
	};

	view! {
		<section class="page-form activity-monitor scripts" aria-label=t!("Template Browser")>
			<header class="page-head">
				<h2>{t!("Templates")}</h2>
				<p class="hint">
					{t!("Your own: save a script to Scripts in the {MINE} folder (e.g. {MINE}/Daily checks.sql).", MINE = MINE)}
				</p>
			</header>
			<div class="toolbar">
				<input
					type="search"
					placeholder=t!("Filter templates…")
					aria-label=t!("Filter templates")
					on:input=move |ev| filter.set(event_target_value(&ev))
				/>
				<span class="muted">
					{move || match server() {
						Some(s) => t!("Templates open on {0}; Ctrl+Shift+M fills in their parameters", 0 = s.name),
						None => t!("Open a server's tab to use a template").to_owned(),
					}}
				</span>
			</div>
			<Show when=move || error.get().is_some()>
				<p class="auth-error" role="alert">
					{move || error.get()}
				</p>
			</Show>
			<div class="table-scroll">
				<table class="details-table boxed">
					<thead>
						<tr>
							<th>{t!("Folder")}</th>
							<th>{t!("Template")}</th>
							<th>
								<span class="visually-hidden">{t!("Actions")}</span>
							</th>
						</tr>
					</thead>
					<tbody>
						<For each=move || matching(&rows.get(), &filter.get()) key=|r| (r.folder.clone(), r.name.clone()) let:row>
							{
								let for_click = row.clone();
								let for_button = row.clone();
								view! {
									<tr on:dblclick=move |_| open_row(for_click.clone())>
										<td>{row.folder.clone()}</td>
										<td>{icon("braces")} {row.name.clone()}</td>
										<td class="row-actions">
											<button
												disabled=move || server().is_none()
												title=t!("Open in a new query window")
												on:click=move |_| open_row(for_button.clone())
											>
												{t!("Open")}
											</button>
										</td>
									</tr>
								}
							}
						</For>
					</tbody>
				</table>
			</div>
		</section>
	}
}

/// Specify Values for Template Parameters (Ctrl+Shift+M): each parameter of the window's script with its value to
/// edit; OK replaces every placeholder. Nothing to fill in: says so.
#[component]
pub(crate) fn TemplateValuesDialog(text: String, on_apply: Callback<String>, on_cancel: Callback<()>) -> impl IntoView {
	let parameters = template_parameters(&text);
	let values = RwSignal::new(parameters.iter().map(|p| p.value.clone()).collect::<Vec<_>>());
	let empty = parameters.is_empty();
	let names = parameters.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
	let apply = move || {
		let filled = values.with_untracked(|v| {
			let pairs = names.iter().cloned().zip(v.iter().cloned()).collect::<Vec<_>>();
			fill_template(&text, &pairs)
		});
		on_apply.run(filled);
	};
	let rows = parameters
		.into_iter()
		.enumerate()
		.map(|(i, TemplateParameter { name, type_name, .. })| {
			let first = i == 0;
			view! {
				<tr>
					<td>{name.clone()}</td>
					<td>{type_name}</td>
					<td>
						<input
							type="text"
							aria-label=t!("Value of {name}", name = name)
							use:takes_focus_if=first
							prop:value=move || values.with(|v| v.get(i).cloned().unwrap_or_default())
							on:input=move |ev| {
								let typed = event_target_value(&ev);
								values
									.update(|v| {
										if let Some(slot) = v.get_mut(i) {
											*slot = typed;
										}
									});
							}
						/>
					</td>
				</tr>
			}
		})
		.collect_view();
	view! {
		<Dialog label=t!("Specify Values for Template Parameters") on_close=on_cancel>
			<form on:submit=move |ev| {
				ev.prevent_default();
				if !empty {
					apply();
				}
			}>
				<h2>{t!("Specify Values for Template Parameters")}</h2>
				{if empty {
					view! {
						<p class="muted">{t!("This script has no template parameters (<name, type, value>) to fill in.")}</p>
					}
						.into_any()
				} else {
					view! {
						<div class="table-scroll">
							<table class="details-table">
								<thead>
									<tr>
										<th>{t!("Parameter")}</th>
										<th>{t!("Type")}</th>
										<th>{t!("Value")}</th>
									</tr>
								</thead>
								<tbody>{rows}</tbody>
							</table>
						</div>
					}
						.into_any()
				}}
				<div class="modal-actions">
					<button type="button" on:click=move |_| on_cancel.run(())>
						{t!("Cancel")}
					</button>
					<button type="submit" class="primary" disabled=empty>
						{t!("OK")}
					</button>
				</div>
			</form>
		</Dialog>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_filter_matches_folder_and_name_words() {
		let row = |folder: &str, name: &str| Row {
			folder: folder.into(),
			name: name.into(),
			source: Source::BuiltIn(String::new()),
		};
		let rows = [row("Index", "Create Filtered Index"), row("Table", "Create Table")];
		assert_eq!(matching(&rows, "index create").len(), 1);
		assert_eq!(matching(&rows, "CREATE").len(), 2);
		assert_eq!(matching(&rows, "view").len(), 0);
	}
}
