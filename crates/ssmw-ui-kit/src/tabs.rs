//! Tabs: one stop for the Tab key, and the arrows go from tab to tab.

use leptos::ev::KeyboardEvent;
use leptos::wasm_bindgen::JsCast as _;
use web_sys::{Element, HtmlElement};

use crate::i18n::toward;

fn tabs_beside(tab: &Element) -> Vec<HtmlElement> {
	// `data-tabs`: around tabs with buttons between them, whose list stands beside them.
	let list = tab.closest("[role=tablist], [data-tabs]").ok().flatten();
	let Some(all) = list.and_then(|list| list.query_selector_all("[role=tab]").ok()) else {
		return Vec::new();
	};
	(0..all.length()).filter_map(|i| all.item(i)?.dyn_into().ok()).collect()
}

/// The tab an arrow, Home or End leads to, around the ends. `key` as read from left to right.
fn next(key: &str, here: usize, count: usize) -> Option<usize> {
	Some(match key {
		"ArrowLeft" => (here + count - 1) % count,
		"ArrowRight" => (here + 1) % count,
		"Home" => 0,
		"End" => count - 1,
		_ => return None,
	})
}

/// The keys of an element with `role="tablist"` (or of its tabs): arrows, Home and End choose another tab and focus it.
/// Give only the chosen tab `tabindex="0"`, the others `-1`.
pub fn tab_keys(ev: &KeyboardEvent) {
	// Alt+arrows go back and forward in a browser.
	if ev.alt_key() || ev.ctrl_key() || ev.meta_key() || ev.shift_key() {
		return;
	}
	let Some(tab) = ev
		.target()
		.and_then(|t| t.dyn_into::<Element>().ok())
		.filter(|t| t.get_attribute("role").as_deref() == Some("tab"))
	else {
		return;
	};
	let all = tabs_beside(&tab);
	let here = all.iter().position(|t| t.is_same_node(Some(&tab)));
	let Some(chosen) = here.and_then(|here| all.get(next(toward(&ev.key()), here, all.len())?)) else {
		return;
	};
	ev.prevent_default();
	let _ = chosen.focus();
	chosen.click();
}

#[cfg(test)]
mod tests {
	use super::next;

	#[test]
	fn arrows_go_around_the_ends() {
		assert_eq!(next("ArrowRight", 2, 3), Some(0));
		assert_eq!(next("ArrowLeft", 0, 3), Some(2));
		assert_eq!(next("ArrowRight", 0, 3), Some(1));
		assert_eq!(next("End", 0, 3), Some(2));
		assert_eq!(next("Home", 2, 3), Some(0));
		assert_eq!(next("Enter", 1, 3), None);
	}
}
