//! What the pages of this module look alike in.

use leptos::prelude::*;

use crate::features::query::results::thousands;

/// How far the work is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Progress {
	pub(super) what: String,
	pub(super) done: u64,
	/// 0: nobody knows.
	pub(super) total: u64,
}

pub(super) fn progress_view(p: Progress) -> AnyView {
	if p.total == 0 {
		return view! {
			<label class="run-progress">
				<span>{p.what} " " <span class="hint">{thousands(p.done)}</span></span>
				<progress />
			</label>
		}
		.into_any();
	}
	view! {
		<label class="run-progress">
			<span>{p.what} " " <span class="hint">{thousands(p.done)} " / " {thousands(p.total)}</span></span>
			<progress max=p.total.to_string() value=p.done.to_string() />
		</label>
	}
	.into_any()
}

/// One of a few, side by side.
pub(super) fn radio<T: Copy + PartialEq + Send + Sync + 'static>(
	label: String,
	name: String,
	value: RwSignal<T>,
	options: impl IntoIterator<Item = (T, &'static str)>,
) -> impl IntoView {
	let options = options
		.into_iter()
		.map(|(v, text)| {
			view! {
				<label class="segment">
					<input type="radio" name=name.clone() prop:checked=move || value.get() == v on:change=move |_| value.set(v) />
					{text}
				</label>
			}
		})
		.collect_view();
	view! {
		<div class="segmented" role="radiogroup" aria-label=label>
			{options}
		</div>
	}
}
