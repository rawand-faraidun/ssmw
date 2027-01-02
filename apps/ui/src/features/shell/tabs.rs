//! The tabs of the open servers, and those of a workspace's windows, in one group or in two beside each other. A tab can be dragged along the others,
//! into the other group, or onto the part of the page where the second group shall be (lazy chunk).

use leptos::html;
use leptos::prelude::*;
use ssmw_ui_kit::{icon, rtl};
use wasm_bindgen::JsCast;

use crate::documents::{Documents, HOME, InHand};
use crate::features::shell::menubar::{OpenMenu, Top, open_under};
use crate::layout::ShareSplitter;
use crate::settings::use_settings;
use crate::workspace::{OpenServers, custom_color, disconnect, environment_badge, environment_class};

/// Pixels the pointer goes before a press on a tab is a drag.
const DRAG_FROM: f64 = 6.0;

/// Where a dragged tab would go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
	/// Beside another tab: before or after it.
	Tab(u32, bool),
	/// At the end of a group: the first, or the second.
	Group(bool),
	Beside,
	Below,
	Back,
}

impl Target {
	/// What is under the pointer.
	fn at(x: f64, y: f64) -> Option<Self> {
		#[allow(clippy::cast_possible_truncation, reason = "pixels of the page")]
		let el = document().element_from_point(x as f32, y as f32)?;
		let el = el.closest("[data-tab], [data-zone]").ok().flatten()?;
		if let Some(id) = el.get_attribute("data-tab").and_then(|id| id.parse().ok()) {
			let rect = el.get_bounding_client_rect();
			let second_half = x > f64::midpoint(rect.left(), rect.right());
			return Some(Self::Tab(id, second_half != rtl()));
		}
		Some(match el.get_attribute("data-zone")?.as_str() {
			"first" => Self::Group(false),
			"second" => Self::Group(true),
			"beside" => Self::Beside,
			"below" => Self::Below,
			_ => Self::Back,
		})
	}

	fn drop(self, docs: Documents, id: u32) {
		let into = |second: bool| {
			if docs.aside.with_untracked(|a| a.contains(&id)) == second {
				docs.active.set(id);
			} else if second {
				docs.put_aside(id, docs.below.get_untracked());
			} else {
				docs.put_back(id);
			}
		};
		match self {
			Self::Tab(other, _) if other == id => {}
			Self::Tab(other, after) => {
				into(docs.aside.with_untracked(|a| a.contains(&other)));
				docs.place(id, other, after);
			}
			Self::Group(second) => into(second),
			Self::Beside => docs.put_aside(id, false),
			Self::Below => docs.put_aside(id, true),
			Self::Back => into(false),
		}
	}
}

/// Arrows, Home and End go from tab to tab ([`ssmw_ui_kit::tab_keys`]); Delete closes the one with the focus.
fn tab_keys(ev: &leptos::ev::KeyboardEvent) {
	if ev.key() != "Delete" {
		ssmw_ui_kit::tab_keys(ev);
		return;
	}
	if let Some(close) = ev
		.target()
		.and_then(|t| t.dyn_into::<web_sys::Element>().ok())
		.and_then(|tab| tab.parent_element())
		.and_then(|w| w.query_selector(".tab-close").ok().flatten())
		.and_then(|c| c.dyn_into::<web_sys::HtmlElement>().ok())
	{
		ev.prevent_default();
		close.click();
	}
}

/// The tabs of both groups, what is between them, and where a dragged one can go.
#[component]
pub(crate) fn WindowTabs(docs: Documents, new_query: Callback<()>, can_query: bool) -> impl IntoView {
	let layout = use_settings().layout;
	// Where a dragged tab would go.
	let over = RwSignal::new(None);
	view! {
		<DocumentTabs docs=docs second=false over=over new_query=new_query can_query=can_query />
		<Show when=move || docs.other.with(Option::is_some)>
			<ShareSplitter
				share=layout.group_share
				below=docs.below
				label=t!("Resize the two groups of windows")
				fixed=85.0
			/>
			<DocumentTabs docs=docs second=true over=over new_query=new_query can_query=can_query />
		</Show>
		<Show when=move || docs.dragged().is_some()>
			<DropZones docs=docs over=over />
		</Show>
	}
}

/// The tabs of the first or the second group. The servers page has none until another window opens there.
#[component]
fn DocumentTabs(
	docs: Documents,
	second: bool,
	over: RwSignal<Option<Target>>,
	new_query: Callback<()>,
	can_query: bool,
) -> impl IntoView {
	let here = move || {
		let current = docs.current.get();
		let all: Vec<_> = docs.docs.with(|d| {
			d.iter()
				.filter(|d| d.owner == current)
				.map(|d| (d.id, d.closable))
				.collect()
		});
		if current.is_none() && all.len() <= 1 {
			return Vec::new();
		}
		docs
			.aside
			.with(|aside| all.into_iter().filter(|(id, _)| aside.contains(id) == second).collect())
	};
	let new_here = move |_| {
		let used = docs.active.get_untracked();
		if docs.aside.with_untracked(|a| a.contains(&used)) != second
			&& let Some(front) = docs.other.get_untracked()
		{
			docs.active.set(front);
		}
		new_query.run(());
	};
	let owned = move || {
		let ids: Vec<String> = here().iter().map(|(id, _)| format!("doc-tab-{id}")).collect();
		ids.join(" ")
	};
	view! {
		<div
			class="tabs"
			data-tabs
			class:aside=second
			class:drop-here=move || over.get() == Some(Target::Group(second))
			data-zone=if second { "second" } else { "first" }
			hidden=move || here().is_empty()
		>
			// A list of tabs holds nothing else, and there are buttons between these: it names its tabs instead.
			<span
				class="visually-hidden"
				role="tablist"
				aria-label=if second { t!("Second group") } else { t!("Windows") }
				aria-owns=owned
			/>
			<For each=here key=|(id, _)| *id let:doc>
				<Tab docs=docs id=doc.0 closable=doc.1 over=over />
			</For>
			<Show when=move || can_query && docs.current.get().is_some()>
				<button
					class="icon-only"
					aria-label=t!("New Query")
					title=format!("{} ({})", t!("New Query on this server"), ssmw_ui_kit::key_label("Ctrl Alt N"))
					on:click=new_here
				>
					{icon("plus")}
				</button>
			</Show>
		</div>
	}
}

#[component]
fn Tab(docs: Documents, id: u32, closable: bool, over: RwSignal<Option<Target>>) -> impl IntoView {
	let kind = docs
		.docs
		.with_untracked(|d| d.iter().find(|x| x.id == id).map(|x| x.kind.icon()));
	let title = move || {
		docs.docs.with(|d| {
			d.iter()
				.find(|x| x.id == id)
				.map(|x| x.title.clone())
				.unwrap_or_default()
		})
	};
	let selected = move || docs.shows(id);
	let pinned = move || docs.pinned.with(|p| p.contains(&id));
	let open_menu = expect_context::<OpenMenu>();
	// Where the pointer went down.
	let from = StoredValue::new(None::<(f64, f64)>);
	let at = |ev: &leptos::ev::PointerEvent| (f64::from(ev.client_x()), f64::from(ev.client_y()));
	let down = move |ev: leptos::ev::PointerEvent| {
		// With a finger, the tabs scroll.
		if id == HOME || ev.button() != 0 || ev.pointer_type() == "touch" {
			return;
		}
		from.set_value(Some(at(&ev)));
		if let Some(tab) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
			let _ = tab.set_pointer_capture(ev.pointer_id());
		}
	};
	let moved = move |ev: leptos::ev::PointerEvent| {
		let Some((x, y)) = from.get_value() else {
			return;
		};
		let now = at(&ev);
		if untrack(|| docs.dragged()).is_none() {
			if (now.0 - x).hypot(now.1 - y) < DRAG_FROM {
				return;
			}
			docs.in_hand.set(Some((InHand::Dragged, id)));
		}
		let target = Target::at(now.0, now.1);
		if over.get_untracked() != target {
			over.set(target);
		}
	};
	let stop = move || {
		from.set_value(None);
		let target = over.get_untracked();
		untrack(|| docs.dragged())?;
		docs.in_hand.set(None);
		over.set(None);
		target
	};
	let up = move |_| {
		if let Some(target) = stop() {
			target.drop(docs, id);
		}
	};
	let keys = move |ev: leptos::ev::KeyboardEvent| {
		if ev.key() == "ContextMenu" || (ev.key() == "F10" && ev.shift_key()) {
			ev.prevent_default();
			open_under(open_menu.0, Top::Tab(id), ev.current_target());
			return;
		}
		tab_keys(&ev);
	};
	let marks = move || {
		let held = docs.open_transactions.with(|t| t.get(&id).copied().unwrap_or(0)) > 0;
		let rows = docs.held_rows.with(|h| h.get(&id).copied().unwrap_or(0));
		held.then(|| {
			view! {
				<span class="tab-count" title=t!("Changes held in an open transaction")>
					{if rows == 0 { "!".to_owned() } else { rows.to_string() }}
				</span>
			}
		})
	};
	view! {
		<div
			class="tab"
			class:is-active=selected
			class:is-used=move || docs.active.get() == id
			class:is-dragged=move || docs.dragged() == Some(id)
			class:drop-before=move || over.get() == Some(Target::Tab(id, false))
			class:drop-after=move || over.get() == Some(Target::Tab(id, true))
			data-tab=id
			on:contextmenu=move |ev| open_menu.at(Top::Tab(id), &ev)
			// The middle button closes, as in a browser.
			on:auxclick=move |ev| {
				if closable && ev.button() == 1 {
					docs.request_close(id);
				}
			}
		>
			<Show
				when=move || docs.in_hand.get() == Some((InHand::Renamed, id))
				fallback=move || {
					view! {
						<button
							role="tab"
							id=format!("doc-tab-{id}")
							aria-controls=format!("doc-panel-{id}")
							title=title
							tabindex=move || if selected() { "0" } else { "-1" }
							aria-selected=move || selected().to_string()
							on:click=move |_| docs.active.set(id)
							on:dblclick=move |_| {
								if closable {
									docs.in_hand.set(Some((InHand::Renamed, id)));
								}
							}
							on:keydown=keys
							on:pointerdown=down
							on:pointermove=moved
							on:pointerup=up
							on:pointercancel=move |_| {
								stop();
							}
						>
							{kind.map(icon)}
							<span class="tab-name">{title}</span>
							{move || {
								docs
									.unsaved
									.with(|u| u.contains(&id))
									.then(|| view! { <span class="tab-unsaved" title=t!("Not saved") aria-label=t!("not saved") /> })
							}}
							{marks}
						</button>
					}
				}
			>
				<RenameTab docs=docs id=id />
			</Show>
			<Show when=pinned>
				<button class="tab-pin" tabindex="-1" title=t!("Let the tab go") on:click=move |_| docs.toggle_pin(id)>
					{icon("pin")}
				</button>
			</Show>
			<Show when=move || closable && !pinned()>
				<button
					class="tab-close"
					tabindex="-1"
					aria-label=move || t!("Close {0}", 0 = title())
					on:click=move |_| docs.request_close(id)
				>
					{icon("x")}
				</button>
			</Show>
		</div>
	}
}

/// Another name for a tab, typed in its place: Enter keeps it, Escape doesn't.
#[component]
fn RenameTab(docs: Documents, id: u32) -> impl IntoView {
	let name = docs
		.docs
		.with_untracked(|d| d.iter().find(|d| d.id == id).map(|d| d.title.clone()))
		.unwrap_or_default();
	let field = NodeRef::<html::Input>::new();
	field.on_load(|input| {
		let _ = input.focus();
		input.select();
	});
	let done = move |keep: bool| {
		// Leaving the field comes after Enter and Escape too.
		if docs.in_hand.get_untracked() != Some((InHand::Renamed, id)) {
			return;
		}
		let new = field.get_untracked().map(|i| i.value()).unwrap_or_default();
		docs.in_hand.set(None);
		let new: String = new.trim().chars().take(120).collect();
		if keep && !new.is_empty() {
			docs.rename(id, new);
		}
		// Its tab is there again in a moment. Not in the next frame: a window that is covered draws none.
		set_timeout(
			move || {
				let tab = document().get_element_by_id(&format!("doc-tab-{id}"));
				ssmw_ui_kit::refocus(tab.and_then(|t| t.dyn_into().ok()));
			},
			std::time::Duration::ZERO,
		);
	};
	view! {
		<input
			node_ref=field
			class="tab-rename"
			aria-label=t!("Name of the tab")
			value=name
			on:blur=move |_| done(true)
			on:keydown=move |ev| {
				ev.stop_propagation();
				match ev.key().as_str() {
					"Enter" => done(true),
					"Escape" => done(false),
					_ => {}
				}
			}
		/>
	}
}

/// While a tab is dragged: the parts of the page it can be dropped on.
#[component]
fn DropZones(docs: Documents, over: RwSignal<Option<Target>>) -> impl IntoView {
	let keys = window_event_listener(leptos::ev::keydown, move |ev| {
		if ev.key() == "Escape" {
			ev.prevent_default();
			docs.in_hand.set(None);
			over.set(None);
		}
	});
	on_cleanup(move || keys.remove());
	let aside = untrack(|| docs.dragged()).is_some_and(|id| docs.aside.with_untracked(|a| a.contains(&id)));
	let zone = move |name: &'static str, target: Target, glyph: &'static str, text: &'static str| {
		view! {
			<div class=format!("drop-zone {name}") class:over=move || over.get() == Some(target) data-zone=name>
				{icon(glyph)}
				{text}
			</div>
		}
	};
	view! {
		<div class="drop-zones" aria-hidden="true">
			{aside.then(|| zone("back", Target::Back, "undo-2", t!("Back to the others")))}
			{zone("beside", Target::Beside, "columns-2", t!("To the side"))}
			{zone("below", Target::Below, "rows-3", t!("Below"))}
		</div>
	}
}

fn workspace_tab_id(owner: Option<ssmw_protocol::ConnectionId>) -> String {
	owner.map_or_else(|| "ws-tab-home".to_owned(), |c| format!("ws-tab-{c}"))
}

/// The Connections home, then one tab per open server (environment-colored and labelled), closing = disconnecting.
#[component]
pub(crate) fn WorkspaceTabs(docs: Documents, open: OpenServers) -> impl IntoView {
	let link = crate::connection::use_link();
	let owned = move || {
		let mut ids = vec![workspace_tab_id(None)];
		ids.extend(open.get().iter().map(|s| workspace_tab_id(Some(s.connection))));
		ids.join(" ")
	};
	view! {
		<div class="workspace-tabs" data-tabs>
			<span class="visually-hidden" role="tablist" aria-label=t!("Servers") aria-owns=owned />
			<div class="workspace-tab" class:is-active=move || docs.current.get().is_none()>
				<button
					role="tab"
					id=workspace_tab_id(None)
					tabindex=move || if docs.current.get().is_none() { "0" } else { "-1" }
					aria-selected=move || docs.current.get().is_none().to_string()
					on:click=move |_| docs.switch(None)
					on:keydown=move |ev| tab_keys(&ev)
				>
					{icon("server")}
					{t!("Servers")}
				</button>
			</div>
			<For each=move || open.get() key=|s| s.connection let:server>
				{
					let connection = server.connection;
					let title = format!("{} ({}, {})", server.name, server.info.product_name(), server.login);
					let duplicates = move || open.with(|o| o.iter().filter(|s| s.server == server.server).count() > 1);
					let (name, login) = (server.name.clone(), server.login.clone());
					let label = move || {
						if duplicates() { t!("{name} · {login}", name = name, login = login) } else { name.clone() }
					};
					let badge = environment_badge(server.environment);
					let close_label = t!("Disconnect {0}", 0 = server.name);
					let selected = move || docs.current.get() == Some(connection);
					view! {
						<div
							class=format!("workspace-tab {}", environment_class(server.environment))
							class:is-active=selected
							style=("--env", custom_color(server.environment))
						>
							<button
								role="tab"
								id=workspace_tab_id(Some(connection))
								title=title
								tabindex=move || if selected() { "0" } else { "-1" }
								aria-selected=move || selected().to_string()
								on:click=move |_| docs.switch(Some(connection))
								on:keydown=move |ev| tab_keys(&ev)
							>
								{(!badge.is_empty())
									.then(|| {
										view! {
											<span class="env-badge">{badge}</span>
											" "
										}
									})}
								{label}
							</button>
							<button
								class="tab-close"
								tabindex="-1"
								aria-label=close_label
								title=t!("Disconnect (Delete on the tab)")
								on:click=move |_| disconnect(link, open, docs, connection)
							>
								{icon("x")}
							</button>
						</div>
					}
				}
			</For>
		</div>
	}
}
