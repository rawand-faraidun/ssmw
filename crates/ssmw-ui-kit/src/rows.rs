//! Rows of a list that is read again and again.

use std::hash::Hash;

use leptos::leptos_dom::helpers::request_animation_frame;
use leptos::prelude::*;

use crate::focus::{focused, refocus};

/// Rows that keep their elements across refreshes, and with them the focus and the screen reader's place, as long as
/// their `key` is in the list. `row` gets its value as a signal: put `move || …` around what may change.
#[component]
pub fn KeyedRows<T, K, V>(
	#[prop(into)] rows: Signal<Vec<T>>,
	key: fn(&T) -> K,
	row: impl Fn(Memo<T>) -> V + Clone + Send + Sync + 'static,
) -> impl IntoView
where
	T: Clone + PartialEq + Send + Sync + 'static,
	K: Clone + Eq + Hash + Send + Sync + 'static,
	V: IntoView + 'static,
{
	let rows = Memo::new(move |_| rows.get());
	let keys = move || {
		// A row that changes its place leaves the page for a moment, and the focus goes with it.
		let before = StoredValue::new_local(focused());
		request_animation_frame(move || {
			let lost = document().active_element().is_none_or(|now| now.tag_name() == "BODY");
			let before = before.try_update_value(Option::take).flatten();
			if lost {
				refocus(before);
			}
		});
		rows.with(|all| all.iter().map(|item| (key(item), item.clone())).collect::<Vec<_>>())
	};
	view! {
		<For each=keys key=|(key, _)| key.clone() let((id, first))>
			{
				let now = Memo::new(move |last: Option<&T>| {
					rows
						.with(|all| all.iter().find(|item| key(item) == id).cloned())
						.or_else(|| last.cloned())
						.unwrap_or_else(|| first.clone())
				});
				row(now)
			}
		</For>
	}
}
