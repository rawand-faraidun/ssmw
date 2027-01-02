//! Another login for a saved server, from the panel beside the servers: only what changes from one login to the next
//! (how to sign in, as whom, the password). The address and connection options stay as they are.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::connection::{AuthMethod, LoginProfile, ServerRegistration};
use ssmw_domain::{Id, LoginProfileId, Name, Secret};
use ssmw_protocol::{CatalogCall, Reply};
use ssmw_ui_kit::{icon, takes_focus};

use super::sign_in;
use crate::connection::{offers, use_link};

/// A login added to a server: the server as saved, the new login and how to go on.
#[derive(Debug, Clone)]
pub(crate) struct Added {
	pub(crate) server: ServerRegistration,
	pub(crate) login: LoginProfileId,
	/// The password, when it wasn't kept: the connection needs it once.
	pub(crate) secret: Option<Secret>,
	pub(crate) connect: bool,
}

/// What is wrong with the new login, if anything.
fn problem(server: &ServerRegistration, auth: &AuthMethod) -> Option<&'static str> {
	if auth.display_user().is_empty() {
		return Some(t!("Type the login name."));
	}
	let same = |a: &AuthMethod| match (a, auth) {
		(AuthMethod::SqlServer { user: a }, AuthMethod::SqlServer { user: b }) => a.eq_ignore_ascii_case(b),
		(a, b) => a == b,
	};
	server
		.logins
		.iter()
		.any(|l| same(&l.auth))
		.then(|| t!("This login is saved already: choose it in the list."))
}

#[component]
pub(crate) fn AddLogin(server: ServerRegistration, on_done: Callback<Option<Added>>) -> impl IntoView {
	let link = use_link();
	let docs = crate::documents::use_documents();
	let it = StoredValue::new(server.clone());
	let offers = offers();
	let method = RwSignal::new(sign_in::usual(offers).to_owned());
	let user = RwSignal::new(String::new());
	let directory = RwSignal::new(String::new());
	let password = RwSignal::new(String::new());
	let remember = RwSignal::new(true);
	let shown = RwSignal::new(false);
	let busy = RwSignal::new(false);
	let failed = RwSignal::new(None::<String>);
	let no_name = move || !sign_in::has_name(&method.get());
	let no_secret = move || !sign_in::has_secret(&method.get());
	let login_field = NodeRef::<leptos::html::Input>::new();
	// Says what is wrong, also when it is the same as last time, and puts the focus where to fix it.
	let complain = move |text: String| {
		failed.set(None);
		request_animation_frame(move || {
			let _ = failed.try_set(Some(text));
		});
		if let Some(input) = login_field.get_untracked() {
			let _ = input.focus();
		}
	};
	// Leaving while it saves would still connect afterwards: the form waits for the answer.
	let close = move || {
		if !busy.get_untracked() {
			on_done.run(None);
		}
	};
	let save = move |connect: bool| {
		if busy.get_untracked() {
			return;
		}
		let (how, name, place) = (method.get_untracked(), user.get_untracked(), directory.get_untracked());
		if let Some(p) = sign_in::missing(&how, &name, &place) {
			complain(p.to_owned());
			return;
		}
		let auth = sign_in::auth_of(&how, &name, &place);
		if let Some(p) = it.with_value(|s| problem(s, &auth)) {
			complain(p.to_owned());
			return;
		}
		let Ok(label) = Name::new(&auth.display_user()) else {
			complain(t!("That login name is too long.").to_owned());
			return;
		};
		let keep = remember.get_untracked() && auth.can_remember_secret();
		let typed = Some(password.get_untracked()).filter(|p| !p.is_empty() && auth.needs_secret());
		let mut changed = it.get_value();
		let index = changed.logins.len();
		changed.logins.push(LoginProfile {
			id: LoginProfileId(Id::from_u128(0)),
			label,
			remember_secret: keep,
			auth,
			has_secret: false,
			default_database: None,
		});
		let secrets = match (&typed, keep) {
			(Some(p), true) => vec![(u32::try_from(index).unwrap_or_default(), Secret(p.clone()))],
			_ => Vec::new(),
		};
		busy.set(true);
		failed.set(None);
		spawn_local(async move {
			let result = link
				.call(CatalogCall::SaveServer {
					server: changed,
					secrets,
				})
				.await;
			// The panel went away meanwhile (another server was chosen): nothing to go back to.
			if busy.try_set(false).is_some() {
				return;
			}
			match result {
				Ok(Reply::ServerSaved(saved)) => {
					let Some(login) = saved.logins.get(index).map(|l| l.id) else {
						return;
					};
					docs.catalog_changed();
					on_done.run(Some(Added {
						server: saved,
						login,
						secret: if keep { None } else { typed.map(Secret) },
						connect,
					}));
				}
				Ok(_) => {
					let _ = failed.try_set(Some(t!("Unexpected reply").to_owned()));
				}
				Err(e) => {
					let _ = failed.try_set(Some(e.message));
				}
			}
		});
	};
	view! {
		<form
			class="add-login"
			novalidate
			aria-label=t!("Another login")
			on:submit=move |ev| {
				ev.prevent_default();
				save(true);
			}
			on:keydown=move |ev| {
				if ev.key() == "Escape" {
					ev.stop_propagation();
					close();
				}
			}
		>
			<header>
				<h2>{t!("Another login")}</h2>
				<p>{t!("on {name}", name = server.name.as_str())}</p>
			</header>
			<p class="hint">{t!("The address and connection options stay as they are.")}</p>
			<label>
				{t!("Sign in with")}
				<select
					use:takes_focus
					prop:value=move || method.get()
					on:change=move |ev| {
						method.set(event_target_value(&ev));
						password.set(String::new());
					}
				>
					{sign_in::options(offers)}
				</select>
			</label>
			<label hidden=no_name>
				{move || sign_in::name_label(&method.get())}
				<input
					node_ref=login_field
					type="text"
					aria-invalid=move || failed.with(Option::is_some).to_string()
					aria-describedby="add-login-problem"
					autocomplete="off"
					spellcheck="false"
					placeholder=move || sign_in::name_hint(&method.get())
					prop:value=move || user.get()
					on:input=move |ev| user.set(event_target_value(&ev))
				/>
			</label>
			<label hidden=move || {
				!sign_in::has_directory(&method.get())
			}>
				{t!("Directory (tenant)")}
				<input
					type="text"
					autocomplete="off"
					spellcheck="false"
					placeholder=move || sign_in::directory_hint(&method.get())
					prop:value=move || directory.get()
					on:input=move |ev| directory.set(event_target_value(&ev))
				/>
			</label>
			<div class="secret-field" hidden=no_secret>
				<label>
					{move || sign_in::secret_label(&method.get())}
					<input
						type=move || if shown.get() { "text" } else { "password" }
						autocomplete="new-password"
						prop:value=move || password.get()
						on:input=move |ev| password.set(event_target_value(&ev))
					/>
				</label>
				<button
					type="button"
					class="icon-only"
					title=t!("Show what is typed")
					aria-label=t!("Show what is typed")
					aria-pressed=move || shown.get().to_string()
					on:click=move |_| shown.update(|v| *v = !*v)
				>
					{icon("eye")}
				</button>
			</div>
			<label
				class="check"
				hidden=move || sign_in::remember_label(&method.get()).is_none()
				title=t!("Kept encrypted on the SSMW server")
			>
				<input type="checkbox" bind:checked=remember />
				{move || sign_in::remember_label(&method.get())}
			</label>
			<p class="auth-error" id="add-login-problem" role="alert">
				{move || failed.get()}
			</p>
			<button type="submit" class="open-button" aria-disabled=move || busy.get().to_string()>
				{icon("plug")}
				{move || if busy.get() { t!("Adding…") } else { t!("Add and connect") }}
			</button>
			<div class="open-more">
				<button type="button" aria-disabled=move || busy.get().to_string() on:click=move |_| save(false)>
					{icon("user-plus")}
					{t!("Add login")}
				</button>
				<button type="button" aria-disabled=move || busy.get().to_string() on:click=move |_| close()>
					{t!("Cancel")}
				</button>
			</div>
		</form>
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::ServerAddress;

	use super::*;

	#[test]
	fn a_login_is_added_once() {
		let server = ServerRegistration {
			id: ssmw_domain::RegistrationId(Id::from_u128(9)),
			name: Name::new("db").expect("name"),
			address: ServerAddress::parse("db").expect("address"),
			group: None,
			environment: ssmw_domain::connection::EnvironmentTag::default(),
			favorite: false,
			options: ssmw_domain::connection::ConnectionOptions::default(),
			logins: vec![LoginProfile {
				id: LoginProfileId(Id::from_u128(7)),
				label: Name::new("sa").expect("label"),
				auth: AuthMethod::SqlServer { user: "sa".into() },
				remember_secret: true,
				has_secret: true,
				default_database: None,
			}],
			default_login: None,
			notes: String::new(),
		};
		assert!(problem(&server, &sign_in::auth_of("sql", "SA", "")).is_some());
		assert!(problem(&server, &sign_in::auth_of("sql", "", "")).is_some());
		assert!(problem(&server, &AuthMethod::WindowsUser).is_none());
		assert!(problem(&server, &sign_in::auth_of("sql", "app", "")).is_none());
		assert!(problem(&server, &sign_in::auth_of("entra-token", "", "")).is_none());
	}
}
