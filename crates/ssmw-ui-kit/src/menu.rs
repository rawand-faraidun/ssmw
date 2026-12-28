//! Menus: the menu bar's, context menus and their submenus. A menu takes a list of [`MenuItem`]s and where to open;
//! arrow keys, Home / End, the first letter, Enter and Escape work in it, and focus goes back where it was.

use std::borrow::Cow;

use leptos::html;
use leptos::prelude::*;
use web_sys::wasm_bindgen::{JsCast, JsValue};

use crate::i18n::{rtl, start_edge, toward};
use crate::icon::icon;

/// One line of a menu.
#[derive(Debug, Clone)]
pub enum MenuItem {
	Action {
		icon: &'static str,
		label: String,
		/// What the app calls the command, for keys and buttons of the user's own (empty: it can't have any).
		id: &'static str,
		/// The shortcut shown at the end of the line (empty: none).
		keys: Cow<'static, str>,
		run: Callback<()>,
		disabled: bool,
		/// Deletes or stops something.
		danger: bool,
		/// `Some`: the item switches something, on or off now.
		checked: Option<bool>,
	},
	Sub {
		icon: &'static str,
		label: String,
		items: Vec<MenuItem>,
	},
	Rule,
}

impl MenuItem {
	pub fn new(icon: &'static str, label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
		Self::Action {
			icon,
			label: label.into(),
			id: "",
			keys: Cow::Borrowed(""),
			run: Callback::new(move |()| run()),
			disabled: false,
			danger: false,
			checked: None,
		}
	}

	pub fn sub(icon: &'static str, label: impl Into<String>, items: Vec<Self>) -> Self {
		Self::Sub {
			icon,
			label: label.into(),
			items,
		}
	}

	#[must_use]
	pub fn keys(mut self, text: impl Into<Cow<'static, str>>) -> Self {
		if let Self::Action { keys, .. } = &mut self {
			*keys = text.into();
		}
		self
	}

	/// Names the command.
	#[must_use]
	pub fn id(mut self, name: &'static str) -> Self {
		if let Self::Action { id, .. } = &mut self {
			*id = name;
		}
		self
	}

	#[must_use]
	pub fn enabled(mut self, on: bool) -> Self {
		if let Self::Action { disabled, .. } = &mut self {
			*disabled = !on;
		}
		self
	}

	#[must_use]
	pub fn danger(mut self) -> Self {
		if let Self::Action { danger, .. } = &mut self {
			*danger = true;
		}
		self
	}

	#[must_use]
	pub fn checked(mut self, on: bool) -> Self {
		if let Self::Action { checked, .. } = &mut self {
			*checked = Some(on);
		}
		self
	}
}

/// Removes rules that separate nothing (first, last or doubled): conditional groups leave them behind.
fn tidy(items: Vec<MenuItem>) -> Vec<MenuItem> {
	let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
	for item in items {
		if matches!(item, MenuItem::Rule) && out.last().is_none_or(|last| matches!(last, MenuItem::Rule)) {
			continue;
		}
		out.push(item);
	}
	if matches!(out.last(), Some(MenuItem::Rule)) {
		out.pop();
	}
	out
}

/// Moves `at` so a box of `size` stays inside `room` (with a small margin), never before the start.
fn fit(at: f64, size: f64, room: f64) -> f64 {
	(room - size - 8.0).min(at).max(8.0)
}

fn focusable_items(menu: &web_sys::Element) -> Vec<web_sys::HtmlElement> {
	let Ok(list) = menu.query_selector_all("[role^=menuitem]:not(:disabled)") else {
		return Vec::new();
	};
	(0..list.length())
		.filter_map(|i| list.item(i)?.dyn_into::<web_sys::HtmlElement>().ok())
		.collect()
}

/// A menu at `at` (client pixels). `on_close` removes it (its owner stops rendering it); choosing an item closes it
/// first, then runs the item. `runs`: the statement the first item runs, shown at the bottom.
#[component]
pub fn Menu(
	items: Vec<MenuItem>,
	at: (f64, f64),
	#[prop(into)] label: String,
	on_close: Callback<()>,
	#[prop(optional_no_strip)] runs: Option<String>,
	/// The id of the button it belongs to, which gets the focus when the menu closes (otherwise what had it before).
	#[prop(optional)]
	button: Option<String>,
	/// A menu of a menu bar: what Left (-1) and Right (1) do.
	#[prop(optional)]
	on_side: Option<Callback<i32>>,
) -> impl IntoView {
	let asker = StoredValue::new_local(crate::focused());
	let close = move || {
		let asker = asker.try_update_value(Option::take).flatten();
		let button = button
			.as_deref()
			.and_then(|id| document().get_element_by_id(id))
			.and_then(|b| b.dyn_into().ok());
		on_close.run(());
		crate::refocus(button.or(asker));
	};
	let close = Callback::new(move |()| close());
	let chosen = Callback::new(move |run: Callback<()>| {
		close.run(());
		run.run(());
	});
	view! {
		<div
			class="menu-backdrop"
			on:click=move |_| close.run(())
			on:contextmenu=move |ev| {
				ev.prevent_default();
				close.run(());
			}
		/>
		<MenuList
			items=items
			at=at
			flip=None
			focus=true
			label=label
			on_side=on_side
			on_close=close
			on_chosen=chosen
			runs=runs
		/>
	}
}

/// The open submenu.
#[derive(Clone)]
struct Opened {
	/// The line it belongs to.
	line: usize,
	at: (f64, f64),
	/// Where it ends when there is no room after its parent.
	flip: f64,
	label: String,
	items: Vec<MenuItem>,
	/// Opened with the keyboard or a click: the focus goes into it. Passing over a line only shows it.
	focus: bool,
}

/// One open list, from `at` on: to the right of it, or to its left in a page from right to left. `flip`: for a submenu
/// that has no room after its parent, the x where it must end instead.
#[component]
fn MenuList(
	items: Vec<MenuItem>,
	at: (f64, f64),
	flip: Option<f64>,
	focus: bool,
	label: String,
	#[prop(optional_no_strip)] on_side: Option<Callback<i32>>,
	on_close: Callback<()>,
	on_chosen: Callback<Callback<()>>,
	#[prop(optional_no_strip)] runs: Option<String>,
) -> impl IntoView {
	let list = NodeRef::<html::Div>::new();
	let place = RwSignal::new(at);
	let sub = RwSignal::new(None::<Opened>);
	// The line the submenu belongs to: focus returns there.
	let opener = StoredValue::new_local(None::<web_sys::HtmlElement>);
	list.on_load(move |el| {
		let rect = el.get_bounding_client_rect();
		let size = |v: Result<JsValue, JsValue>| v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
		let (room_w, room_h) = (size(window().inner_width()), size(window().inner_height()));
		let x = match flip {
			Some(end) if rtl() && at.0 - rect.width() < 8.0 => fit(end, rect.width(), room_w),
			_ if rtl() => fit(at.0 - rect.width(), rect.width(), room_w),
			Some(end) if at.0 + rect.width() + 8.0 > room_w => (end - rect.width()).max(8.0),
			_ => fit(at.0, rect.width(), room_w),
		};
		place.set((x, fit(at.1, rect.height(), room_h)));
		if focus {
			let _ = focusable_items(&el)
				.first()
				.map_or_else(|| el.focus(), web_sys::HtmlElement::focus);
		}
	});
	let keys = move |ev: leptos::ev::KeyboardEvent| {
		let Some(el) = list.get_untracked() else { return };
		let all = focusable_items(&el);
		let here = document()
			.active_element()
			.and_then(|active| all.iter().position(|item| **item == active));
		let key = ev.key();
		let key = toward(&key);
		let next = match (key, here) {
			("ArrowDown", Some(i)) => (i + 1) % all.len(),
			("ArrowUp", Some(i)) => (i + all.len() - 1) % all.len(),
			("Home" | "ArrowDown", _) => 0,
			("End" | "ArrowUp", _) => all.len().saturating_sub(1),
			("Escape" | "ArrowLeft", _) if key == "Escape" || flip.is_some() => {
				ev.prevent_default();
				ev.stop_propagation();
				on_close.run(());
				return;
			}
			("ArrowLeft" | "ArrowRight", _) if on_side.is_some() => {
				ev.prevent_default();
				ev.stop_propagation();
				if let Some(go) = on_side {
					go.run(if key == "ArrowLeft" { -1 } else { 1 });
				}
				return;
			}
			("Tab", _) => {
				ev.prevent_default();
				return;
			}
			// A letter goes to the next line starting with it.
			(letter, _) if letter.chars().count() == 1 && letter != " " && !ev.ctrl_key() && !ev.meta_key() => {
				let letter = letter.to_lowercase();
				let from = here.map_or(0, |i| i + 1);
				let found = (0..all.len()).map(|step| (from + step) % all.len()).find(|&i| {
					all[i]
						.text_content()
						.is_some_and(|t| t.trim_start().to_lowercase().starts_with(&letter))
				});
				match found {
					Some(i) => i,
					None => return,
				}
			}
			_ => return,
		};
		ev.prevent_default();
		ev.stop_propagation();
		if let Some(item) = all.get(next) {
			let _ = item.focus();
		}
	};
	let open_sub =
		move |line: usize, target: Option<web_sys::EventTarget>, focus: bool, label: &str, items: &[MenuItem]| {
			if sub.with_untracked(|s| s.as_ref().is_some_and(|s| s.line == line && (s.focus || !focus))) {
				return;
			}
			let Some(el) = target.and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) else {
				return;
			};
			let rect = el.get_bounding_client_rect();
			sub.set(Some(Opened {
				line,
				at: (
					if rtl() { rect.left() + 2.0 } else { rect.right() - 2.0 },
					rect.top() - 7.0,
				),
				flip: start_edge(&rect, 2.0),
				label: label.to_owned(),
				items: items.to_vec(),
				focus,
			}));
			opener.set_value(Some(el));
		};
	// The line under the pointer has the focus, so the keys go on from there.
	let point = |ev: &leptos::ev::MouseEvent| {
		if let Some(line) = ev
			.current_target()
			.and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
		{
			let _ = line.focus();
		}
	};
	let lines = tidy(items)
		.into_iter()
		.enumerate()
		.map(|(index, item)| match item {
			MenuItem::Rule => view! { <hr /> }.into_any(),
			MenuItem::Action {
				icon: name,
				label,
				keys,
				run,
				disabled,
				danger,
				checked,
				..
			} => {
				let shown = if checked == Some(true) { "check" } else { name };
				view! {
					<button
						type="button"
						role=if checked.is_some() { "menuitemcheckbox" } else { "menuitem" }
						aria-checked=checked.map(|on| on.to_string())
						class:destructive=danger
						disabled=disabled
						tabindex="-1"
						on:mouseenter=move |ev| {
							point(&ev);
							sub.set(None);
						}
						on:click=move |ev| {
							ev.stop_propagation();
							on_chosen.run(run);
						}
					>
						{icon(shown)}
						{label}
						{(!keys.is_empty())
							.then(|| {
								view! {
									<span class="menu-keys" aria-hidden="true">
										{crate::key_label(&keys)}
									</span>
								}
							})}
					</button>
				}
				.into_any()
			}
			MenuItem::Sub {
				icon: name,
				label,
				items,
			} => {
				let items = StoredValue::new(items);
				let title = StoredValue::new(label.clone());
				let open = move |target: Option<web_sys::EventTarget>, focus: bool| {
					items.with_value(|i| title.with_value(|t| open_sub(index, target, focus, t, i)));
				};
				view! {
					<button
						type="button"
						role="menuitem"
						aria-haspopup="menu"
						aria-expanded=move || sub.with(|s| s.as_ref().is_some_and(|s| s.line == index)).to_string()
						tabindex="-1"
						on:mouseenter=move |ev| {
							point(&ev);
							open(ev.current_target(), false);
						}
						on:click=move |ev| {
							ev.stop_propagation();
							open(ev.current_target(), true);
						}
						on:keydown=move |ev| {
							if toward(&ev.key()) == "ArrowRight" {
								ev.prevent_default();
								ev.stop_propagation();
								open(ev.current_target(), true);
							}
						}
					>
						{icon(name)}
						{label}
						<span class="menu-keys" aria-hidden="true">
							{icon("chevron-right")}
						</span>
					</button>
				}
				.into_any()
			}
		})
		.collect_view();
	view! {
		<div
			class="context-menu"
			role="menu"
			aria-label=label
			tabindex="-1"
			node_ref=list
			style:left=move || format!("{}px", place.get().0)
			style:top=move || format!("{}px", place.get().1)
			on:click=|ev| ev.stop_propagation()
			on:keydown=keys
		>
			{lines}
			{runs
				.map(|sql| {
					view! { <div class="menu-runs">{t!("Runs:")} <code>{sql}</code></div> }
				})}
		</div>
		{move || {
			sub
				.get()
				.map(|opened| {
					let back = Callback::new(move |()| {
						sub.set(None);
						opener
							.with_value(|o| {
								if let Some(line) = o {
									let _ = line.focus();
								}
							});
					});
					view! {
						<MenuList
							items=opened.items
							at=opened.at
							flip=Some(opened.flip)
							focus=opened.focus
							label=opened.label
							on_close=back
							on_chosen=on_chosen
							runs=None
						/>
					}
						.into_any()
				})
		}}
	}
}

#[cfg(test)]
mod tests {
	use super::{MenuItem, fit, tidy};

	fn shape(items: Vec<MenuItem>) -> String {
		tidy(items)
			.iter()
			.map(|i| if matches!(i, MenuItem::Rule) { '-' } else { 'x' })
			.collect()
	}

	#[test]
	fn rules_only_between_items() {
		let x = || MenuItem::sub("", "x", Vec::new());
		let r = || MenuItem::Rule;
		assert_eq!(shape(vec![r(), x(), r(), r(), x(), x(), r()]), "x-xx");
		assert_eq!(shape(vec![r(), r()]), "");
	}

	#[test]
	fn a_menu_stays_on_screen() {
		assert!((fit(100.0, 200.0, 1000.0) - 100.0).abs() < f64::EPSILON);
		assert!((fit(900.0, 200.0, 1000.0) - 792.0).abs() < f64::EPSILON);
		assert!((fit(900.0, 2000.0, 1000.0) - 8.0).abs() < f64::EPSILON);
	}
}
