//! Icons and the SSMW mark. An icon is a Lucide shape drawn as a CSS mask in the text's color
//! (`apps/ui/styles/icons.css`); it is decoration, the label next to it (or an `aria-label`) says what it means.

use leptos::prelude::*;

/// The icon `name` (`"play"`, `"table-2"`, …; the list is in `styles/icons.mjs`).
pub fn icon(name: &str) -> AnyView {
	view! { <i class=format!("i i-{name}") aria-hidden="true" /> }.into_any()
}

/// The mark: eight pages stacked in an S. While `filling`, they fill in order — something is running.
#[component]
pub fn Mark(#[prop(into, optional)] filling: Signal<bool>) -> impl IntoView {
	view! {
		<span class="mark" class:filling=filling aria-hidden="true">
			{(0..8).map(|_| view! { <i /> }).collect_view()}
		</span>
	}
}
