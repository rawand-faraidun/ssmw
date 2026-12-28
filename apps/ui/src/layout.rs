//! Resizable, collapsible side panes (Object Explorer, Properties). Kept with the user's settings on the server, and
//! in this browser too so the first paint has them.

use leptos::prelude::*;
use ssmw_domain::settings::PaneLayout;
use ssmw_ui_kit::{rtl, toward};

const KEY: &str = "ssmw.layout.v1";
const MIN: i32 = PaneLayout::MIN_WIDTH;
const MAX: i32 = PaneLayout::MAX_WIDTH;

/// Pane visibility and widths in CSS pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Layout {
	pub(crate) explorer: RwSignal<bool>,
	pub(crate) properties: RwSignal<bool>,
	pub(crate) explorer_width: RwSignal<i32>,
	pub(crate) properties_width: RwSignal<i32>,
	/// Query windows: the results are beside the script, and the script's part in percent.
	pub(crate) results_beside: RwSignal<bool>,
	pub(crate) script_share: RwSignal<u8>,
	/// The first group of windows, in percent, while there are two.
	pub(crate) group_share: RwSignal<u8>,
	/// A page that wants the whole window is in front: the panes step aside, unless asked for (`beside`).
	full_page: RwSignal<bool>,
	/// The panes asked for next to the full page in front: Object Explorer, Properties.
	beside: RwSignal<(bool, bool)>,
}

impl Layout {
	pub(crate) fn load() -> Self {
		// Format: "explorer,properties,explorerWidth,propertiesWidth,resultsBeside,scriptShare" — browser storage may be unavailable.
		let saved = crate::platform::recall(KEY).unwrap_or_default();
		let mut parts = saved.split(',');
		let flag = |p: Option<&str>, d: bool| p.filter(|v| !v.is_empty()).map_or(d, |v| v != "0");
		let width = |p: Option<&str>, d: i32| p.and_then(|v| v.parse().ok()).map_or(d, |w: i32| w.clamp(MIN, MAX));
		let defaults = PaneLayout::default();
		let layout = Self {
			explorer: RwSignal::new(flag(parts.next(), defaults.explorer)),
			properties: RwSignal::new(flag(parts.next(), defaults.properties)),
			explorer_width: RwSignal::new(width(parts.next(), defaults.explorer_width)),
			properties_width: RwSignal::new(width(parts.next(), defaults.properties_width)),
			results_beside: RwSignal::new(flag(parts.next(), defaults.results_beside)),
			script_share: RwSignal::new(
				parts
					.next()
					.and_then(|v| v.parse().ok())
					.map_or(defaults.script_share, clamp_share),
			),
			group_share: RwSignal::new(50),
			full_page: RwSignal::new(false),
			beside: RwSignal::new((false, false)),
		};
		Effect::new(move |_| {
			let text = format!(
				"{},{},{},{},{},{}",
				u8::from(layout.explorer.get()),
				u8::from(layout.properties.get()),
				layout.explorer_width.get(),
				layout.properties_width.get(),
				u8::from(layout.results_beside.get()),
				layout.script_share.get()
			);
			crate::platform::keep(KEY, &text);
		});
		layout
	}

	/// Another document came to the front.
	pub(crate) fn in_front(self, full_page: bool) {
		self.full_page.set(full_page);
		self.beside.set((false, false));
	}

	pub(crate) fn explorer_shown(self) -> bool {
		if self.full_page.get() {
			self.beside.get().0
		} else {
			self.explorer.get()
		}
	}

	pub(crate) fn properties_shown(self) -> bool {
		if self.full_page.get() {
			self.beside.get().1
		} else {
			self.properties.get()
		}
	}

	/// F8.
	pub(crate) fn toggle_explorer(self) {
		if self.full_page.get_untracked() {
			self.beside.update(|b| b.0 = !b.0);
		} else {
			self.explorer.update(|v| *v = !*v);
		}
	}

	/// Whether the window is wide enough for the Properties pane (narrower, the layout hides it, so F4 and its menu
	/// items would do nothing).
	pub(crate) fn properties_fit() -> bool {
		leptos::prelude::window()
			.match_media("(width >= 900px)")
			.ok()
			.flatten()
			.is_none_or(|m| m.matches())
	}

	/// F4.
	pub(crate) fn toggle_properties(self) {
		if self.full_page.get_untracked() {
			self.beside.update(|b| b.1 = !b.1);
		} else {
			self.properties.update(|v| *v = !*v);
		}
	}

	/// The panes as stored with the user's settings.
	pub(crate) fn get(self) -> PaneLayout {
		PaneLayout {
			explorer: self.explorer.get(),
			properties: self.properties.get(),
			explorer_width: self.explorer_width.get(),
			properties_width: self.properties_width.get(),
			results_beside: self.results_beside.get(),
			script_share: self.script_share.get(),
		}
	}

	pub(crate) fn set(self, panes: PaneLayout) {
		let panes = panes.clamped();
		self.explorer.set(panes.explorer);
		self.properties.set(panes.properties);
		self.explorer_width.set(panes.explorer_width);
		self.properties_width.set(panes.properties_width);
		self.results_beside.set(panes.results_beside);
		self.script_share.set(panes.script_share);
	}

	/// `grid-template-columns` of the shell: the rail, then the panes of a server's workspace.
	/// `explorer_right`: Object Explorer comes last instead of first.
	pub(crate) fn columns(self, in_server: bool, explorer_right: bool) -> String {
		let rem = |width: i32| crate::settings::rem(f64::from(width));
		let mut cols = vec!["var(--rail-w)".to_owned()];
		let explorer = in_server && self.explorer_shown();
		if explorer && !explorer_right {
			cols.push(format!("{} 0.05rem", rem(self.explorer_width.get())));
		}
		cols.push("minmax(0, 1fr)".to_owned());
		if in_server && self.properties_shown() {
			cols.push(format!("0.05rem {}", rem(self.properties_width.get())));
		}
		if explorer && explorer_right {
			cols.push(format!("0.05rem {}", rem(self.explorer_width.get())));
		}
		cols.join(" ")
	}
}

fn clamp_share(share: u8) -> u8 {
	share.clamp(*PaneLayout::SHARES.start(), *PaneLayout::SHARES.end())
}

/// The divider of two parts that share the room of its parent: `share` is the first part's, in percent. `below`: one
/// above the other. `fixed`: what of the room neither part has, in design pixels.
#[component]
pub(crate) fn ShareSplitter(
	share: RwSignal<u8>,
	#[prop(into)] below: Signal<bool>,
	#[prop(into)] label: String,
	#[prop(optional)] fixed: f64,
) -> impl IntoView {
	let unit = crate::settings::use_unit();
	let side = if rtl() { -1.0 } else { 1.0 };
	// Where the pointer went down, the share then, and the room in pixels.
	let start = StoredValue::new(None::<(f64, f64, f64)>);
	let at = move |ev: &leptos::ev::PointerEvent| {
		f64::from(if below.get_untracked() {
			ev.client_y()
		} else {
			ev.client_x()
		})
	};
	let down = move |ev: leptos::ev::PointerEvent| {
		let Some(el) = ev
			.target()
			.and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
		else {
			return;
		};
		if let Some(parent) = el.parent_element() {
			let room = parent.get_bounding_client_rect();
			let room = if below.get_untracked() {
				fixed.mul_add(-unit.get_untracked(), room.height())
			} else {
				room.width()
			};
			start.set_value(Some((at(&ev), f64::from(share.get_untracked()), room.max(1.0))));
		}
		let _ = el.set_pointer_capture(ev.pointer_id());
	};
	let mv = move |ev: leptos::ev::PointerEvent| {
		if let Some((from, had, room)) = start.get_value() {
			let side = if below.get_untracked() { 1.0 } else { side };
			#[allow(
				clippy::cast_possible_truncation,
				clippy::cast_sign_loss,
				reason = "clamped to 0..=100 first"
			)]
			let now = (side * (at(&ev) - from) / room)
				.mul_add(100.0, had)
				.round()
				.clamp(0.0, 100.0) as u8;
			let now = clamp_share(now);
			if share.get_untracked() != now {
				share.set(now);
			}
		}
	};
	let up = move |_| start.set_value(None);
	let key = move |ev: leptos::ev::KeyboardEvent| {
		let less = match (below.get_untracked(), toward(&ev.key())) {
			(true, "ArrowUp") | (false, "ArrowLeft") => true,
			(true, "ArrowDown") | (false, "ArrowRight") => false,
			_ => return,
		};
		ev.prevent_default();
		share.update(|s| *s = clamp_share(if less { s.saturating_sub(2) } else { *s + 2 }));
	};
	view! {
		<div
			class="splitter share"
			class:flat=below
			role="separator"
			aria-orientation=move || if below.get() { "horizontal" } else { "vertical" }
			aria-label=label
			tabindex="0"
			aria-valuemin=*PaneLayout::SHARES.start()
			aria-valuemax=*PaneLayout::SHARES.end()
			aria-valuenow=move || share.get()
			on:pointerdown=down
			on:pointermove=mv
			on:pointerup=up
			on:pointercancel=up
			on:keydown=key
			on:dblclick=move |_| share.set(50)
		/>
	}
}

/// A draggable, keyboard-adjustable divider. `sign` is +1 when dragging away from the start of the line grows the pane, -1 otherwise.
#[component]
pub(crate) fn Splitter(
	width: RwSignal<i32>,
	#[prop(into)] sign: Signal<i32>,
	#[prop(into)] label: String,
) -> impl IntoView {
	let unit = crate::settings::use_unit();
	let side = if rtl() { -1 } else { 1 };
	let start = StoredValue::new(None::<(i32, i32)>);
	let down = move |ev: leptos::ev::PointerEvent| {
		start.set_value(Some((ev.client_x(), width.get_untracked())));
		if let Some(el) = ev
			.target()
			.and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
		{
			let _ = el.set_pointer_capture(ev.pointer_id());
		}
	};
	let mv = move |ev: leptos::ev::PointerEvent| {
		if let Some((x0, w0)) = start.get_value() {
			#[allow(clippy::cast_possible_truncation, reason = "pixels on a screen")]
			let moved = side * (f64::from(ev.client_x() - x0) / unit.get_untracked()).round() as i32;
			width.set((w0 + sign.get_untracked() * moved).clamp(MIN, MAX));
		}
	};
	let up = move |_| start.set_value(None);
	let key = move |ev: leptos::ev::KeyboardEvent| {
		let step = match toward(&ev.key()) {
			"ArrowLeft" => -16 * sign.get_untracked(),
			"ArrowRight" => 16 * sign.get_untracked(),
			_ => return,
		};
		ev.prevent_default();
		width.update(|w| *w = (*w + step).clamp(MIN, MAX));
	};
	view! {
		<div
			class="splitter"
			class:before=move || sign.get() == -1
			role="separator"
			aria-orientation="vertical"
			aria-label=label
			tabindex="0"
			aria-valuemin=MIN
			aria-valuemax=MAX
			aria-valuenow=move || width.get()
			on:pointerdown=down
			on:pointermove=mv
			on:pointerup=up
			on:pointercancel=up
			on:keydown=key
		/>
	}
}
