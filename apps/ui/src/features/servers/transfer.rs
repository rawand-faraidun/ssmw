//! Import / export of saved connections.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_protocol::{CatalogCall, Reply};
use ssmw_ui_kit::Dialog;

use crate::connection::use_link;
use crate::files::download;

/// Which transfer dialog is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TransferMode {
	Export,
	/// File name + bytes picked by the user.
	Import(String, Vec<u8>),
}

#[component]
pub(crate) fn TransferDialog(mode: TransferMode, on_done: Callback<Option<String>>) -> impl IntoView {
	let link = use_link();
	let passphrase = RwSignal::new(String::new());
	let error = RwSignal::new(None::<String>);
	let busy = RwSignal::new(false);
	let is_bundle = matches!(&mode, TransferMode::Import(_, bytes) if bytes.starts_with(b"SSMWB1"));
	let exporting = matches!(mode, TransferMode::Export);
	let (title, hint) = match &mode {
		TransferMode::Export => (
			t!("Export connections").to_owned(),
			t!(
				"Without a passphrase the file contains no passwords. With one, saved passwords are included and the file is encrypted."
			)
			.to_owned(),
		),
		TransferMode::Import(name, _) if is_bundle => (
			t!("Import {name}", name = name),
			t!("This bundle is encrypted. Enter its passphrase.").to_owned(),
		),
		TransferMode::Import(name, _) => (
			t!("Import {name}", name = name),
			t!("Servers and folders are added; nothing existing is overwritten.").to_owned(),
		),
	};
	let mode = StoredValue::new(mode);
	let submit = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		let text = passphrase.get_untracked();
		let secret = (!text.is_empty()).then_some(Secret(text));
		busy.set(true);
		error.set(None);
		spawn_local(async move {
			let call = match mode.get_value() {
				TransferMode::Export => CatalogCall::Export { passphrase: secret },
				TransferMode::Import(_, bytes) => CatalogCall::Import {
					bytes,
					passphrase: secret,
				},
			};
			match link.call(call).await {
				Ok(Reply::File { name, bytes }) => {
					download(&name, &bytes);
					on_done.run(None);
				}
				Ok(Reply::Imported {
					servers,
					groups,
					warnings,
				}) => {
					let mut text = t!(
						"Servers: {servers}, folders: {folders}.",
						servers = servers,
						folders = groups
					);
					for w in warnings {
						text.push(' ');
						text.push_str(&w);
					}
					on_done.run(Some(text));
				}
				Ok(_) => {}
				Err(e) => error.set(Some(e.message)),
			}
			busy.set(false);
		});
	};
	let show_passphrase = exporting || is_bundle;
	view! {
		<Dialog label=title.clone() on_close=Callback::new(move |()| on_done.run(None))>
			<form on:submit=submit>
				<h2>{title.clone()}</h2>
				<p class="muted">{hint}</p>
				<Show when=move || show_passphrase>
					<label>
						{if exporting { t!("Passphrase (optional, at least 8 characters)") } else { t!("Passphrase") }}
						<input type="password" autocomplete="new-password" bind:value=passphrase />
					</label>
				</Show>
				<Show when=move || error.get().is_some()>
					<p class="auth-error" role="alert">
						{move || error.get()}
					</p>
				</Show>
				<div class="modal-actions">
					<button type="button" on:click=move |_| on_done.run(None)>
						{t!("Cancel")}
					</button>
					<button type="submit" class="primary" disabled=move || busy.get()>
						{if exporting { t!("Export") } else { t!("Import") }}
					</button>
				</div>
			</form>
		</Dialog>
	}
}
