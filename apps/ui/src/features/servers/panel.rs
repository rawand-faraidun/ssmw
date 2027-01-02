//! The panel beside the servers: how to open the chosen one.

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_domain::connection::{EnvironmentKind, ServerRegistration};
use ssmw_protocol::{CatalogCall, Reply};
use ssmw_ui_kit::icon;

use super::entra::{self, AskEntra, EntraAsk};
use super::summary::Summary;
use super::{CardActions, ConnectRequest};
use crate::connection::use_link;

/// `a production server`.
fn kind_of_server(kind: EnvironmentKind) -> &'static str {
	match kind {
		EnvironmentKind::Production => t!("a production server"),
		EnvironmentKind::Staging => t!("a staging server"),
		EnvironmentKind::Test => t!("a test server"),
		EnvironmentKind::Development => t!("a development server"),
		EnvironmentKind::Unspecified => "",
	}
}

#[component]
pub(super) fn OpenPanel(
	server: ServerRegistration,
	summary: Signal<Option<Summary>>,
	actions: CardActions,
) -> impl IntoView {
	let link = use_link();
	let it = StoredValue::new(server.clone());
	// A login just added here is the one to use; otherwise the default.
	let fresh = actions
		.added_login
		.get_untracked()
		.and_then(|id| server.logins.iter().find(|l| l.id == id).cloned());
	actions.added_login.set(None);
	if fresh.is_some() {
		// The focus was on the form that added it: it goes to the new login.
		request_animation_frame(|| {
			let chosen = document()
				.query_selector(".home-panel input[name='open-as']:checked")
				.ok()
				.flatten()
				.and_then(|el| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el).ok());
			if let Some(radio) = chosen {
				let _ = radio.focus();
			}
		});
	}
	let login = RwSignal::new(
		fresh
			.as_ref()
			.map(|l| l.id)
			.or_else(|| server.quick_login().map(|l| l.id)),
	);
	let password = RwSignal::new(String::new());
	let remember = RwSignal::new(true);
	let busy = RwSignal::new(false);
	// What Test found: true when it worked.
	let tested = RwSignal::new(
		fresh
			.as_ref()
			.map(|l| (true, t!("Added the login {0}.", 0 = l.label.as_str()))),
	);
	let profile = move || {
		let id = login.get();
		it.with_value(|s| s.logins.iter().find(|l| Some(l.id) == id).cloned())
	};
	let asks = move || profile().is_some_and(|l| l.auth.needs_secret() && !l.has_secret);
	let can_remember = move || profile().is_some_and(|l| l.auth.can_remember_secret());
	let secret = move || Some(password.get_untracked()).filter(|p| !p.is_empty()).map(Secret);
	let field = NodeRef::<html::Input>::new();
	// Another login: a short form in place of this one (only what differs between logins).
	let adding = RwSignal::new(false);
	let another = NodeRef::<html::Button>::new();
	let added = Callback::new(move |done: Option<super::add_login::Added>| {
		adding.set(false);
		// After the form is gone and this one is back (hidden elements take no focus).
		let focus_another = move || {
			request_animation_frame(move || {
				if let Some(button) = another.try_get_untracked().flatten() {
					let _ = button.focus();
				}
			});
		};
		match done {
			Some(added) if added.connect => {
				actions.connect.run(ConnectRequest {
					server: added.server,
					login: Some(added.login),
					remember: added.secret.is_none(),
					secret: added.secret,
					database: actions.database.get_untracked(),
				});
			}
			// The list reloads with it and this panel is drawn again, with the new login chosen.
			Some(added) => actions.added_login.set(Some(added.login)),
			None => focus_another(),
		}
	});
	let name = server.name.to_string();
	let title = {
		let name = name.clone();
		move || t!("Open {0}", 0 = actions.database.get().unwrap_or_else(|| name.clone()))
	};
	let place = {
		let name = name.clone();
		let kind = kind_of_server(server.environment.kind);
		move || match (actions.database.with(Option::is_some), kind.is_empty()) {
			(true, true) => t!("on {name}", name = name),
			(true, false) => t!("on {name}, {kind}", name = name, kind = kind),
			(false, true) => it.with_value(|s| s.address.to_string()),
			(false, false) => t!("{0}, {kind}", 0 = it.with_value(|s| s.address.to_string()), kind = kind),
		}
	};
	let connect_text = {
		let name = name.clone();
		move || {
			t!(
				"Connect to {0}",
				0 = actions.database.get().unwrap_or_else(|| name.clone())
			)
		}
	};
	let connect = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		if untrack(asks) && password.with_untracked(String::is_empty) {
			if let Some(input) = field.get_untracked() {
				let _ = input.focus();
			}
			return;
		}
		actions.connect.run(ConnectRequest {
			server: it.get_value(),
			login: login.get_untracked(),
			secret: untrack(asks).then(secret).flatten(),
			remember: remember.get_untracked() && untrack(can_remember),
			database: actions.database.get_untracked(),
		});
		password.set(String::new());
	};
	let ask_entra = use_context::<AskEntra>();
	let again = StoredValue::new(None::<Callback<()>>);
	let test = move || {
		let Some(profile) = untrack(profile) else { return };
		busy.set(true);
		tested.set(None);
		spawn_local(async move {
			let (address, options) = it.with_value(|s| (s.address.clone(), s.options.clone()));
			let call = CatalogCall::TestConnection {
				address,
				options,
				login: profile.clone(),
				secret: secret(),
			};
			let found = match link.call(call).await {
				Err(e) if entra::needed(&e.message) => {
					let _ = busy.try_set(false);
					if let Some(AskEntra(ask)) = ask_entra {
						ask.run(EntraAsk {
							address: it.with_value(|s| s.address.clone()),
							auth: profile.auth,
							then: Callback::new(move |()| {
								if let Some(test) = again.try_get_value().flatten() {
									test.run(());
								}
							}),
						});
					}
					return;
				}
				Ok(Reply::Tested(info)) => (
					true,
					t!(
						"{0} answered, signed in as {1}",
						0 = info.product_name(),
						1 = info.login
					),
				),
				Ok(Reply::TestFailed { message, .. }) => (false, message),
				Ok(_) => (false, t!("Unexpected reply").to_owned()),
				Err(e) => (false, e.message),
			};
			let _ = tested.try_set(Some(found));
			let _ = busy.try_set(false);
		});
	};
	again.set_value(Some(Callback::new(move |()| test())));
	let rows = server
		.logins
		.iter()
		.map(|l| {
			let id = l.id;
			let entra = matches!(l.auth, ssmw_domain::connection::AuthMethod::EntraInteractive { .. });
			let note = if l.has_secret && entra {
				t!("Stays signed in")
			} else if l.has_secret {
				t!("Password saved")
			} else if l.auth.needs_secret() {
				t!("Asks for the password")
			} else {
				""
			};
			view! {
				<label class="login-choice">
					<input
						type="radio"
						class="visually-hidden"
						name="open-as"
						prop:checked=move || login.get() == Some(id)
						on:change=move |_| {
							login.set(Some(id));
							password.set(String::new());
							tested.set(None);
						}
					/>
					{icon("user")}
					<span class="grow">{l.label.to_string()}</span>
					<span class="hint">{note}</span>
				</label>
			}
		})
		.collect_view();
	let databases = move || summary.get().map(|s| s.databases).unwrap_or_default();
	// Somebody else's: used as it is.
	let shared_by = actions.shared_by.with_untracked(|by| by.get(&server.id).cloned());
	let mine = shared_by.is_none();
	view! {
		<aside class="home-panel" aria-label=t!("Open the server")>
			{move || adding.get().then(|| crate::lazy::add_login(it.get_value(), added))}
			<form on:submit=connect hidden=move || adding.get()>
				<header>
					<h2>{title}</h2>
					<p>{place}</p>
					{shared_by.map(|by| view! { <p>{t!("Shared by {0}", 0 = by)}</p> })}
				</header>
				<fieldset>
					<legend>{t!("Sign in as")}</legend>
					{rows}
					<button type="button" class="login-choice" hidden=!mine node_ref=another on:click=move |_| adding.set(true)>
						{icon("user-plus")}
						{t!("Another login")}
					</button>
				</fieldset>
				<Show when=asks>
					<label>
						{t!("Password")}
						<input node_ref=field type="password" autocomplete="current-password" bind:value=password />
					</label>
					<Show when=can_remember>
						<label class="check">
							<input type="checkbox" bind:checked=remember />
							{t!("Remember the password (encrypted)")}
						</label>
					</Show>
				</Show>
				<Show when=move || !databases().is_empty()>
					<label>
						{t!("Database")}
						<select on:change=move |ev| {
							actions.database.set(Some(event_target_value(&ev)).filter(|d| !d.is_empty()));
						}>
							<option value="" selected=move || actions.database.with(Option::is_none)>
								{t!("The login's default")}
							</option>
							{move || {
								databases()
									.into_iter()
									.map(|d| {
										let name = d.name.clone();
										view! {
											<option
												value=d.name.clone()
												selected=move || actions.database.with(|c| c.as_deref() == Some(name.as_str()))
											>
												{d.name.clone()}
											</option>
										}
									})
									.collect_view()
							}}
						</select>
					</label>
				</Show>
				<button type="submit" class="open-button" disabled=move || login.get().is_none()>
					{icon("plug")}
					{connect_text}
				</button>
				<div class="open-more" hidden=!mine>
					<button type="button" disabled=move || busy.get() || login.get().is_none() on:click=move |_| test()>
						{move || if busy.get() { t!("Testing…") } else { t!("Test") }}
					</button>
					<button type="button" on:click=move |_| actions.edit.run(it.get_value())>
						{icon("pencil")}
						{t!("Edit server")}
					</button>
				</div>
				{move || {
					tested
						.get()
						.map(|(ok, text)| {
							view! {
								<p class=if ok { "success" } else { "auth-error" } role="status">
									{text}
								</p>
							}
						})
				}}
			</form>
			{crate::features::query::drafts::left().then(crate::lazy::left_open)}
		</aside>
	}
}
