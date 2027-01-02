//! Object Explorer Details (F7): the children of a node as a list, with a path to walk back up, a filter, and the
//! Properties pane following the selection.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::objects::{NodeState, ObjectNode};
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, sort_rows};

use crate::connection::use_link;
use crate::features::explorer::properties::use_selection;
use crate::features::explorer::tree::{about, kind_icon};

fn state_text(state: NodeState) -> &'static str {
	match state {
		NodeState::Normal => "",
		NodeState::Disabled => t!("Disabled"),
		NodeState::Offline => t!("Offline"),
		NodeState::Restoring => t!("Restoring"),
		NodeState::ReadOnly => t!("Read-only"),
		NodeState::SingleUser => t!("Single user"),
	}
}

const COLUMNS: [HeadColumn; 3] = [
	HeadColumn::text(n!("Name")),
	HeadColumn::text(n!("Details")),
	HeadColumn::text(n!("State")),
];

#[component]
pub(crate) fn DetailsView(connection: ConnectionId, node: ObjectNode) -> impl IntoView {
	let api = use_link();
	let selection = use_selection();
	let path = RwSignal::new(vec![node]);
	let children = RwSignal::new(None::<Result<Vec<ObjectNode>, String>>);
	let filter = RwSignal::new(String::new());
	let selected = RwSignal::new(None::<usize>);
	let sort = RwSignal::new(None::<Sort>);
	// The selection is a row position: another order means another row.
	Effect::new(move |_| {
		sort.track();
		selected.set(None);
	});

	Effect::new(move |_| {
		let Some(current) = path.with(|p| p.last().cloned()) else {
			return;
		};
		children.set(None);
		selected.set(None);
		spawn_local(async move {
			let result = match api
				.call(ExplorerCall::Children {
					connection,
					node: current.reference,
				})
				.await
			{
				Ok(Reply::Children(nodes)) => Ok(crate::features::explorer::tree::named(nodes)),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			children.set(Some(result));
		});
	});

	let visible = move || {
		let needle = filter.get().to_lowercase();
		children.with(|c| match c {
			Some(Ok(nodes)) => nodes
				.iter()
				.filter(|n| needle.is_empty() || n.label.to_lowercase().contains(&needle))
				.cloned()
				.collect::<Vec<_>>(),
			_ => Vec::new(),
		})
	};
	let open_node = move |n: ObjectNode| {
		if n.expandable {
			filter.set(String::new());
			path.update(|p| p.push(n));
		}
	};

	view! {
		<section class="details" aria-label=t!("Object Explorer Details")>
			<header class="details-bar">
				<nav class="breadcrumb" aria-label=t!("Path")>
					{move || {
						let items = path.get();
						let last = items.len().saturating_sub(1);
						items
							.into_iter()
							.enumerate()
							.map(|(i, n)| {
								view! {
									<button class="crumb" disabled=i == last on:click=move |_| path.update(|p| p.truncate(i + 1))>
										{n.label}
									</button>
								}
							})
							.collect_view()
					}}
				</nav>
				<input
					type="search"
					placeholder=t!("Filter by name…")
					aria-label=t!("Filter")
					prop:value=move || filter.get()
					on:input=move |ev| filter.set(event_target_value(&ev))
				/>
			</header>
			{move || match children.get() {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(_)) => {
					let mut rows = visible();
					sort_rows(
						&mut rows,
						sort.get(),
						|n, column| match column {
							0 => SortKey::text(&n.label),
							1 => {
								n.measure
									.map_or_else(
										|| SortKey::text(&about(n)),
										|m| SortKey::wide(i64::try_from(m.amount()).unwrap_or(i64::MAX)),
									)
							}
							_ => SortKey::text(state_text(n.state)),
						},
					);
					if rows.is_empty() {
						view! { <p class="empty">{t!("No items.")}</p> }.into_any()
					} else {
						view! {
							<table class="details-table">
								<thead>
									<SortHead columns=COLUMNS.to_vec() sort=sort />
								</thead>
								<tbody>
									{rows
										.into_iter()
										.enumerate()
										.map(|(i, n)| {
											let (pick, open) = (n.clone(), n.clone());
											view! {
												<tr
													class:selected=move || selected.get() == Some(i)
													class:dimmed=n.state != NodeState::Normal
													tabindex="0"
													on:click=move |_| {
														selected.set(Some(i));
														selection.set(Some((connection, pick.clone())));
													}
													on:dblclick=move |_| open_node(open.clone())
													on:keydown={
														let n = n.clone();
														move |ev| {
															if ev.key() == "Enter" {
																open_node(n.clone());
															}
														}
													}
												>
													<td>{icon(kind_icon(n.reference.kind))} " " {n.label.clone()}</td>
													<td>{about(&n)}</td>
													<td>{state_text(n.state)}</td>
												</tr>
											}
										})
										.collect_view()}
								</tbody>
							</table>
						}
							.into_any()
					}
				}
			}}
		</section>
	}
}
