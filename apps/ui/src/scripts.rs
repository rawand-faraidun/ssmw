//! Saved scripts: the user's scripts folder kept by SSMW (any browser sees the same). Open one in a query window on
//! the workspace's server, rename or move it into another folder, delete it. Query windows save into it with
//! **Save to Scripts…**.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Id;
use ssmw_domain::scripts::{ScriptInfo, ScriptPath};
use ssmw_protocol::{QueryCall, Reply};
use ssmw_ui_kit::{Dialog, icon, takes_focus};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::history::when;
use crate::workspace::use_open_servers;

/// Size of a script for the list.
pub(crate) fn size(bytes: u32) -> String {
	if bytes < 1024 {
		format!("{bytes} B")
	} else {
		format!("{:.1} KiB", f64::from(bytes) / 1024.0)
	}
}

/// The scripts whose path contains every word of `filter` (any case).
fn matching(scripts: &[ScriptInfo], filter: &str) -> Vec<ScriptInfo> {
	let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
	scripts
		.iter()
		.filter(|s| {
			let path = s.path.as_str().to_lowercase();
			words.iter().all(|w| path.contains(w.as_str()))
		})
		.cloned()
		.collect()
}

#[component]
pub(crate) fn ScriptsView(doc: u32) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = ssmw_ui_kit::use_confirm();
	let scripts = RwSignal::new(Vec::<ScriptInfo>::new());
	let filter = RwSignal::new(String::new());
	let error = RwSignal::new(None::<String>);
	// Rename / move: the script and the path being typed.
	let renaming = RwSignal::new(None::<(Id, String)>);

	// The server of this tab's workspace: scripts open there.
	let server = move || {
		let owner = docs
			.docs
			.with(|d| d.iter().find(|x| x.id == doc).and_then(|x| x.owner))?;
		open.with(|o| o.iter().find(|s| s.connection == owner).cloned())
	};

	let load = move || {
		spawn_local(async move {
			match api.call(QueryCall::Scripts).await {
				Ok(Reply::Scripts(list)) => {
					let _ = scripts.try_set(list);
					let _ = error.try_set(None);
				}
				Ok(_) => {}
				Err(e) => {
					let _ = error.try_set(Some(e.message));
				}
			}
		});
	};
	// Fresh every time the tab comes to the front (a window may have saved a script meanwhile).
	Effect::new(move |_| {
		if docs.active.get() == doc {
			load();
		}
	});

	let open_script = move |id: Id| {
		let Some(target) = server() else {
			return;
		};
		spawn_local(async move {
			match api.call(QueryCall::OpenScript { id }).await {
				Ok(Reply::Script(script)) => docs.open_script(target.connection, target.name, script.info.path, script.text),
				Ok(_) => {}
				Err(e) => {
					let _ = error.try_set(Some(e.message));
				}
			}
		});
	};
	let delete = move |info: ScriptInfo| {
		let question = ssmw_ui_kit::Question::new(
			&t!("Delete the script {0}? It can't be brought back.", 0 = info.path),
			t!("Delete script"),
		)
		.danger();
		confirm.ask(question, move || {
			spawn_local(async move {
				match api.call(QueryCall::DeleteScript { id: info.id }).await {
					Ok(_) => load(),
					Err(e) => {
						let _ = error.try_set(Some(e.message));
					}
				}
			});
		});
	};
	let rename = move || {
		let Some((id, typed)) = renaming.get_untracked() else {
			return;
		};
		let path = match ScriptPath::new(&typed) {
			Ok(p) => p,
			Err(e) => {
				error.set(Some(e.to_string()));
				return;
			}
		};
		renaming.set(None);
		let old = scripts.with_untracked(|l| l.iter().find(|s| s.id == id).map(|s| s.path.clone()));
		spawn_local(async move {
			match api.call(QueryCall::RenameScript { id, path: path.clone() }).await {
				Ok(_) => {
					// Windows holding the script follow it.
					if let Some(old) = old {
						docs.script_paths.update(|m| {
							for held in m.values_mut() {
								if held.as_str().eq_ignore_ascii_case(old.as_str()) {
									*held = path.clone();
								}
							}
						});
					}
					load();
				}
				Err(e) => {
					let _ = error.try_set(Some(e.message));
				}
			}
		});
	};

	view! {
		<section class="page-form activity-monitor scripts" aria-label=t!("Scripts")>
			<header class="page-head">
				<h2>{t!("Scripts")}</h2>
				<p class="hint">{t!("Kept by SSMW for your account, for any browser you sign in from.")}</p>
			</header>
			<div class="toolbar">
				<input
					type="search"
					placeholder=t!("Filter scripts…")
					aria-label=t!("Filter scripts")
					on:input=move |ev| filter.set(event_target_value(&ev))
				/>
				<span class="muted">
					{move || match server() {
						Some(s) => t!("Scripts open on {0}", 0 = s.name),
						None => t!("Open a server's tab to run a script").to_owned(),
					}}
				</span>
			</div>
			<Show when=move || error.get().is_some()>
				<p class="auth-error" role="alert">
					{move || error.get()}
				</p>
			</Show>
			<Show when=move || scripts.with(Vec::is_empty) && error.get().is_none()>
				<p class="empty">
					{t!(
						"No saved scripts yet. In a query window, Save to Scripts… keeps the script here, for any browser you sign in from."
					)}
				</p>
			</Show>
			<Show when=move || !scripts.with(Vec::is_empty)>
				<div class="table-scroll">
					<table class="details-table boxed">
						<thead>
							<tr>
								<th>{t!("Folder")}</th>
								<th>{t!("Script")}</th>
								<th class="num">{t!("Size")}</th>
								<th>{t!("Saved")}</th>
								<th>
									<span class="visually-hidden">{t!("Actions")}</span>
								</th>
							</tr>
						</thead>
						<tbody>
							<For
								each=move || matching(&scripts.get(), &filter.get())
								key=|s| (s.id, s.path.as_str().to_owned(), s.updated_at)
								let:info
							>
								{
									let id = info.id;
									let path = info.path.as_str().to_owned();
									let for_delete = info.clone();
									view! {
										<tr on:dblclick=move |_| open_script(id)>
											<td>{info.path.folder().to_owned()}</td>
											<td>{icon("file-code")} {info.path.name().to_owned()}</td>
											<td class="num">{size(info.size)}</td>
											<td>{when(info.updated_at.0)}</td>
											<td class="row-actions">
												<button
													disabled=move || server().is_none()
													title=t!("Open in a new query window")
													on:click=move |_| open_script(id)
												>
													{t!("Open")}
												</button>
												<button on:click=move |_| renaming.set(Some((id, path.clone())))>{t!("Rename…")}</button>
												<button class="danger" on:click=move |_| delete(for_delete.clone())>
													{t!("Delete")}
												</button>
											</td>
										</tr>
									}
								}
							</For>
						</tbody>
					</table>
				</div>
			</Show>
			<Show when=move || renaming.with(Option::is_some)>
				<Dialog label=t!("Rename script") on_close=Callback::new(move |()| renaming.set(None))>
					<form on:submit=move |ev| {
						ev.prevent_default();
						rename();
					}>
						<h2>{t!("Rename script")}</h2>
						<label>
							{t!("Folder / name")}
							<input
								type="text"
								use:takes_focus
								prop:value=move || renaming.get().map(|(_, p)| p).unwrap_or_default()
								on:input=move |ev| {
									let typed = event_target_value(&ev);
									renaming
										.update(|r| {
											if let Some((_, p)) = r {
												*p = typed;
											}
										});
								}
							/>
						</label>
						<p class="muted">{t!("Use / for folders, e.g. Daily/blocking.sql.")}</p>
						<div class="modal-actions">
							<button type="button" on:click=move |_| renaming.set(None)>
								{t!("Cancel")}
							</button>
							<button type="submit" class="primary">
								{t!("Rename")}
							</button>
						</div>
					</form>
				</Dialog>
			</Show>
		</section>
	}
}

/// Save to Scripts… from a query window: asks for the folder / name (the window's script, or its title, to start
/// with). Saving over another saved script asks first; saving the window's own script just replaces it.
#[component]
pub(crate) fn SaveScriptDialog(
	doc: u32,
	open: RwSignal<bool>,
	/// The window's script text.
	text: Callback<(), String>,
	/// Saved: the window is named after the script.
	on_saved: Callback<ScriptPath>,
) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let confirm = ssmw_ui_kit::use_confirm();
	let held = docs.script_paths.with_untracked(|m| m.get(&doc).cloned());
	let start = held.as_ref().map_or_else(
		|| {
			let title = docs
				.docs
				.with_untracked(|d| d.iter().find(|x| x.id == doc).map(|x| x.title.clone()))
				.unwrap_or_default();
			if title.to_ascii_lowercase().ends_with(".sql") {
				title
			} else {
				format!("{title}.sql")
			}
		},
		|p| p.as_str().to_owned(),
	);
	let typed = RwSignal::new(start);
	let error = RwSignal::new(None::<String>);
	let busy = RwSignal::new(false);

	let store = move |path: ScriptPath, replace: bool| {
		busy.set(true);
		let script = text.run(());
		spawn_local(async move {
			let reply = api
				.call(QueryCall::SaveScript {
					path,
					text: script,
					replace,
				})
				.await;
			let _ = busy.try_set(false);
			match reply {
				Ok(Reply::ScriptSaved(info)) => {
					docs.script_paths.update(|m| {
						m.insert(doc, info.path.clone());
					});
					on_saved.run(info.path);
					let _ = open.try_set(false);
				}
				Ok(_) => {}
				Err(e) => {
					let _ = error.try_set(Some(e.message));
				}
			}
		});
	};
	let save = move || {
		let path = match ScriptPath::new(&typed.get_untracked()) {
			Ok(p) => p,
			Err(e) => {
				error.set(Some(e.to_string()));
				return;
			}
		};
		let own = docs.script_paths.with_untracked(|m| {
			m.get(&doc)
				.is_some_and(|h| h.as_str().eq_ignore_ascii_case(path.as_str()))
		});
		if own {
			store(path, true);
			return;
		}
		// Another script already there? Ask before replacing it.
		spawn_local(async move {
			let taken = match api.call(QueryCall::Scripts).await {
				Ok(Reply::Scripts(list)) => list.iter().any(|s| s.path.as_str().eq_ignore_ascii_case(path.as_str())),
				_ => false,
			};
			if taken {
				let question = ssmw_ui_kit::Question::new(
					&t!(
						"A saved script named {path} already exists. Replace it with this window's script?",
						path = path
					),
					t!("Replace"),
				)
				.danger();
				confirm.ask(question, move || store(path, true));
			} else {
				store(path, false);
			}
		});
	};

	view! {
		<Dialog label=t!("Save to Scripts") on_close=Callback::new(move |()| open.set(false))>
			<form on:submit=move |ev| {
				ev.prevent_default();
				save();
			}>
				<h2>{t!("Save to Scripts")}</h2>
				<label>
					{t!("Folder / name")}
					<input
						type="text"
						use:takes_focus
						prop:value=move || typed.get()
						on:input=move |ev| typed.set(event_target_value(&ev))
					/>
				</label>
				<p class="muted">{t!("Kept by SSMW for your account. Use / for folders, e.g. Daily/blocking.sql.")}</p>
				<Show when=move || error.get().is_some()>
					<p class="auth-error" role="alert">
						{move || error.get()}
					</p>
				</Show>
				<div class="modal-actions">
					<button type="button" on:click=move |_| open.set(false)>
						{t!("Cancel")}
					</button>
					<button type="submit" class="primary" disabled=move || busy.get()>
						{t!("Save")}
					</button>
				</div>
			</form>
		</Dialog>
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Timestamp;

	use super::*;

	fn info(n: u128, path: &str) -> ScriptInfo {
		ScriptInfo {
			id: Id::from_u128(n),
			path: ScriptPath::new(path).expect("path"),
			size: 1,
			updated_at: Timestamp(0),
		}
	}

	#[test]
	fn filter_matches_every_word_of_the_path() {
		let all = [
			info(1, "Daily/blocking"),
			info(2, "Weekly/backups"),
			info(3, "daily/waits"),
		];
		let names = |f: &str| matching(&all, f).into_iter().map(|i| i.id).collect::<Vec<_>>();
		assert_eq!(names("DAILY"), [Id::from_u128(1), Id::from_u128(3)]);
		assert_eq!(names("daily wait"), [Id::from_u128(3)]);
		assert_eq!(names(""), [Id::from_u128(1), Id::from_u128(2), Id::from_u128(3)]);
	}

	#[test]
	fn sizes_read_well() {
		assert_eq!(size(12), "12 B");
		assert_eq!(size(1536), "1.5 KiB");
	}
}
