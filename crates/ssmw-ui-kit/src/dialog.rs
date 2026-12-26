//! A modal dialog: it takes the focus, keeps Tab inside, closes on Escape (or a press outside it, when nothing is typed
//! in it), and gives the focus back to where it was.

use leptos::ev::KeyboardEvent;
use leptos::html;
use leptos::prelude::*;
use leptos::wasm_bindgen::JsCast as _;
use web_sys::HtmlElement;

use crate::focus::{focused, refocus};

const FOCUSABLE: &str = "a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), \
	textarea:not(:disabled), summary, [tabindex=\"0\"]";

fn focusable(dialog: &web_sys::Element) -> Vec<HtmlElement> {
	let Ok(list) = dialog.query_selector_all(FOCUSABLE) else {
		return Vec::new();
	};
	(0..list.length())
		.filter_map(|i| list.item(i)?.dyn_into::<HtmlElement>().ok())
		// What is folded away has no box.
		.filter(|el| el.offset_width() > 0)
		.collect()
}

/// `children` hold the title (`<h2>`), the body and the actions (`.modal-actions`), in a `<form>` or not. The first
/// control gets the focus unless one of them asks for it ([`crate::takes_focus`]).
#[component]
pub fn Dialog(
	#[prop(into)] label: String,
	/// Added to the dialog's classes, for its width.
	#[prop(optional)]
	class: &'static str,
	on_close: Callback<()>,
	children: Children,
) -> impl IntoView {
	let dialog = NodeRef::<html::Div>::new();
	let asker = StoredValue::new_local(focused());
	on_cleanup(move || refocus(asker.try_update_value(Option::take).flatten()));
	Effect::new(move |_| {
		let Some(el) = dialog.get() else { return };
		let inside = document()
			.active_element()
			.is_some_and(|active| el.contains(Some(&active)));
		if !inside && let Some(first) = focusable(&el).first() {
			let _ = first.focus();
		}
	});
	let outside = move |ev: leptos::ev::MouseEvent| {
		// The focus stays in the dialog, so its keys keep working.
		ev.prevent_default();
		let typed_in = dialog
			.get_untracked()
			.and_then(|el| el.query_selector("input, select, textarea").ok().flatten())
			.is_some();
		if !typed_in {
			on_close.run(());
		}
	};
	let keys = move |ev: KeyboardEvent| {
		// The shortcuts of the window underneath (F5, F8, …) are not for the dialog.
		ev.stop_propagation();
		match ev.key().as_str() {
			"Escape" => {
				ev.prevent_default();
				on_close.run(());
			}
			"Tab" => {
				let Some(el) = dialog.get_untracked() else { return };
				let all = focusable(&el);
				let here = document()
					.active_element()
					.and_then(|active| all.iter().position(|item| **item == active));
				let wrapped = match (here, ev.shift_key()) {
					(None | Some(0), true) => all.last(),
					(None, false) => all.first(),
					(Some(i), false) if i + 1 == all.len() => all.first(),
					_ => None,
				};
				if let Some(next) = wrapped {
					ev.prevent_default();
					let _ = next.focus();
				}
			}
			_ => {}
		}
	};
	view! {
		// Pressed rather than clicked: selecting text in the dialog may end outside it.
		<div class="modal-backdrop" on:mousedown=outside>
			<div
				node_ref=dialog
				class=format!("modal {class}")
				role="dialog"
				aria-modal="true"
				aria-label=label
				// A press on its text focuses the dialog, not the page behind it.
				tabindex="-1"
				on:mousedown=|ev| ev.stop_propagation()
				on:keydown=keys
			>
				{children()}
			</div>
		</div>
	}
}
