//! First-run setup and sign-in screens (a password, or a sign-in service); decides whether the shell is shown.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::User;
use ssmw_protocol::http::{AuthMode, AuthStatus, LoginRequest, SERVICE_START, SetupRequest, SignInProblem};
use ssmw_ui_kit::Mark;

use crate::api;
use crate::features::settings::accounts::Me;
use crate::features::shell::app::Shell;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
	Loading,
	Setup {
		token: String,
	},
	/// The name of the sign-in service, when there is one.
	Login(Option<String>),
	SignedIn(Me),
	Unreachable(String),
}

/// What the page's address says after `name=`.
fn from_address(name: &str) -> String {
	let search = window().location().search().unwrap_or_default();
	search
		.trim_start_matches('?')
		.split('&')
		.find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
		.unwrap_or_default()
		.to_owned()
}

/// Why the sign-in service sent somebody back without letting them in.
fn problem(code: &str) -> Option<&'static str> {
	Some(match SignInProblem::parse(code)? {
		SignInProblem::Denied => t!("You were not signed in."),
		SignInProblem::NotAllowed => {
			t!("You have an account there, but it may not use this SSMW. Ask an SSMW administrator.")
		}
		SignInProblem::Expired => t!("That took too long, or began in another window. Try again."),
		SignInProblem::Failed => t!("The sign-in service didn't answer as it should. SSMW's log says more."),
	})
}

/// Root of the app: loads the auth status, then shows setup, sign-in or the shell.
#[component]
pub(crate) fn Gate() -> impl IntoView {
	let phase = RwSignal::new(Phase::Loading);
	// `SSMW_READ_ONLY`, as the status said.
	let read_only = RwSignal::new(false);
	let service = StoredValue::new(None::<String>);
	let refresh = move || {
		spawn_local(async move {
			let status = api::get::<AuthStatus>("/api/auth/status").await;
			if let Ok(s) = &status {
				read_only.set(s.read_only);
				service.set_value(s.service.clone());
			}
			phase.set(match status {
				Ok(AuthStatus {
					user: Some(user),
					mode,
					has_password,
					..
				}) => Phase::SignedIn(Me {
					user,
					mode,
					has_password,
				}),
				// The proxy signs people in: there is no sign-in page to show.
				Ok(AuthStatus {
					mode: AuthMode::Proxy, ..
				}) => Phase::Unreachable(proxy_refused().to_owned()),
				Ok(AuthStatus {
					setup_required: true,
					service,
					..
					// With a service only whoever has the link: everybody else signs in there.
				}) if service.is_none() || !from_address("token").is_empty() => Phase::Setup {
					token: from_address("token"),
				},
				Ok(s) => Phase::Login(s.service),
				Err(e) => Phase::Unreachable(e.0),
			});
		});
	};
	refresh();
	let signed_in = Callback::new(move |_: User| {
		// Drop `?token=…` or `?signin=…` from the address bar.
		let _ = window()
			.history()
			.and_then(|h| h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some("/")));
		refresh();
	});
	let signed_out = Callback::new(move |()| phase.set(Phase::Login(service.get_value())));

	move || match phase.get() {
		Phase::Loading => view! {
			<div class="splash">
				<Mark filling=true />
				{t!("Loading…")}
			</div>
		}
		.into_any(),
		Phase::Setup { token } => view! { <SetupForm token=token on_done=signed_in /> }.into_any(),
		Phase::Login(service) => view! { <LoginForm service=service on_done=signed_in /> }.into_any(),
		Phase::SignedIn(me) => {
			view! { <Shell me=me read_only=read_only.get_untracked() on_sign_out=signed_out /> }.into_any()
		}
		Phase::Unreachable(message) => refused(message),
	}
}

fn proxy_refused() -> &'static str {
	t!(
		"SSMW can't sign you in with what the sign-in proxy sent: your account may be missing or disabled. Ask an SSMW administrator."
	)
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
fn LoginForm(service: Option<String>, on_done: Callback<User>) -> impl IntoView {
	let username = RwSignal::new(String::new());
	let password = RwSignal::new(String::new());
	let error = RwSignal::new(problem(&from_address("signin")).map(str::to_owned));
	let busy = RwSignal::new(false);
	// With a service, a password is the administrators' way in: out of everybody else's way.
	let with_password = RwSignal::new(service.is_none());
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
				{service
					.map(|name| {
						view! {
							<button
								type="button"
								class="primary"
								on:click=move |_| {
									let _ = window().location().assign(SERVICE_START);
								}
							>
								{t!("Sign in with {0}", 0 = name)}
							</button>
							<button type="button" class="link-button" hidden=with_password on:click=move |_| with_password.set(true)>
								{t!("Administrators: sign in with a password")}
							</button>
						}
					})}
				<Show when=move || with_password.get()>
					<label>{t!("User name")} <input type="text" autocomplete="username" required bind:value=username /></label>
					<label>
						{t!("Password")} <input type="password" autocomplete="current-password" required bind:value=password />
					</label>
				</Show>
				<Show when=move || error.get().is_some()>
					<p class="auth-error" role="alert">
						{move || error.get()}
					</p>
				</Show>
				<Show when=move || with_password.get()>
					<button type="submit" disabled=move || busy.get()>
						{t!("Sign in")}
					</button>
				</Show>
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
