//! API tokens in Settings, Account: what scripts and other programs sign in to SSMW with.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::ApiToken;
use ssmw_protocol::{AccountCall, Reply};
use ssmw_ui_kit::{Question, icon, use_confirm};

use crate::connection::use_link;
use crate::features::query::history::when;

/// How long a token can last, in days.
const DAYS: [u16; 5] = [7, 30, 90, 180, ApiToken::MAX_DAYS];

/// A token that was just made: its name, and the text nobody shows again.
type Made = Option<(String, String)>;

fn made_box(made: RwSignal<Made>) -> impl IntoView {
	move || {
		made.get().map(|(name, text)| {
			let copied = text.clone();
			view! {
				<div class="callout" role="status">
					<p>
						<strong>{t!("The token {0}: copy it now, it isn't shown again.", 0 = name)}</strong>
					</p>
					<p class="mono token-text">{text}</p>
					<div class="form-actions">
						<button type="button" on:click=move |_| crate::files::copy_text(&copied)>
							{icon("copy")}
							{t!("Copy")}
						</button>
						<button type="button" on:click=move |_| made.set(None)>
							{t!("Close")}
						</button>
					</div>
				</div>
			}
		})
	}
}

/// The user's tokens, and a form for another.
pub(super) fn tokens() -> impl IntoView {
	let api = use_link();
	let confirm = use_confirm();
	let list = RwSignal::new(Vec::<ApiToken>::new());
	let failed = RwSignal::new(None::<String>);
	let made = RwSignal::new(Made::None);
	let (name, days, reads_only) = (
		RwSignal::new(String::new()),
		RwSignal::new(DAYS[2]),
		RwSignal::new(true),
	);
	let busy = RwSignal::new(false);
	let reload = move || {
		spawn_local(async move {
			match api.call(AccountCall::Tokens).await {
				Ok(Reply::ApiTokens(tokens)) => {
					let _ = list.try_set(tokens);
				}
				Ok(_) => {}
				Err(e) => {
					let _ = failed.try_set(Some(e.message));
				}
			}
		});
	};
	reload();
	let submit = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		if busy.get_untracked() {
			return;
		}
		if name.with_untracked(|n| n.trim().is_empty()) {
			failed.set(Some(t!("Give the token a name: what will use it?").to_owned()));
			return;
		}
		failed.set(None);
		made.set(None);
		busy.set(true);
		let call = AccountCall::CreateToken {
			name: name.get_untracked(),
			days: days.get_untracked(),
			reads_only: reads_only.get_untracked(),
		};
		spawn_local(async move {
			let result = api.call(call).await;
			let _ = busy.try_set(false);
			match result {
				Ok(Reply::TokenMade { token, text }) => {
					let _ = made.try_set(Some((token.name, text.expose().to_owned())));
					let _ = name.try_set(String::new());
					reload();
				}
				Ok(_) => {}
				Err(e) => {
					let _ = failed.try_set(Some(e.message));
				}
			}
		});
	};
	let delete = move |token: ApiToken| {
		let question = t!(
			"Delete the token {0}? Programs that use it can't sign in any more.",
			0 = token.name.as_str()
		);
		confirm.ask(Question::new(&question, t!("Delete token")).danger(), move || {
			spawn_local(async move {
				if let Err(e) = api.call(AccountCall::DeleteToken { id: token.id }).await {
					let _ = failed.try_set(Some(e.message));
				}
				reload();
			});
		});
	};
	let rows = move || {
		list
			.get()
			.into_iter()
			.map(|token| {
				let gone = token.clone();
				let over = js_sys::Date::now() >= millis(token.expires_at.0);
				view! {
					<tr>
						<th scope="row">
							<bdi>{token.name.clone()}</bdi>
						</th>
						<td>{if token.reads_only { t!("Reads only") } else { t!("What you may do") }}</td>
						<td>{if over { t!("Expired").to_owned() } else { when(token.expires_at.0) }}</td>
						<td>{token.last_used_at.map_or_else(|| t!("Never").to_owned(), |at| when(at.0))}</td>
						<td class="row-actions">
							<button
								class="ghost"
								aria-label=t!("Delete {0}", 0 = token.name.clone())
								on:click=move |_| delete(gone.clone())
							>
								{t!("Delete")}
							</button>
						</td>
					</tr>
				}
			})
			.collect_view()
	};
	view! {
		<form class="account-form" novalidate on:submit=submit>
			<h3 id="tokens-heading">{t!("API tokens")}</h3>
			<p class="hint">
				{t!(
					"For scripts and other programs that run queries through SSMW. A token does what you may do, on your saved servers."
				)}
			</p>
			<label class="field">
				<span>{t!("Token name")}</span>
				<input
					type="text"
					autocomplete="off"
					maxlength=ApiToken::MAX_NAME_CHARS
					prop:value=move || name.get()
					on:input=move |ev| name.set(event_target_value(&ev))
				/>
			</label>
			<label class="field">
				<span>{t!("Lasts")}</span>
				<select on:change=move |ev| {
					if let Ok(n) = event_target_value(&ev).parse() {
						days.set(n);
					}
				}>
					{DAYS
						.into_iter()
						.map(|n| {
							view! {
								<option value=n selected=move || days.get() == n>
									{tn!(n, "{n} day", "{n} days")}
								</option>
							}
						})
						.collect_view()}
				</select>
			</label>
			<label class="check">
				<input type="checkbox" bind:checked=reads_only />
				{t!("Only statements that read")}
			</label>
			<p class="auth-error message-line" role="alert">
				{move || failed.get()}
			</p>
			<div class="form-actions">
				<button type="submit" class="primary" aria-disabled=move || busy.get().to_string()>
					{t!("Create token")}
				</button>
			</div>
		</form>
		{made_box(made)}
		<table class="details-table boxed" aria-labelledby="tokens-heading" hidden=move || list.with(Vec::is_empty)>
			<thead>
				<tr>
					<th scope="col">{t!("Name")}</th>
					<th scope="col">{t!("What it may do")}</th>
					<th scope="col">{t!("Until")}</th>
					<th scope="col">{t!("Last used")}</th>
					<th scope="col">
						<span class="visually-hidden">{t!("Actions")}</span>
					</th>
				</tr>
			</thead>
			<tbody>{rows}</tbody>
		</table>
	}
}

#[allow(clippy::cast_precision_loss, reason = "a moment, far below the limit")]
const fn millis(ms: i64) -> f64 {
	ms as f64
}
