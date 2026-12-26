//! Focus for what just appeared. The `autofocus` attribute works once per page: browsers ignore it on everything that
//! is added later, so dialogs and cell editors use these directives instead (`<input use:takes_focus />`).

use leptos::wasm_bindgen::JsCast as _;
use leptos::web_sys::{Element, HtmlElement};

/// What has the focus, also inside a shadow root (the SQL editor lives in one).
pub fn focused() -> Option<HtmlElement> {
	let mut active = leptos::prelude::document().active_element()?;
	while let Some(inner) = active.shadow_root().and_then(|root| root.active_element()) {
		active = inner;
	}
	active.dyn_into().ok()
}

/// Gives the focus back to what had it, when it is still on the page.
pub fn refocus(el: Option<HtmlElement>) {
	if let Some(el) = el.filter(|el| el.is_connected()) {
		let _ = el.focus();
	}
}

/// The element gets the focus as soon as it is on the page.
pub fn takes_focus(el: Element) {
	// Directives run before the element is in the document.
	leptos::leptos_dom::helpers::queue_microtask(move || {
		if let Some(el) = el.dyn_ref::<HtmlElement>() {
			let _ = el.focus();
		}
	});
}

/// As [`takes_focus`], when `yes`: for the first of a list.
pub fn takes_focus_if(el: Element, yes: bool) {
	if yes {
		takes_focus(el);
	}
}

/// Keys of a focusable row in a list or table: the arrows go to its neighbours, Enter and Space to `activate`.
pub fn row_keys(ev: &leptos::ev::KeyboardEvent, activate: impl FnOnce()) {
	let row = ev.current_target().and_then(|t| t.dyn_into::<Element>().ok());
	let next = match ev.key().as_str() {
		"ArrowDown" => row.and_then(|r| r.next_element_sibling()),
		"ArrowUp" => row.and_then(|r| r.previous_element_sibling()),
		"Enter" | " " => {
			ev.prevent_default();
			activate();
			return;
		}
		_ => return,
	};
	ev.prevent_default();
	refocus(next.and_then(|n| n.dyn_into().ok()));
}
