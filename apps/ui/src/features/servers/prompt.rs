//! Asks for a password when a login has none saved.

use leptos::prelude::*;
use ssmw_domain::Secret;
use ssmw_ui_kit::{Dialog, takes_focus};

use super::ConnectRequest;

#[component]
pub(super) fn PasswordPrompt(
	request: ConnectRequest,
	/// The same request with the password in it.
	on_submit: Callback<ConnectRequest>,
	on_cancel: Callback<()>,
) -> impl IntoView {
	let password = RwSignal::new(String::new());
	let login = request
		.login
		.and_then(|id| request.server.logins.iter().find(|l| l.id == id))
		.cloned();
	let who = login.as_ref().map(|l| l.auth.display_user()).unwrap_or_default();
	let title = t!("Connect to {0}", 0 = request.server.name);
	let can_remember = login.is_some_and(|l| l.auth.can_remember_secret());
	let remember = RwSignal::new(can_remember);
	let submit = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		on_submit.run(ConnectRequest {
			secret: Some(Secret(password.get_untracked())),
			remember: remember.get_untracked(),
			..request.clone()
		});
	};
	view! {
		<Dialog label=title.clone() on_close=on_cancel>
			<form on:submit=submit>
				<h2>{title.clone()}</h2>
				<p class="muted">{t!("Password for")} " " <strong>{who}</strong></p>
				<label>
					{t!("Password")} <input type="password" autocomplete="current-password" use:takes_focus bind:value=password />
				</label>
				<Show when=move || can_remember>
					<label class="check">
						<input type="checkbox" bind:checked=remember />
						{t!("Remember the password (encrypted)")}
					</label>
				</Show>
				<div class="modal-actions">
					<button type="button" on:click=move |_| on_cancel.run(())>
						{t!("Cancel")}
					</button>
					<button type="submit" class="primary">
						{t!("Connect")}
					</button>
				</div>
			</form>
		</Dialog>
	}
}
