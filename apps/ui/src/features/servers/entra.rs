//! Signs the user in to Microsoft Entra: in the browser of this computer, or with a code on any device.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::AuthMethod;
use ssmw_domain::entra::Prompt;
use ssmw_protocol::{CallId, CatalogCall, Reply};
use ssmw_ui_kit::{Dialog, icon, takes_focus};

use crate::connection::use_link;

/// A login that needs its user, and what goes on once they are signed in.
#[derive(Debug, Clone)]
pub(crate) struct EntraAsk {
	pub(super) address: ServerAddress,
	pub(super) auth: AuthMethod,
	pub(super) then: Callback<()>,
}

/// Opens the dialog, from anywhere on the servers page.
#[derive(Debug, Clone, Copy)]
pub(super) struct AskEntra(pub(super) Callback<EntraAsk>);

/// Whether an answer says that somebody has to sign in first.
pub(super) fn needed(message: &str) -> bool {
	message == ssmw_domain::entra::SIGN_IN_NEEDED
}

#[component]
pub(super) fn EntraSignIn(ask: EntraAsk, on_close: Callback<()>) -> impl IntoView {
	let link = use_link();
	let prompt = RwSignal::new(None::<Prompt>);
	let failed = RwSignal::new(None::<String>);
	let copied = RwSignal::new(false);
	// Tells the sign-in under way from one that was given up for another.
	let round = StoredValue::new(0_u32);
	let who = match &ask.auth {
		AuthMethod::EntraInteractive {
			user_hint: Some(account),
			..
		} => Some(account.clone()),
		_ => None,
	};
	let ask = StoredValue::new(ask);
	let waiting = StoredValue::new(None::<CallId>);
	let start = move |with_code: bool| {
		round.update_value(|r| *r += 1);
		// The one before is over.
		if let Some(call) = waiting.try_update_value(Option::take).flatten() {
			link.cancel(call);
		}
		let mine = round.get_value();
		prompt.set(None);
		failed.set(None);
		copied.set(false);
		spawn_local(async move {
			let (address, auth) = ask.with_value(|a| (a.address.clone(), a.auth.clone()));
			let started = link
				.call(CatalogCall::EntraStart {
					address,
					auth,
					with_code,
				})
				.await;
			let current = || round.try_get_value() == Some(mine);
			if !current() {
				return;
			}
			let done = match started {
				Ok(Reply::EntraPrompt { id, prompt: what }) => {
					if let Prompt::Browser { url } = &what {
						crate::platform::open_link(url);
					}
					prompt.set(Some(what));
					link
						.stream(CatalogCall::EntraWait { id }, std::rc::Rc::new(|_| {}), move |call| {
							waiting.set_value(Some(call));
						})
						.await
						.map(drop)
				}
				Ok(_) => Ok(()),
				Err(e) => Err(e),
			};
			if !current() {
				return;
			}
			match done {
				Ok(()) => {
					let then = ask.with_value(|a| a.then);
					on_close.run(());
					then.run(());
				}
				Err(e) => {
					prompt.set(None);
					failed.set(Some(e.message));
				}
			}
		});
	};
	start(false);
	let code_view = move |code: String, url: String, minutes: u32| {
		let copy = code.clone();
		view! {
			<ol class="entra-steps">
				<li>
					{t!("Open the page of Microsoft Entra, on this or any other device.")}
					<a href=url.clone() target="_blank" rel="noopener noreferrer" use:takes_focus>
						{url.clone()}
					</a>
				</li>
				<li>
					{t!("Type this code there and sign in.")} <div class="entra-code">
						<output aria-label=t!("Code")>{code}</output>
						<button
							type="button"
							on:click=move |_| {
								crate::files::copy_text(&copy);
								copied.set(true);
							}
						>
							{icon("copy")}
							{move || if copied.get() { t!("Copied") } else { t!("Copy") }}
						</button>
					</div>
				</li>
			</ol>
			<p class="muted" role="status">
				{t!("SSMW goes on by itself once you are signed in. The code counts for {minutes} minutes.", minutes = minutes)}
			</p>
		}
	};
	let browser_view = move |url: String| {
		view! {
			<p role="status">
				{t!("Your browser shows the page of Microsoft Entra. SSMW goes on by itself once you are signed in.")}
			</p>
			<div class="open-more">
				<button type="button" use:takes_focus on:click=move |_| crate::platform::open_link(&url)>
					{icon("external-link")}
					{t!("Open the page again")}
				</button>
				<button type="button" on:click=move |_| start(true)>
					{t!("Use a code instead")}
				</button>
			</div>
		}
	};
	view! {
		<Dialog label=t!("Sign in to Microsoft Entra").to_owned() on_close=on_close>
			<h2>{t!("Sign in to Microsoft Entra")}</h2>
			{who.map(|account| view! { <p class="muted">{t!("As")} " " <strong>{account}</strong></p> })}
			{move || match (prompt.get(), failed.get()) {
				(_, Some(why)) => {
					view! {
						<p class="auth-error" role="alert">
							{why}
						</p>
						<div class="open-more">
							<button type="button" use:takes_focus on:click=move |_| start(false)>
								{t!("Start again")}
							</button>
						</div>
					}
						.into_any()
				}
				(None, None) => view! { <p role="status">{t!("Asking Microsoft Entra…")}</p> }.into_any(),
				(Some(Prompt::Code { code, url, minutes }), None) => code_view(code, url, minutes).into_any(),
				(Some(Prompt::Browser { url }), None) => browser_view(url).into_any(),
			}}
			<div class="modal-actions">
				<button type="button" on:click=move |_| on_close.run(())>
					{t!("Cancel")}
				</button>
			</div>
		</Dialog>
	}
}
