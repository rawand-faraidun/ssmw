//! Find Object (Ctrl+Alt+F): objects whose name contains the text, across every database the login can open. A match
//! opens its Details; drag one into a query window for its name.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::objects::ObjectNode;
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_ui_kit::{icon, takes_focus, tr};

use crate::connection::use_link;
use crate::documents::use_documents;

#[component]
pub(crate) fn FindObject(connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let text = RwSignal::new(String::new());
	let result = RwSignal::new(None::<Result<(Vec<ObjectNode>, bool), String>>);
	let busy = RwSignal::new(false);
	let search = move || {
		let wanted = text.get_untracked().trim().to_owned();
		if wanted.is_empty() {
			return;
		}
		busy.set(true);
		spawn_local(async move {
			let found = match api
				.call(ExplorerCall::Find {
					connection,
					text: wanted,
				})
				.await
			{
				Ok(Reply::Found(list, more)) => Ok((list, more)),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = result.try_set(Some(found));
			let _ = busy.try_set(false);
		});
	};

	view! {
		<div class="page-form activity-monitor" role="region" aria-label=t!("Find Object")>
			<header class="page-head">
				<h2>{t!("Find Object")}</h2>
				<p class="hint">
					{t!(
						"Tables, views, procedures, functions, synonyms and sequences whose name contains the text, in every database you can open."
					)}
				</p>
			</header>
			<div class="toolbar">
				<input
					type="search"
					use:takes_focus
					placeholder=t!("Part of the name (Enter)")
					aria-label=t!("Object name")
					prop:value=move || text.get()
					on:input=move |ev| text.set(event_target_value(&ev))
					on:keydown=move |ev| {
						if ev.key() == "Enter" {
							search();
						}
					}
				/>
				<button class="primary" disabled=move || busy.get() on:click=move |_| search()>
					{icon("search")}
					{t!("Find")}
				</button>
			</div>
			{move || match result.get() {
				None if busy.get() => Some(view! { <p class="empty">{t!("Searching…")}</p> }.into_any()),
				None => None,
				Some(Err(e)) => {
					Some(
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any(),
					)
				}
				Some(Ok((list, _))) if list.is_empty() => Some(view! { <p class="empty">{t!("Nothing found.")}</p> }.into_any()),
				Some(Ok((list, more))) => {
					let count = format!(
						"{}{}",
						tn!(list.len(), "{n} match", "{n} matches"),
						if more { t!(" (only the first are shown — type more of the name)") } else { "" },
					);
					let rows = list
						.into_iter()
						.map(|node| {
							let drag = crate::features::explorer::tree::drag_name(&node);
							let kind = tr(node.reference.kind.kind_label());
							let database = node.detail.clone().unwrap_or_default();
							let label = node.label.clone();
							let open = node.clone();
							view! {
								<tr
									tabindex="0"
									draggable="true"
									on:dragstart=move |ev: leptos::ev::DragEvent| {
										if let (Some(name), Some(data)) = (drag.as_ref(), ev.data_transfer()) {
											let _ = data.set_data("text/plain", name);
										}
									}
									on:click={
										let open = open.clone();
										move |_| docs.open_details(connection, open.clone())
									}
									on:keydown=move |ev| {
										if ev.key() == "Enter" {
											docs.open_details(connection, open.clone());
										}
									}
								>
									<td class="with-icon">
										{icon(crate::features::explorer::tree::kind_icon(node.reference.kind))} {label}
									</td>
									<td>{database}</td>
									<td>{kind}</td>
								</tr>
							}
						})
						.collect_view();
					Some(
						view! {
							<p class="hint">{count}</p>
							<div class="table-scroll">
								<table class="details-table" aria-label=t!("Matches")>
									<thead>
										<tr>
											<th>{t!("Object")}</th>
											<th>{t!("Database")}</th>
											<th>{t!("Type")}</th>
										</tr>
									</thead>
									<tbody>{rows}</tbody>
								</table>
							</div>
						}
							.into_any(),
					)
				}
			}}
		</div>
	}
}
