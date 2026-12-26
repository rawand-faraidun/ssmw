//! Properties pane: facts about the node selected in Object Explorer.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::objects::ObjectNode;
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_ui_kit::{icon, known, tr};

use crate::connection::use_link;

/// The node selected in Object Explorer.
pub(crate) type Selection = RwSignal<Option<(ConnectionId, ObjectNode)>>;

pub(crate) fn use_selection() -> Selection {
	use_context::<Selection>().expect("selection provided by the shell")
}

#[component]
pub(crate) fn PropertiesPane(on_close: Callback<()>) -> impl IntoView {
	let link = use_link();
	let selection = use_selection();
	let rows = RwSignal::new(Vec::<(String, String)>::new());
	let error = RwSignal::new(None::<String>);
	Effect::new(move |_| {
		let Some((connection, node)) = selection.get() else {
			rows.set(Vec::new());
			return;
		};
		let mut base = vec![(t!("Kind").to_owned(), tr(node.reference.kind.kind_label()).to_owned())];
		let about = crate::features::explorer::tree::about(&node);
		if !about.is_empty() {
			base.push((t!("Details").to_owned(), about));
		}
		rows.set(base.clone());
		error.set(None);
		spawn_local(async move {
			match link
				.call(ExplorerCall::Properties {
					connection,
					node: node.reference,
				})
				.await
			{
				Ok(Reply::Properties(props)) => rows.set({
					base
						.into_iter()
						.chain(props.into_iter().map(|(name, value)| (known(&name), value)))
						.collect()
				}),
				Ok(_) => {}
				Err(e) => error.set(Some(e.message)),
			}
		});
	});
	view! {
		<aside class="properties" aria-label=t!("Properties")>
			<div class="pane-head">
				<h2 class="pane-title">{t!("Properties")}</h2>
				<button
					class="pane-close"
					aria-label=t!("Hide Properties")
					title=t!("Hide (F4)")
					on:click=move |_| on_close.run(())
				>
					{icon("x")}
				</button>
			</div>
			<Show
				when=move || selection.with(Option::is_some)
				fallback=|| view! { <p class="empty">{t!("Select an object in Object Explorer.")}</p> }
			>
				<p class="properties-title">{move || selection.get().map(|(_, n)| n.label)}</p>
				<dl class="properties-list">
					{move || {
						rows
							.get()
							.into_iter()
							.map(|(k, v)| {
								view! {
									<dt>{k}</dt>
									<dd>{v}</dd>
								}
							})
							.collect_view()
					}}
				</dl>
				<Show when=move || error.get().is_some()>
					<p class="tree-error">{move || error.get()}</p>
				</Show>
			</Show>
		</aside>
	}
}
