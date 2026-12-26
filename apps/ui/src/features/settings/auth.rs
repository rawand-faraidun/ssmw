//! First-run setup and sign-in screens; decides whether the shell is shown.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::User;
use ssmw_protocol::http::{AuthMode, AuthStatus, LoginRequest, SetupRequest};
use ssmw_ui_kit::Mark;

use crate::api;
use crate::features::shell::app::Shell;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
	Loading,
	Setup {
		token: String,
	},
	Login,
	/// How they were signed in (SSMW's own sign-in shows "Sign out").
	SignedIn(User, AuthMode),
	Unreachable(String),
}

fn setup_token_from_url() -> String {
	let search = window().location().search().unwrap_or_default();
	search
		.trim_start_matches('?')
		.split('&')
		.find_map(|pair| pair.strip_prefix("token="))
		.unwrap_or_default()
		.to_owned()
}

/// Root of the app: loads the auth status, then shows setup, sign-in or the shell.
#[component]
pub(crate) fn Gate() -> impl IntoView {
	let phase = RwSignal::new(Phase::Loading);
	// `SSMW_READ_ONLY`, as the status said.
	let read_only = RwSignal::new(false);
	let refresh = move || {
		spawn_local(async move {
			let status = api::get::<AuthStatus>("/api/auth/status").await;
			if let Ok(s) = &status {
				read_only.set(s.read_only);
			}
			phase.set(match status {
				Ok(AuthStatus {
					user: Some(user), mode, ..
				}) => Phase::SignedIn(user, mode),
				// The proxy signs people in: there is no sign-in page to show.
				Ok(AuthStatus {
					mode: AuthMode::Proxy, ..
				}) => Phase::Unreachable(proxy_refused().to_owned()),
				Ok(AuthStatus {
					setup_required: true, ..
				}) => Phase::Setup {
					token: setup_token_from_url(),
				},
				Ok(_) => Phase::Login,
				Err(e) => Phase::Unreachable(e.0),
			});
		});
	};
	refresh();
	let signed_in = Callback::new(move |user: User| {
		// Drop `?token=…` from the address bar after setup.
		let _ = window()
			.history()
			.and_then(|h| h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some("/")));
		phase.set(Phase::SignedIn(user, AuthMode::Local));
	});
	let signed_out = Callback::new(move |()| phase.set(Phase::Login));

	move || match phase.get() {
		Phase::Loading => view! {
			<div class="splash">
				<Mark filling=true />
				{t!("Loading…")}
			</div>
		}
		.into_any(),
		Phase::Setup { token } => view! { <SetupForm token=token on_done=signed_in /> }.into_any(),
		Phase::Login => view! { <LoginForm on_done=signed_in /> }.into_any(),
		Phase::SignedIn(user, mode) => signed_in_shell(user, mode, read_only.get_untracked(), signed_out),
		Phase::Unreachable(message) => refused(message),
	}
}

fn proxy_refused() -> &'static str {
	t!(
		"SSMW can't sign you in with what the sign-in proxy sent: your account may be missing or disabled. Ask an SSMW administrator."
	)
}

fn signed_in_shell(user: User, mode: AuthMode, read_only: bool, on_sign_out: Callback<()>) -> AnyView {
	let (can_sign_out, proxy) = (mode == AuthMode::Local, mode == AuthMode::Proxy);
	view! { <Shell user=user can_sign_out=can_sign_out proxy=proxy read_only=read_only on_sign_out=on_sign_out /> }
		.into_any()
}

/// SSMW can't be used now. Retry loads the page again, not only the status: a sign-in proxy whose session ran out
/// signs in again only on a page load.
fn refused(message: String) -> AnyView {
	view! {
		<main class="splash">
			<Mark />
			<p role="alert">{message}</p>
			<button on:click=move |_| {
				let _ = window().location().reload();
			}>{t!("Retry")}</button>
		</main>
	}
	.into_any()
}

#[component]
fn LoginForm(on_done: Callback<User>) -> impl IntoView {
	let username = RwSignal::new(String::new());
	let password = RwSignal::new(String::new());
	let error = RwSignal::new(None::<String>);
	let busy = RwSignal::new(false);
	let submit = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		busy.set(true);
		let req = LoginRequest {
			username: username.get_untracked(),
			password: password.get_untracked(),
		};
		spawn_local(async move {
			match api::post::<_, User>("/api/auth/login", &req).await {
				Ok(user) => on_done.run(user),
				Err(e) => {
					error.set(Some(e.0));
					password.set(String::new());
				}
			}
			busy.set(false);
		});
	};
	view! {
		<main class="auth">
			<form class="auth-card" on:submit=submit>
				<span class="auth-mark">
					<Mark />
				</span>
				<h1>{t!("Sign in to SSMW")}</h1>
				<p class="auth-hint">{t!("Your servers, scripts and settings are waiting.")}</p>
				<label>{t!("User name")} <input type="text" autocomplete="username" required bind:value=username /></label>
				<label>
					{t!("Password")} <input type="password" autocomplete="current-password" required bind:value=password />
				</label>
				<Show when=move || error.get().is_some()>
					<p class="auth-error" role="alert">
						{move || error.get()}
					</p>
				</Show>
				<button type="submit" disabled=move || busy.get()>
					{t!("Sign in")}
				</button>
				<Languages />
			</form>
		</main>
	}
}

/// The languages, for someone who can't read the form above.
#[component]
fn Languages() -> impl IntoView {
	let now = crate::language::current();
	let languages = crate::language::LANGUAGES
		.into_iter()
		.map(|l| {
			view! {
				<button
					type="button"
					lang=l.tag
					aria-pressed=(l == now).to_string()
					on:click=move |_| crate::language::choose(l.tag)
				>
					{l.name}
				</button>
			}
		})
		.collect_view();
	view! {
		<div class="segmented-buttons auth-languages" role="group" aria-label=t!("Language")>
			{languages}
		</div>
	}
}

#[component]
fn SetupForm(token: String, on_done: Callback<User>) -> impl IntoView {
	let token = RwSignal::new(token);
	let username = RwSignal::new("admin".to_owned());
	let password = RwSignal::new(String::new());
	let confirm = RwSignal::new(String::new());
	let error = RwSignal::new(None::<String>);
	let busy = RwSignal::new(false);
	let submit = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		if password.get_untracked() != confirm.get_untracked() {
			error.set(Some(t!("The passwords don't match.").into()));
			return;
		}
		busy.set(true);
		let req = SetupRequest {
			token: token.get_untracked(),
			username: username.get_untracked(),
			password: password.get_untracked(),
		};
		spawn_local(async move {
			match api::post::<_, User>("/api/auth/setup", &req).await {
				Ok(user) => on_done.run(user),
				Err(e) => error.set(Some(e.0)),
			}
			busy.set(false);
		});
	};
	view! {
		<main class="auth">
			<form class="auth-card" on:submit=submit>
				<span class="auth-mark">
					<Mark />
				</span>
				<h1>{t!("Welcome to SSMW")}</h1>
				<p class="auth-hint">{t!("Create the first administrator. The setup token is printed in the server log.")}</p>
				<label>{t!("Setup token")} <input type="text" required bind:value=token /></label>
				<label>
					{t!("Administrator user name")} <input type="text" autocomplete="username" required bind:value=username />
				</label>
				<label>
					{t!("Password (at least 10 characters)")}
					<input type="password" autocomplete="new-password" minlength="10" required bind:value=password />
				</label>
				<label>
					{t!("Repeat password")} <input type="password" autocomplete="new-password" required bind:value=confirm />
				</label>
				<Show when=move || error.get().is_some()>
					<p class="auth-error" role="alert">
						{move || error.get()}
					</p>
				</Show>
				<button type="submit" disabled=move || busy.get()>
					{t!("Create administrator")}
				</button>
				<Languages />
			</form>
		</main>
	}
}

/// Signs out and tells the gate.
pub(crate) fn sign_out(done: Callback<()>) {
	spawn_local(async move {
		let _ = api::post_empty("/api/auth/logout").await;
		done.run(());
	});
}
