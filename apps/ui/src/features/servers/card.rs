//! One saved server on the servers page.

use leptos::prelude::*;
use ssmw_domain::connection::{Reachability, ServerRegistration};
use ssmw_ui_kit::icon;
use wasm_bindgen::JsCast as _;

use super::summary::{Summary, backup_text};
use super::{CardActions, ConnectRequest};
use crate::workspace::{custom_color, environment_badge, environment_class, use_open_servers};

/// Databases drawn by name; the rest are a number.
const DRAWN: usize = 3;

/// The time of day, or the day and time when it wasn't today.
pub(super) fn clock(ms: f64) -> String {
	let at = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
	let now = js_sys::Date::new_0();
	let time = format!("{:02}:{:02}", at.get_hours(), at.get_minutes());
	if at.get_date() == now.get_date() && js_sys::Date::now() - ms < 86_400_000.0 {
		time
	} else {
		#[allow(
			clippy::cast_possible_truncation,
			clippy::cast_sign_loss,
			reason = "whole days, far below the limits"
		)]
		let whole = |days: f64| days.ceil() as u32;
		let days = (js_sys::Date::now() - ms) / 86_400_000.0;
		if days < 1.0 {
			t!("yesterday {time}", time = time)
		} else {
			t!("{0} days ago", 0 = whole(days))
		}
	}
}

#[component]
pub(super) fn ServerCard(
	server: ServerRegistration,
	status: Signal<Option<Reachability>>,
	summary: Signal<Option<Summary>>,
	actions: CardActions,
) -> impl IntoView {
	let id = server.id;
	let open = use_open_servers();
	let is_open = move || open.with(|o| o.iter().any(|s| s.server == id));
	let is_down = move || matches!(status.get(), Some(Reachability::Down { .. }));
	let badge = environment_badge(server.environment);
	let shared_by = actions.shared_by.with_untracked(|by| by.get(&id).cloned());
	let mine = shared_by.is_none();
	let sharing = move || actions.sharing.with(|s| s.contains_key(&id));
	let login = server
		.quick_login()
		.map_or_else(|| t!("no login").to_owned(), |l| l.auth.display_user());
	let (name, address) = (server.name.to_string(), server.address.to_string());
	let it = StoredValue::new(server.clone());
	let choose = move |database: Option<String>| {
		actions.selected.set(Some(id));
		actions.database.set(database);
	};
	let state = move || match status.get() {
		Some(Reachability::Up { millis }) => ("reach up", t!("Online, {millis} ms", millis = millis), String::new()),
		Some(Reachability::Down { reason }) => ("reach down", t!("Doesn't answer").to_owned(), reason),
		Some(Reachability::Unknown) => (
			"reach unknown",
			t!("Not checked").to_owned(),
			t!("A named instance is found when connecting").to_owned(),
		),
		None => ("reach unknown", t!("Checking…").to_owned(), String::new()),
	};
	let databases = move || {
		let list = summary.get().map(|s| s.databases).unwrap_or_default();
		let more = list.len().saturating_sub(DRAWN);
		// Two and a number rather than three and "+1" squeezed in.
		let drawn = if more > 0 { DRAWN - 1 } else { DRAWN };
		let more = list.len().saturating_sub(drawn);
		let blocks = list
			.into_iter()
			.take(drawn)
			.map(|d| {
				let name = d.name.clone();
				let chosen = {
					let name = d.name.clone();
					move || actions.selected.get() == Some(id) && actions.database.with(|c| c.as_deref() == Some(name.as_str()))
				};
				// Only what is unusual (offline, restoring…): sizes belong to the reports.
				let state = d.state.clone();
				let pick = name.clone();
				view! {
					<button
						class="server-db"
						class:chosen=chosen.clone()
						title=t!("Open in {name} (double-click connects)", name = name)
						on:click=move |ev| {
							ev.stop_propagation();
							choose(Some(pick.clone()));
						}
						on:dblclick=move |ev| {
							ev.stop_propagation();
							actions
								.connect
								.run(ConnectRequest {
									database: Some(name.clone()),
									..ConnectRequest::quick(it.get_value())
								});
						}
					>
						<strong>{d.name}</strong>
						{(!state.is_empty()).then(|| view! { <span>{state}</span> })}
					</button>
				}
			})
			.collect_view();
		view! {
			{blocks}
			{(more > 0)
				.then(|| {
					view! {
						<button
							class="server-db more"
							title=t!("{more} more: choose one on the right", more = more)
							on:click=move |ev| {
								ev.stop_propagation();
								choose(None);
							}
						>
							<strong>{format!("+{more}")}</strong>
						</button>
					}
				})}
		}
	};
	view! {
		<article
			class=format!("server-card {}", environment_class(server.environment))
			style=("--env", custom_color(server.environment))
			class:is-selected=move || actions.selected.get() == Some(id)
			class:is-down=is_down
			draggable=mine.to_string()
			on:dragstart=move |_| actions.dragging.set(Some(id))
			on:dragend=move |_| {
				actions.dragging.set(None);
				actions.over.set(None);
			}
			class:drop-before=move || actions.over.get() == Some((id, false))
			class:drop-after=move || actions.over.get() == Some((id, true))
			on:dragover=move |ev| {
				if mine && actions.dragging.get_untracked().is_some_and(|d| d != id) {
					ev.prevent_default();
					let after = ev
						.current_target()
						.and_then(|t| t.dyn_into::<web_sys::Element>().ok())
						.is_some_and(|card| {
							let at = card.get_bounding_client_rect();
							(f64::from(ev.client_x()) > at.left() + at.width() / 2.0) != ssmw_ui_kit::rtl()
						});
					if actions.over.get_untracked() != Some((id, after)) {
						actions.over.set(Some((id, after)));
					}
				}
			}
			on:drop=move |ev| {
				ev.prevent_default();
				let over = actions.over.get_untracked();
				actions.over.set(None);
				if let (Some(moved), Some((beside, after))) = (actions.dragging.get_untracked(), over) {
					actions.place.run((moved, beside, after));
				}
			}
			on:click=move |_| choose(None)
			on:dblclick=move |_| actions.connect.run(ConnectRequest::quick(it.get_value()))
			on:contextmenu=move |ev| {
				ev.prevent_default();
				choose(None);
				actions.menu.set(Some((it.get_value(), (f64::from(ev.client_x()), f64::from(ev.client_y())))));
			}
		>
			<div class="server-id">
				<div>
					<button
						class="server-name"
						title=t!("Show how to open it (double-click connects)")
						aria-pressed=move || (actions.selected.get() == Some(id)).to_string()
						on:click=move |ev| {
							ev.stop_propagation();
							choose(None);
						}
					>
						{name.clone()}
					</button>
					{(!badge.is_empty()).then(|| view! { <span class="env-badge">{badge}</span> })}
					{server.favorite.then(|| icon("star"))}
					<Show when=sharing>
						<span title=t!(
							"Others can use it"
						)>{icon("users")} <span class="visually-hidden">{t!("Others can use it")}</span></span>
					</Show>
				</div>
				<span class="mono">{address}</span>
			</div>
			<div class="server-state">
				<strong title=move || state().2>
					<i class=move || state().0 />
					{move || state().1}
				</strong>
			</div>
			<div class="server-about">
				<strong>{move || summary.get().map_or_else(|| t!("SQL Server").to_owned(), |s| s.product)}</strong>
				<span>{icon("user")} {login}</span>
			</div>
			<div class="server-dbs" class:none=move || summary.with(|s| s.as_ref().is_none_or(|s| s.databases.is_empty()))>
				{databases}
			</div>
			<div class="server-backup">
				{move || {
					summary
						.get()
						.map(|s| {
							let (text, warn) = backup_text(s.backups, clock);
							view! { <span class:warning=warn>{icon(if warn { "triangle-alert" } else { "archive" })} {text}</span> }
						})
				}}
			</div>
			<button
				class="server-connect"
				aria-label=move || {
					if is_open() {
						t!("Open {0}", 0 = name)
					} else if is_down() {
						t!("Retry {0}", 0 = name)
					} else {
						format!("{} {name}", t!("Connect to"))
					}
				}
				on:click=move |ev| {
					ev.stop_propagation();
					actions.connect.run(ConnectRequest::quick(it.get_value()));
				}
			>
				{move || if is_open() { t!("Open") } else if is_down() { t!("Retry") } else { t!("Connect") }}
			</button>
		</article>
	}
}
