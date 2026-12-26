//! A folder of saved servers: its name and the folder it is in.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::connection::ServerGroup;
use ssmw_domain::{GroupId, Name};
use ssmw_protocol::CatalogCall;
use ssmw_ui_kit::{Dialog, takes_focus};

use super::folder_paths;
use crate::connection::use_link;

/// Makes a folder (nil id) or changes one.
#[component]
pub(super) fn FolderDialog(
	folder: ServerGroup,
	all: Vec<ServerGroup>,
	/// Whether something was saved.
	on_done: Callback<bool>,
) -> impl IntoView {
	let link = use_link();
	let new = folder.id == super::new_folder(None).id;
	let name = RwSignal::new(if new { String::new() } else { folder.name.to_string() });
	let parent = RwSignal::new(folder.parent);
	let failed = RwSignal::new(None::<String>);
	let title = if new { t!("New folder") } else { t!("Edit folder") };
	// Not into itself or a folder in it.
	let mine = folder.id;
	let inside = move |all: &[ServerGroup], mut id: GroupId| {
		for _ in 0..=all.len() {
			if id == mine {
				return true;
			}
			match all.iter().find(|g| g.id == id).and_then(|g| g.parent) {
				Some(up) => id = up,
				None => return false,
			}
		}
		true
	};
	let places: Vec<(GroupId, String)> = folder_paths(&all)
		.into_iter()
		.filter(|(id, _)| !inside(&all, *id))
		.collect();
	let submit = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		let Ok(name) = Name::new(&name.get_untracked()) else {
			failed.set(Some(t!("Give the folder a name.").to_owned()));
			return;
		};
		let group = ServerGroup {
			name,
			parent: parent.get_untracked(),
			..folder.clone()
		};
		spawn_local(async move {
			match link.call(CatalogCall::SaveGroup { group }).await {
				Ok(_) => on_done.run(true),
				Err(e) => {
					let _ = failed.try_set(Some(e.message));
				}
			}
		});
	};
	let select = (!places.is_empty()).then(|| {
		let options = places
			.iter()
			.cloned()
			.map(|(id, path)| {
				view! {
					<option value=id.to_string() prop:selected=move || parent.get() == Some(id)>
						{path}
					</option>
				}
			})
			.collect_view();
		view! {
			<label>
				{t!("Inside")}
				<select on:change=move |ev| {
					let chosen = event_target_value(&ev);
					parent.set(places.iter().map(|(id, _)| *id).find(|id| id.to_string() == chosen));
				}>
					<option value="" prop:selected=move || parent.get().is_none()>
						{t!("No folder")}
					</option>
					{options}
				</select>
			</label>
		}
	});
	view! {
		<Dialog label=title.to_owned() on_close=Callback::new(move |()| on_done.run(false))>
			<form on:submit=submit>
				<h2>{title}</h2>
				<label>{t!("Folder name")} <input type="text" autocomplete="off" use:takes_focus bind:value=name /></label>
				{select}
				<p class="auth-error" role="alert">
					{move || failed.get()}
				</p>
				<div class="modal-actions">
					<button type="button" on:click=move |_| on_done.run(false)>
						{t!("Cancel")}
					</button>
					<button type="submit" class="primary">
						{if new { t!("Create folder") } else { t!("Save") }}
					</button>
				</div>
			</form>
		</Dialog>
	}
}
