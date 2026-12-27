//! Scripts left in this browser by a reload or crash (see [`crate::features::query::drafts`]), offered beside the servers.

use leptos::prelude::*;
use ssmw_ui_kit::icon;

use crate::features::query::drafts;
use crate::files::download;
use crate::open_files::use_open_files;
use crate::workspace::use_open_servers;

/// Files that were opened without a server in front: they open in the one that comes next.
#[component]
pub(crate) fn WaitingFiles() -> impl IntoView {
	let waiting = use_open_files().waiting;
	let what = move || {
		waiting.with(|w| match &w[..] {
			[file] => t!("{0} opens in the server you open next.", 0 = file.name),
			files => tn!(
				files.len(),
				"{n} file opens in the server you open next.",
				"{n} files open in the server you open next."
			),
		})
	};
	view! {
		<p class="home-notice" role="status">
			{icon("file-code")}
			<span class="grow">{what}</span>
			<button class="ghost" on:click=move |_| waiting.set(Vec::new())>
				{t!("Don't open")}
			</button>
		</p>
	}
}

#[component]
pub(crate) fn LeftOpen() -> impl IntoView {
	let open = use_open_servers();
	let files = use_open_files();
	let recovered = RwSignal::new(drafts::recoverable());
	let forget = move |key: &str| {
		drafts::remove(key);
		let key = key.to_owned();
		recovered.update(|r| r.retain(|d| d.key != key));
	};
	view! {
		<Show when=move || !recovered.with(Vec::is_empty)>
			<section class="left-open" aria-label=t!("Unsaved scripts")>
				<h3>{t!("Left open here")}</h3>
				<For each=move || recovered.get() key=|d| d.key.clone() let:draft>
					{
						let server = draft.server.clone();
						let target = Signal::derive(move || {
							open.with(|o| o.iter().find(|s| s.server.to_string() == server).cloned())
						});
						let (key_open, key_discard) = (draft.key.clone(), draft.key.clone());
						let (kept, text_save) = (draft.clone(), draft.text.clone());
						let title = draft.title.split(" · ").next().unwrap_or("recovered");
						let file = format!("{}.sql", title.trim_end_matches(".sql"));
						let server_name = draft.server_name.clone();
						#[allow(clippy::cast_possible_truncation, reason = "milliseconds since 1970 fit in i64")]
						let saved = crate::features::query::history::when(draft.saved_at as i64);
						view! {
							<div class="left-open-item">
								<button
									class="link-button grow"
									disabled=move || target.get().is_none()
									title=move || {
										if target.get().is_some() {
											t!("Open in a new query window").to_owned()
										} else {
											t!("Connect to {server_name} first", server_name = server_name)
										}
									}
									on:click=move |_| {
										if let Some(s) = target.get() {
											crate::open_files::recover(&files, &s, kept.clone());
											forget(&key_open);
										}
									}
								>
									{icon("file-code")}
									<span class="tab-name">{draft.title.clone()}</span>
								</button>
								<button
									class="icon-only"
									aria-label=t!("Save {0} as a file", 0 = draft.title)
									title=t!("Save as .sql")
									on:click=move |_| download(&file, text_save.as_bytes())
								>
									{icon("download")}
								</button>
								<button
									class="icon-only"
									aria-label=t!("Discard {0}", 0 = draft.title)
									title=t!("Discard")
									on:click=move |_| forget(&key_discard)
								>
									{icon("x")}
								</button>
								<span class="hint">{format!("{} · {saved}", draft.server_name)}</span>
							</div>
						}
					}
				</For>
			</section>
		</Show>
	}
}
