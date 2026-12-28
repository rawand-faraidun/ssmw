//! The buttons of a query window's toolbar that the user chooses, behind Execute, Stop and the database.

use leptos::prelude::*;
use ssmw_domain::settings::Commands;
use ssmw_ui_kit::{icon, tr};

use crate::documents::use_documents;
use crate::window_handle::{Action, Does, TOOLS, Tool};

/// The chosen ones; a switch that is on also shows when it isn't among them. Then the user's own queries.
pub(crate) fn buttons(doc: u32, commands: RwSignal<Commands>) -> impl IntoView {
	let docs = use_documents();
	let window = docs.windows.with_untracked(|w| w.get(&doc).copied())?;
	let (chosen, own) = commands.with(|c| {
		let own: Vec<_> = c
			.queries
			.iter()
			.enumerate()
			.filter(|(_, q)| q.in_toolbar && !q.text.is_empty())
			.map(|(at, q)| (at, q.label(at), q.text.clone()))
			.collect();
		(c.toolbar.clone(), own)
	});
	let button = move |tool: &'static Tool| {
		let about = tr(if tool.about.is_empty() { tool.name } else { tool.about });
		let name = tr(tool.name).trim_end_matches('…');
		let ready = tool.ready;
		let disabled = move || ready && !window.ready.get();
		let is_chosen = chosen.iter().any(|t| t == tool.id);
		match tool.does {
			Does::Act(action) => is_chosen
				.then(|| {
					view! {
						<button class="flat" title=about disabled=disabled on:click=move |_| window.act.run(action)>
							{icon(tool.icon)}
							{name}
						</button>
					}
				})
				.into_any(),
			Does::Switch(which) => {
				let on = which(window);
				view! {
					<Show when=move || is_chosen || on.get()>
						<button
							class="flat"
							title=about
							aria-pressed=move || on.get().to_string()
							on:click=move |_| on.update(|on| *on = !*on)
						>
							{icon(tool.icon)}
							{name}
						</button>
					</Show>
				}
				.into_any()
			}
		}
	};
	let tools = TOOLS.iter().map(button).collect_view();
	let own = own
		.into_iter()
		.map(|(at, name, text)| {
			view! {
				<button
					class="flat"
					title=text
					disabled=move || !window.ready.get()
					on:click=move |_| window.act.run(Action::Own(at))
				>
					{icon("star")}
					{name}
				</button>
			}
		})
		.collect_view();
	Some((tools, own))
}
