//! Server file browser (SSMS's "Locate Backup File"): walks folders on the SQL Server machine and picks a file or
//! a folder. Shows only what the SQL Server service account can see.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::server::{ServerDrive, ServerEntry, ServerFolder, free_space};
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_ui_kit::{Dialog, HeadColumn, Sort, SortHead, SortKey, icon, sort_rows, takes_focus};

use crate::connection::use_link;

/// What the picker returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickMode {
	/// A backup file.
	File,
	/// A database's data or log file (Attach).
	DatabaseFile,
	Folder,
}

const COLUMNS: [HeadColumn; 3] = [
	HeadColumn::text(n!("Name")),
	HeadColumn::number(n!("Size")),
	HeadColumn::text(n!("Modified")),
];

/// The entries in the order asked for: folders before files, whatever it is.
fn ordered(mut entries: Vec<ServerEntry>, sort: Option<Sort>) -> Vec<ServerEntry> {
	sort_rows(&mut entries, sort, |e, column| match column {
		0 => SortKey::text(&e.name),
		1 if e.directory => SortKey::Missing,
		1 => SortKey::wide(i64::try_from(e.size).unwrap_or(i64::MAX)),
		_ => SortKey::text(&e.modified),
	});
	entries.sort_by_key(|e| !e.directory);
	entries
}

const BACKUP_EXTENSIONS: [&str; 4] = [".bak", ".trn", ".dif", ".log"];
const DATABASE_EXTENSIONS: [&str; 3] = [".mdf", ".ndf", ".ldf"];

fn separator(path: &str) -> char {
	if path.contains('\\') && !path.starts_with('/') {
		'\\'
	} else {
		'/'
	}
}

/// The parent folder (`/var/opt` → `/var`, `D:\Backup` → `D:\`); `None` at the root.
fn parent(path: &str) -> Option<String> {
	let sep = separator(path);
	let trimmed = path.trim_end_matches(sep);
	if trimmed.is_empty() || (trimmed.len() == 2 && trimmed.ends_with(':')) {
		return None;
	}
	let cut = trimmed.rfind(sep)?;
	let up = &trimmed[..cut];
	Some(if up.is_empty() {
		sep.to_string()
	} else if up.len() == 2 && up.ends_with(':') {
		format!("{up}{sep}")
	} else {
		up.to_owned()
	})
}

/// A folder name to create: one level, no separators or `.` / `..`.
fn folder_name_ok(name: &str) -> bool {
	let name = name.trim();
	!name.is_empty()
		&& name.chars().count() <= 255
		&& name != "."
		&& name != ".."
		&& !name
			.chars()
			.any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

fn child(path: &str, name: &str) -> String {
	let sep = separator(path);
	format!("{}{sep}{name}", path.trim_end_matches(sep))
}

pub(crate) fn size_text(bytes: u64) -> String {
	#[allow(clippy::cast_precision_loss, reason = "display only")]
	let b = bytes as f64;
	match bytes {
		0..1024 => format!("{bytes} B"),
		1024..1_048_576 => format!("{:.1} KB", b / 1024.0),
		1_048_576..1_073_741_824 => format!("{:.1} MB", b / 1_048_576.0),
		_ => format!("{:.2} GB", b / 1_073_741_824.0),
	}
}

/// The dialog itself: in a chunk of its own (`crate::lazy::FilePicker`), as several pages open it.
#[component]
pub(crate) fn FilePickerDialog(
	connection: ConnectionId,
	start: String,
	mode: PickMode,
	on_pick: Callback<String>,
	on_cancel: Callback<()>,
) -> impl IntoView {
	let api = use_link();
	let path = RwSignal::new(start.clone());
	// A page that doesn't know yet where files are leaves it empty: then the server is asked.
	let asked = RwSignal::new(start.is_empty());
	if start.is_empty() {
		spawn_local(async move {
			if let Ok(Reply::ServerPaths(paths)) = api.call(ServerCall::Paths { connection }).await {
				let place = match mode {
					PickMode::DatabaseFile => paths.data.unwrap_or_default(),
					PickMode::File | PickMode::Folder => paths.backup_folder(),
				};
				// Unless somebody went somewhere meanwhile.
				if path.try_with_untracked(String::is_empty) == Some(true) {
					let _ = path.try_set(place);
				}
			}
			if path.try_with_untracked(String::is_empty) == Some(true) {
				let _ = asked.try_set(false);
			}
		});
	}
	// What is typed in *Folder* and not gone to yet: an answer that comes meanwhile must not replace it.
	let typed = RwSignal::new(None::<String>);
	let go_to_typed = move || {
		if let Some(place) = typed.try_get_untracked().flatten() {
			typed.set(None);
			path.set(place);
		}
	};
	let folder = RwSignal::new(None::<Result<ServerFolder, String>>);
	let drives = RwSignal::new(Vec::<ServerDrive>::new());
	// The name of a folder to create in the current one (`Some` while its field shows).
	let new_folder = RwSignal::new(None::<String>);
	let create_error = RwSignal::new(None::<String>);
	let selected = RwSignal::new(None::<String>);
	// The file that couldn't be downloaded, and why (shown while it is selected).
	let download_error = RwSignal::new(None::<(String, String)>);
	// Picking a file (not a folder), shown filtered by its kind's extensions until unticked.
	let picks_file = mode != PickMode::Folder;
	let extensions: &[&str] = if mode == PickMode::DatabaseFile {
		&DATABASE_EXTENSIONS
	} else {
		&BACKUP_EXTENSIONS
	};
	let only_backups = RwSignal::new(picks_file);
	let sort = RwSignal::new(None::<Sort>);
	let shares = RwSignal::new(Vec::<String>::new());
	spawn_local(async move {
		if let Ok(list) = crate::api::get::<Vec<String>>("/api/shares").await {
			let _ = shares.try_set(list);
		}
	});

	Effect::new(move |_| {
		let p = path.get();
		if asked.get() && p.is_empty() {
			return;
		}
		folder.set(None);
		selected.set(None);
		spawn_local(async move {
			let call = ServerCall::ListFolder {
				connection,
				path: p.clone(),
			};
			let result = match api.call(call).await {
				Ok(Reply::ServerFolder(f)) => Ok(f),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			// The answer for a folder that was left again says nothing about this one.
			if path.try_with_untracked(|now| *now == p) == Some(true) {
				let _ = folder.try_set(Some(result));
			}
		});
	});
	spawn_local(async move {
		if let Ok(Reply::Drives(list)) = api.call(ServerCall::Drives { connection }).await {
			let _ = drives.try_set(list);
		}
	});

	let visible = move |entries: &[ServerEntry]| -> Vec<ServerEntry> {
		entries
			.iter()
			.filter(|e| {
				e.directory
					|| (picks_file && (!only_backups.get() || extensions.iter().any(|x| e.name.to_lowercase().ends_with(x))))
			})
			.cloned()
			.collect()
	};
	let create = move || {
		let Some(name) = new_folder.get_untracked().map(|n| n.trim().to_owned()) else {
			return;
		};
		if !folder_name_ok(&name) {
			create_error.set(Some(t!("Give a folder name without \\ / : * ? \" < > |").to_owned()));
			return;
		}
		let target = child(&path.get_untracked(), &name);
		spawn_local(async move {
			match api
				.call(ServerCall::CreateFolder {
					connection,
					path: target.clone(),
				})
				.await
			{
				Ok(_) => {
					let _ = new_folder.try_set(None);
					let _ = create_error.try_set(None);
					let _ = path.try_set(target);
				}
				Err(e) => {
					let _ = create_error.try_set(Some(e.message));
				}
			}
		});
	};
	let free = move || {
		drives
			.with(|d| free_space(d, &path.get()))
			.map(|b| t!("{0} free", 0 = size_text(b)))
	};
	let choice = move || match mode {
		PickMode::File | PickMode::DatabaseFile => selected.get(),
		PickMode::Folder => Some(path.get()),
	};

	view! {
		<Dialog label=t!("Locate file on the server") class="file-picker" on_close=on_cancel>
			<h2>
				{match mode {
					PickMode::File => t!("Locate Backup File"),
					PickMode::DatabaseFile => t!("Locate Database Files"),
					PickMode::Folder => t!("Choose a Folder"),
				}}
			</h2>
			<p class="hint">{t!("On the SQL Server machine, as its service account sees it.")}</p>
			<div class="inline-fields">
				<button
					class="ghost"
					aria-label=t!("Up one folder")
					disabled=move || parent(&path.get()).is_none()
					on:click=move |_| {
						if let Some(up) = parent(&path.get_untracked()) {
							path.set(up);
						}
					}
				>
					{icon("arrow-up")}
					{t!("Up")}
				</button>
				<input
					class="grow"
					aria-label=t!("Folder")
					use:takes_focus
					prop:value=move || typed.get().unwrap_or_else(|| path.get())
					on:input=move |ev| typed.set(Some(event_target_value(&ev)))
					on:keydown=move |ev| {
						if ev.key() == "Enter" {
							go_to_typed();
						}
					}
					on:blur=move |_| go_to_typed()
				/>
				<span class="hint">{free}</span>
				<button
					class="ghost"
					title=t!("Create a folder here (needs sysadmin)")
					on:click=move |_| {
						create_error.set(None);
						new_folder.set(Some(String::new()));
					}
				>
					{icon("folder-plus")}
					{t!("New folder")}
				</button>
			</div>
			<Show when=move || new_folder.with(Option::is_some)>
				<form
					class="inline-fields"
					on:submit=move |ev| {
						ev.prevent_default();
						create();
					}
				>
					<input
						class="grow"
						aria-label=t!("New folder name")
						use:takes_focus
						prop:value=move || new_folder.get().unwrap_or_default()
						on:input=move |ev| new_folder.set(Some(event_target_value(&ev)))
						on:keydown=move |ev| {
							if ev.key() == "Escape" {
								ev.prevent_default();
								ev.stop_propagation();
								new_folder.set(None);
							}
						}
					/>
					<button type="submit" class="primary">
						{t!("Create")}
					</button>
					<button type="button" on:click=move |_| new_folder.set(None)>
						{t!("Cancel")}
					</button>
				</form>
			</Show>
			<Show when=move || create_error.with(Option::is_some)>
				<p class="auth-error" role="alert">
					{move || create_error.get()}
				</p>
			</Show>
			<Show when=move || !drives.with(Vec::is_empty)>
				<div class="drives">
					{move || {
						drives
							.get()
							.into_iter()
							.map(|d| {
								let go = d.path.clone();
								let title = d.free_bytes.map(|b| t!("{0} free", 0 = size_text(b)));
								view! {
									<button class="ghost" title=title on:click=move |_| path.set(go.clone())>
										{icon("hard-drive")}
										{d.path}
									</button>
								}
							})
							.collect_view()
					}}
				</div>
			</Show>
			<div class="file-list">
				{move || match folder.get() {
					None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
					Some(Err(e)) => {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any()
					}
					Some(Ok(f)) => {
						let entries = ordered(visible(&f.entries), sort.get());
						let truncated = f.truncated;
						view! {
							<table class="details-table">
								<thead>
									<SortHead columns=COLUMNS.to_vec() sort=sort />
								</thead>
								<tbody>
									{entries
										.into_iter()
										.map(|e| {
											let full = child(&f.path, &e.name);
											let (pick, dbl, seen) = (full.clone(), full.clone(), full.clone());
											let directory = e.directory;
											let choose = Callback::new(move |()| {
												if directory {
													path.set(pick.clone());
												} else {
													selected.set(Some(pick.clone()));
												}
											});
											view! {
												<tr
													tabindex="0"
													class:selected=move || selected.get().as_deref() == Some(full.as_str())
													aria-selected=move || { (selected.get().as_deref() == Some(seen.as_str())).to_string() }
													on:click=move |_| choose.run(())
													on:keydown=move |ev| ssmw_ui_kit::row_keys(&ev, || choose.run(()))
													on:dblclick=move |_| {
														if !directory {
															on_pick.run(dbl.clone());
														}
													}
												>
													<td class="with-icon">
														{icon(if directory { "folder" } else { "file-text" })} {e.name.clone()}
													</td>
													<td class="num">{if directory { String::new() } else { size_text(e.size) }}</td>
													<td>{e.modified.clone()}</td>
												</tr>
											}
										})
										.collect_view()}
								</tbody>
							</table>
							{truncated.then(|| view! { <p class="hint">{t!("Only the first 5,000 entries are shown.")}</p> })}
						}
							.into_any()
					}
				}}
			</div>
			{move || {
				download_error
					.get()
					.filter(|(file, _)| selected.with(|s| s.as_ref() == Some(file)))
					.map(|(_, why)| {
						view! {
							<p class="auth-error" role="alert">
								{why}
							</p>
						}
					})
			}}
			<div class="modal-actions">
				<Show when=move || picks_file>
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || only_backups.get()
							on:change=move |ev| only_backups.set(event_target_checked(&ev))
						/>
						{if mode == PickMode::DatabaseFile {
							t!("Database files only (*.mdf, *.ndf, *.ldf)")
						} else {
							t!("Backup files only (*.bak, *.trn, *.dif, *.log)")
						}}
					</label>
				</Show>
				<span class="hint grow">{move || choice().unwrap_or_default()}</span>
				{move || {
					selected
						.get()
						.filter(|f| shares.with(|s| crate::features::backup::share_transfer::in_share(s, f)))
						.map(|f| {
							let href = crate::features::backup::share_transfer::download_url(&f);
							view! {
								<a
									class="button-like"
									href=href
									download=""
									on:click=move |ev| {
										ev.prevent_default();
										crate::features::backup::share_transfer::save(f.clone(), download_error);
									}
								>
									{t!("Download")}
								</a>
							}
						})
				}}
				<button on:click=move |_| on_cancel.run(())>{t!("Cancel")}</button>
				<button
					class="primary"
					disabled=move || choice().is_none()
					on:click=move |_| {
						if let Some(c) = choice() {
							on_pick.run(c);
						}
					}
				>
					{t!("OK")}
				</button>
			</div>
		</Dialog>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn folders_stay_before_files_in_every_order() {
		let entry = |name: &str, directory, size, modified: &str| ServerEntry {
			name: name.into(),
			directory,
			size,
			modified: modified.into(),
		};
		let entries = vec![
			entry("new", true, 0, "2026-12-02"),
			entry("a.bak", false, 5, "2026-12-03"),
			entry("B.bak", false, 90, "2026-12-01"),
			entry("old", true, 0, "2026-12-01"),
		];
		let by = |column, descending| {
			ordered(entries.clone(), Some(Sort { column, descending }))
				.into_iter()
				.map(|e| e.name)
				.collect::<Vec<_>>()
		};
		assert_eq!(by(0, true), ["old", "new", "B.bak", "a.bak"]);
		assert_eq!(by(1, true), ["new", "old", "B.bak", "a.bak"]);
		assert_eq!(by(2, false), ["old", "new", "B.bak", "a.bak"]);
	}

	#[test]
	fn walks_up_linux_and_windows_paths() {
		assert_eq!(parent("/var/opt/mssql").as_deref(), Some("/var/opt"));
		assert_eq!(parent("/var").as_deref(), Some("/"));
		assert_eq!(parent("/"), None);
		assert_eq!(parent("D:\\Backup\\Daily").as_deref(), Some("D:\\Backup"));
		assert_eq!(parent("D:\\Backup").as_deref(), Some("D:\\"));
		assert_eq!(parent("D:\\"), None);
		assert_eq!(child("/var/opt/", "data"), "/var/opt/data");
		assert_eq!(child("D:\\", "Backup"), "D:\\Backup");
		assert_eq!(size_text(2_621_440), "2.5 MB");
		assert!(folder_name_ok("Daily backups"));
		for bad in ["", " ", ".", "..", "a/b", "a\\b", "C:", "a\u{0}"] {
			assert!(!folder_name_ok(bad), "{bad:?}");
		}
	}
}
