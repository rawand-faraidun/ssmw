//! Database Mail (SSMS: Management → Database Mail): turning it on, its queue, accounts (the SMTP servers it sends
//! through), profiles (accounts in the order they are tried), the system parameters, a test message, and what it sent
//! lately. An account is saved on the server (its SMTP password never goes through a query window); everything else
//! runs as a script in a query window, and Open as script shows it first.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::mail::{
	MailAccount, MailAccountChange, MailAuth, MailForm, MailParameter, MailProfile, parameter_problems, recipients_fit,
};
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::mail as script;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

fn auth_key(a: &MailAuth) -> &'static str {
	match a {
		MailAuth::Anonymous => "anonymous",
		MailAuth::Windows => "windows",
		MailAuth::Basic { .. } => "basic",
	}
}

fn auth_text(a: &MailAuth) -> String {
	match a {
		MailAuth::Anonymous => t!("No sign-in").to_owned(),
		MailAuth::Windows => t!("The service account").to_owned(),
		MailAuth::Basic { user } => user.clone(),
	}
}

/// What was changed goes on top of what the server has now: a field nobody edited here takes the new value.
fn rebase<T: PartialEq + Clone>(before: &T, now: &mut T, fresh: &T) {
	if now == before {
		now.clone_from(fresh);
	}
}

fn rebase_account(before: &MailAccount, now: &mut MailAccount, fresh: &MailAccount) {
	now.id = fresh.id;
	rebase(&before.name, &mut now.name, &fresh.name);
	rebase(&before.description, &mut now.description, &fresh.description);
	rebase(&before.email, &mut now.email, &fresh.email);
	rebase(&before.display_name, &mut now.display_name, &fresh.display_name);
	rebase(&before.reply_to, &mut now.reply_to, &fresh.reply_to);
	rebase(&before.server, &mut now.server, &fresh.server);
	rebase(&before.port, &mut now.port, &fresh.port);
	rebase(&before.ssl, &mut now.ssl, &fresh.ssl);
	rebase(&before.auth, &mut now.auth, &fresh.auth);
}

fn rebase_profile(before: &MailProfile, now: &mut MailProfile, fresh: &MailProfile) {
	now.id = fresh.id;
	rebase(&before.name, &mut now.name, &fresh.name);
	rebase(&before.description, &mut now.description, &fresh.description);
	rebase(&before.accounts, &mut now.accounts, &fresh.accounts);
	rebase(&before.public, &mut now.public, &fresh.public);
	rebase(&before.default, &mut now.default, &fresh.default);
}

/// The account being edited, after the page was read again; `None` closes its editor (the server has the changes).
fn account_after(
	edit: Option<(Option<MailAccount>, MailAccount)>,
	form: &MailForm,
	ran: bool,
) -> Option<(Option<MailAccount>, MailAccount)> {
	let (before, mut now) = edit?;
	let fresh = match &before {
		Some(b) => form.accounts.iter().find(|a| a.id == b.id),
		None if ran => form
			.accounts
			.iter()
			.find(|a| a.name.eq_ignore_ascii_case(now.name.trim())),
		None => None,
	};
	if let (Some(b), Some(f)) = (&before, fresh) {
		rebase_account(b, &mut now, f);
	}
	if ran && let Some(f) = fresh {
		let mut same = now.clone();
		same.id = f.id;
		if same == *f {
			return None;
		}
		if before.is_none() {
			return Some((None, now));
		}
	}
	Some((fresh.cloned(), now))
}

/// The profile being edited, like [`account_after`].
fn profile_after(
	edit: Option<(Option<MailProfile>, MailProfile)>,
	form: &MailForm,
	ran: bool,
) -> Option<(Option<MailProfile>, MailProfile)> {
	let (before, mut now) = edit?;
	let fresh = match &before {
		Some(b) => form.profiles.iter().find(|p| p.id == b.id),
		None if ran => form
			.profiles
			.iter()
			.find(|p| p.name.eq_ignore_ascii_case(now.name.trim())),
		None => None,
	};
	if let (Some(b), Some(f)) = (&before, fresh) {
		rebase_profile(b, &mut now, f);
	}
	if ran && fresh.is_some_and(|f| script::mail_profile_script(Some(f), &now).is_empty()) {
		return None;
	}
	Some((fresh.cloned(), now))
}

/// Why a test message can't go out yet.
fn test_problem(form: &MailForm, profile: &str, to: &str) -> Option<&'static str> {
	if !form.enabled {
		Some(t!("Turn on Database Mail first."))
	} else if profile.is_empty() {
		Some(t!("Add a profile first: it says which account sends."))
	} else if to.trim().is_empty() {
		Some(t!("Give the address it goes to."))
	} else if !recipients_fit(to) {
		Some(t!(
			"That doesn't look like an e-mail address (split several with a semicolon)."
		))
	} else {
		None
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn MailView(doc: u32, connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let operator = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = StoredValue::new(open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	}));
	let form = RwSignal::new(None::<Result<MailForm, String>>);
	// The account and profile being edited: as read (`None`: a new one) and as changed.
	let account = RwSignal::new(None::<(Option<MailAccount>, MailAccount)>);
	let password = RwSignal::new(String::new());
	let profile = RwSignal::new(None::<(Option<MailProfile>, MailProfile)>);
	let adding = RwSignal::new(String::new());
	let parameters = RwSignal::new(Vec::<MailParameter>::new());
	let test = RwSignal::new((
		String::new(),
		String::new(),
		t!("Database Mail test").to_owned(),
		String::new(),
	));
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	// A script ran in a query window: coming back here reads the page again.
	let sent = RwSignal::new(false);
	// The same for one that was only opened there: it may have been run.
	let stale = StoredValue::new(false);
	// What gets the focus once the page was read again.
	let focus_next = StoredValue::new(None::<String>);
	let id = move |what: &str| format!("mail-{doc}-{what}");
	// Edits stay, on top of what is read; an editor whose changes the server has closes.
	let load = move || {
		let ran = sent.get_untracked() || stale.get_value();
		spawn_local(async move {
			let read = match api.call(ServerCall::MailForm { connection }).await.map(|r| match r {
				Reply::MailForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = sent.try_set(false);
			stale.try_set_value(false);
			let old = match form.try_get_untracked().flatten() {
				Some(Ok(f)) => Some(f),
				_ => None,
			};
			// A page already showing stays, with its edits, when the server doesn't answer.
			if let (Err(e), true) = (&read, old.is_some()) {
				let _ = status.try_set(Some(Err(e.clone())));
				return;
			}
			if let Ok(f) = &read {
				let _ = parameters.try_update(|now| {
					let edits = std::mem::replace(now, f.parameters.clone());
					let was = old.map(|o| o.parameters).unwrap_or_default();
					for p in now {
						let value = |all: &[MailParameter]| all.iter().find(|x| x.name == p.name).map(|x| x.value.clone());
						if let Some(edit) = value(&edits)
							&& value(&was).is_some_and(|w| w != edit)
						{
							p.value = edit;
						}
					}
				});
				let _ = account.try_update(|a| *a = account_after(a.take(), f, ran));
				let _ = profile.try_update(|p| *p = profile_after(p.take(), f, ran));
				let _ = test.try_update(|t| {
					if !f.profiles.iter().any(|p| p.name == t.0) {
						t.0 = f
							.profiles
							.iter()
							.find(|p| p.default)
							.or_else(|| f.profiles.first())
							.map(|p| p.name.clone())
							.unwrap_or_default();
					}
				});
			}
			let _ = form.try_set(Some(read));
			if let Some(next) = focus_next.try_update_value(Option::take).flatten() {
				crate::features::admin::job::focus_id(next);
			}
		});
	};
	load();
	// F5, and coming back after a script ran, read it again.
	Effect::new(move |seen: Option<(u32, bool)>| {
		let now = (docs.refresh.get(), docs.active.get() == doc);
		if let Some((n, was_active)) = seen
			&& now.1
			&& (now.0 != n || (!was_active && (sent.get_untracked() || stale.get_value())))
		{
			load();
		}
		now
	});
	let read = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).cloned());
	let can_change = move || operator && form.with(|f| matches!(f, Some(Ok(f)) if f.can_change));
	let to_window = move |text: String| {
		docs.open_query(connection, server.get_value(), None, Some(text));
		stale.set_value(true);
	};
	let run = move |text: String, question: String, verb: &'static str, always: bool| {
		crate::workspace::confirm_change(confirm, open, connection, &question, verb, always, move || {
			docs.open_query_and_run(connection, server.get_value(), None, text);
			sent.set(true);
			status.set(None);
		});
	};

	// Accounts.
	let account_change = move |real: bool| {
		account.with(|a| {
			a.as_ref().map(|(before, now)| MailAccountChange {
				original: before.as_ref().map(|b| b.name.clone()),
				account: now.clone(),
				password: password
					.with(|p| (!p.is_empty()).then(|| Secret(if real { p.clone() } else { "*".repeat(p.chars().count()) }))),
			})
		})
	};
	let account_problems = move || account_change(false).map(|c| c.problems()).unwrap_or_default();
	let save_account = move || {
		let Some(change) = account_change(true) else { return };
		let seen = account.with_untracked(|a| a.as_ref().and_then(|(b, _)| b.clone()));
		let name = change.account.name.trim().to_owned();
		let question = if seen.is_some() {
			t!("Change the account {0}?", 0 = name.clone())
		} else {
			t!("Add the account {0}?", 0 = name.clone())
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Save"), false, move || {
			busy.set(true);
			spawn_local(async move {
				let call = ServerCall::SaveMailAccount {
					connection,
					change: Box::new(change),
					seen: seen.map(Box::new),
				};
				let result = api.call(call).await;
				let _ = busy.try_set(false);
				match result {
					Ok(_) => {
						let _ = account.try_set(None);
						let _ = password.try_set(String::new());
						let _ = status.try_set(Some(Ok(t!("Account {0} saved.", 0 = name))));
						focus_next.try_set_value(Some(id("new-account")));
						load();
					}
					Err(e) => {
						let _ = status.try_set(Some(Err(e.message)));
					}
				}
			});
		});
	};
	let account_script = move || {
		account_change(false).map(|c| {
			let before = account.with_untracked(|a| a.as_ref().and_then(|(b, _)| b.clone()));
			script::mail_account_script(&c, before.as_ref(), false)
		})
	};
	let set_account = move |f: fn(&mut MailAccount, String)| {
		move |ev: leptos::ev::Event| {
			let v = event_target_value(&ev);
			account.update(|a| {
				if let Some((_, now)) = a {
					f(now, v);
				}
			});
		}
	};
	let account_field = move |key: &'static str,
	                          label: &'static str,
	                          get: fn(&MailAccount) -> String,
	                          set: fn(&mut MailAccount, String)| {
		view! {
			<label>
				{label}
				<input
					id=id(key)
					prop:value=move || account.with(|a| a.as_ref().map(|(_, n)| get(n)).unwrap_or_default())
					on:input=set_account(set)
				/>
			</label>
		}
	};
	// The editors are drawn again only when one opens or closes (an edit keeps the focus where it is).
	let editing_account = Memo::new(move |_| account.with(Option::is_some));
	let editing_profile = Memo::new(move |_| profile.with(Option::is_some));
	let account_editor = move || {
		editing_account.get().then(|| {
			view! {
				<fieldset class="card">
					<legend>
						{move || {
							account
								.with(|a| a.as_ref().and_then(|(b, _)| b.as_ref().map(|b| b.name.clone())))
								.map_or_else(|| t!("New account").to_owned(), |n| t!("Account {0}", 0 = n))
						}}
					</legend>
					<div class="form-grid">
						{account_field("account-name", t!("Name"), |a| a.name.clone(), |a, v| a.name = v)}
						{account_field(
							"account-description",
							t!("Description"),
							|a| a.description.clone(),
							|a, v| a.description = v,
						)} {account_field("account-email", t!("E-mail address"), |a| a.email.clone(), |a, v| a.email = v)}
						{account_field(
							"account-display",
							t!("Display name"),
							|a| a.display_name.clone(),
							|a, v| a.display_name = v,
						)} {account_field("account-reply", t!("Reply to"), |a| a.reply_to.clone(), |a, v| a.reply_to = v)}
						{account_field("account-server", t!("SMTP server"), |a| a.server.clone(), |a, v| a.server = v)}
						<label>
							{t!("Port")}
							<input
								type="number"
								min="1"
								max="65535"
								prop:value=move || {
									account
										.with(|a| {
											a.as_ref().map(|(_, n)| n.port).filter(|p| *p != 0).map(|p| p.to_string()).unwrap_or_default()
										})
								}
								on:input=set_account(|a, v| a.port = v.trim().parse().unwrap_or(0))
							/>
						</label> <label class="check">
							<input
								type="checkbox"
								prop:checked=move || account.with(|a| a.as_ref().is_some_and(|(_, n)| n.ssl))
								on:change=move |ev| {
									let on = event_target_checked(&ev);
									account
										.update(|a| {
											if let Some((_, n)) = a {
												n.ssl = on;
											}
										});
								}
							/>
							{t!("The server needs a secure connection (SSL)")}
						</label>
						<label>
							{t!("Sign-in")}
							<select on:change=move |ev| {
								let v = event_target_value(&ev);
								account
									.update(|a| {
										if let Some((_, n)) = a {
											n.auth = match v.as_str() {
												"windows" => MailAuth::Windows,
												"basic" => {
													MailAuth::Basic {
														user: match &n.auth {
															MailAuth::Basic { user } => user.clone(),
															_ => String::new(),
														},
													}
												}
												_ => MailAuth::Anonymous,
											};
										}
									});
							}>
								{[
									("anonymous", t!("None (anonymous)")),
									("windows", t!("As SQL Server's service account")),
									("basic", t!("With a user name and password")),
								]
									.into_iter()
									.map(|(key, text)| {
										view! {
											<option
												value=key
												prop:selected=move || {
													account.with(|a| a.as_ref().is_some_and(|(_, n)| auth_key(&n.auth) == key))
												}
											>
												{text}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
						<Show when=move || {
							account.with(|a| a.as_ref().is_some_and(|(_, n)| matches!(n.auth, MailAuth::Basic { .. })))
						}>
							<label>
								{t!("User name")}
								<input
									autocomplete="off"
									prop:value=move || {
										account
											.with(|a| match a.as_ref().map(|(_, n)| &n.auth) {
												Some(MailAuth::Basic { user }) => user.clone(),
												_ => String::new(),
											})
									}
									on:input=set_account(|a, v| a.auth = MailAuth::Basic { user: v })
								/>
							</label>
							<label>
								{t!("Password")}
								<input
									type="password"
									autocomplete="new-password"
									prop:value=move || password.get()
									on:input=move |ev| password.set(event_target_value(&ev))
								/>
								<span class="hint">
									{move || {
										account
											.with(|a| a.as_ref().is_some_and(|(b, _)| b.is_some()))
											.then(|| t!("Empty: the stored one stays."))
									}}
								</span>
							</label>
						</Show>
					</div>
					{move || {
						let problems = account_problems();
						(!problems.is_empty())
							.then(|| {
								view! {
									<ul class="problems">
										{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
									</ul>
								}
							})
					}}
					<div class="inline-fields">
						<button
							class="flat"
							on:click=move |_| {
								account.set(None);
								password.set(String::new());
								crate::features::admin::job::focus_id(id("new-account"));
							}
						>
							{t!("Cancel")}
						</button>
						<button
							class="flat"
							disabled=move || !account_problems().is_empty() || account_script().is_none_or(|s| s.is_empty())
							on:click=move |_| {
								if let Some(text) = account_script() {
									to_window(text);
								}
							}
						>
							{icon("file-code")}
							{t!("Open as script")}
						</button>
						<button
							class="primary"
							disabled=move || {
								busy.get() || !account_problems().is_empty() || account_script().is_none_or(|s| s.is_empty())
							}
							on:click=move |_| save_account()
						>
							{t!("Save")}
						</button>
					</div>
				</fieldset>
			}
		})
	};

	// Profiles.
	let profile_problems = move || {
		let others: Vec<String> = form.with(|f| match f {
			Some(Ok(f)) => {
				let id = profile.with(|p| p.as_ref().and_then(|(b, _)| b.as_ref().map(|b| b.id)));
				f.profiles
					.iter()
					.filter(|p| Some(p.id) != id)
					.map(|p| p.name.clone())
					.collect()
			}
			_ => Vec::new(),
		});
		let others: Vec<&str> = others.iter().map(String::as_str).collect();
		profile.with(|p| p.as_ref().map(|(_, now)| now.problems(&others)).unwrap_or_default())
	};
	let profile_script = move || {
		profile.with(|p| {
			p.as_ref()
				.map(|(before, now)| script::mail_profile_script(before.as_ref(), now))
		})
	};
	let apply_profile = move || {
		let Some(text) = profile_script() else { return };
		let (name, new) = profile.with_untracked(|p| {
			p.as_ref()
				.map(|(b, n)| (n.name.trim().to_owned(), b.is_none()))
				.unwrap_or_default()
		});
		let question = if new {
			t!("Add the profile {0}?", 0 = name)
		} else {
			t!("Change the profile {0}?", 0 = name)
		};
		// The editor closes once the page is read again and the server has the changes.
		run(text, question, t!("Apply"), false);
	};
	let move_account = move |at: usize, by: isize| {
		profile.update(|p| {
			if let Some((_, now)) = p {
				let to = at.saturating_add_signed(by);
				if to < now.accounts.len() && at < now.accounts.len() {
					now.accounts.swap(at, to);
				}
			}
		});
		// The focus goes along; at an end that button is off, so to the other one.
		let last = profile
			.with_untracked(|p| p.as_ref().map_or(0, |(_, n)| n.accounts.len()))
			.saturating_sub(1);
		let to = at.saturating_add_signed(by).min(last);
		let up = if to == 0 { false } else { to == last || by < 0 };
		crate::features::admin::job::focus_id(id(&format!("{}-{to}", if up { "up" } else { "down" })));
	};
	let profile_editor = move || {
		editing_profile.get().then(|| {
			let all_accounts = read().map(|f| f.accounts).unwrap_or_default();
			view! {
				<fieldset class="card">
					<legend>
						{move || {
							profile
								.with(|p| p.as_ref().and_then(|(b, _)| b.as_ref().map(|b| b.name.clone())))
								.map_or_else(|| t!("New profile").to_owned(), |n| t!("Profile {0}", 0 = n))
						}}
					</legend>
					<div class="form-grid">
						<label>
							{t!("Name")}
							<input
								id=id("profile-name")
								prop:value=move || profile.with(|p| p.as_ref().map(|(_, n)| n.name.clone()).unwrap_or_default())
								on:input=move |ev| {
									let v = event_target_value(&ev);
									profile
										.update(|p| {
											if let Some((_, n)) = p {
												n.name = v;
											}
										});
								}
							/>
						</label>
						<label>
							{t!("Description")}
							<input
								prop:value=move || {
									profile.with(|p| p.as_ref().map(|(_, n)| n.description.clone()).unwrap_or_default())
								}
								on:input=move |ev| {
									let v = event_target_value(&ev);
									profile
										.update(|p| {
											if let Some((_, n)) = p {
												n.description = v;
											}
										});
								}
							/>
						</label>
						<label class="check">
							<input
								type="checkbox"
								prop:checked=move || profile.with(|p| p.as_ref().is_some_and(|(_, n)| n.public))
								on:change=move |ev| {
									let on = event_target_checked(&ev);
									profile
										.update(|p| {
											if let Some((_, n)) = p {
												n.public = on;
												n.default &= on;
											}
										});
								}
							/>
							{t!("Public: every msdb user in DatabaseMailUserRole may send with it")}
						</label>
						<label class="check">
							<input
								type="checkbox"
								disabled=move || !profile.with(|p| p.as_ref().is_some_and(|(_, n)| n.public))
								prop:checked=move || profile.with(|p| p.as_ref().is_some_and(|(_, n)| n.default))
								on:change=move |ev| {
									let on = event_target_checked(&ev);
									profile
										.update(|p| {
											if let Some((_, n)) = p {
												n.default = on;
											}
										});
								}
							/>
							{t!("The default public profile")}
						</label>
					</div>
					<h3>{t!("Accounts, in the order they are tried")}</h3>
					<ol class="ordered-list">
						{move || {
							let accounts = profile.with(|p| p.as_ref().map(|(_, n)| n.accounts.clone()).unwrap_or_default());
							let last = accounts.len().saturating_sub(1);
							accounts
								.into_iter()
								.enumerate()
								.map(|(i, name)| {
									let gone = name.clone();
									view! {
										<li>
											<span>{name.clone()}</span>
											<button
												class="ghost"
												id=id(&format!("up-{i}"))
												aria-label=t!("Move {0} up", 0 = name.clone())
												disabled=i == 0
												on:click=move |_| move_account(i, -1)
											>
												{icon("arrow-up")}
											</button>
											<button
												class="ghost"
												id=id(&format!("down-{i}"))
												aria-label=t!("Move {0} down", 0 = name.clone())
												disabled=i == last
												on:click=move |_| move_account(i, 1)
											>
												{icon("arrow-down")}
											</button>
											<button
												class="ghost"
												aria-label=t!("Remove {0}", 0 = name)
												on:click=move |_| {
													let gone = gone.clone();
													profile
														.update(|p| {
															if let Some((_, n)) = p {
																n.accounts.retain(|a| *a != gone);
															}
														});
													crate::features::admin::job::focus_id(id("add-account"));
												}
											>
												{icon("x")}
											</button>
										</li>
									}
								})
								.collect_view()
						}}
					</ol>
					<div class="inline-fields">
						<label>
							{t!("Add an account")}
							<select id=id("add-account") on:change=move |ev| adding.set(event_target_value(&ev))>
								<option value="" prop:selected=move || adding.with(String::is_empty)>
									{t!("(pick one)")}
								</option>
								{all_accounts
									.into_iter()
									.map(|a| {
										let name = a.name.clone();
										let me = a.name.clone();
										let taken = a.name.clone();
										view! {
											<option
												value=name
												prop:selected=move || adding.with(|x| *x == me)
												disabled=move || {
													profile.with(|p| p.as_ref().is_some_and(|(_, n)| n.accounts.contains(&taken)))
												}
											>
												{a.name}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
						<button
							class="ghost"
							disabled=move || adding.with(String::is_empty)
							on:click=move |_| {
								let a = adding.get_untracked();
								profile
									.update(|p| {
										if let Some((_, n)) = p && !n.accounts.contains(&a) {
											n.accounts.push(a);
										}
									});
								adding.set(String::new());
								crate::features::admin::job::focus_id(id("add-account"));
							}
						>
							{icon("plus")}
							{t!("Add")}
						</button>
					</div>
					{move || {
						let problems = profile_problems();
						(!problems.is_empty())
							.then(|| {
								view! {
									<ul class="problems">
										{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
									</ul>
								}
							})
					}}
					<div class="inline-fields">
						<button
							class="flat"
							on:click=move |_| {
								profile.set(None);
								crate::features::admin::job::focus_id(id("new-profile"));
							}
						>
							{t!("Cancel")}
						</button>
						<button
							class="flat"
							disabled=move || !profile_problems().is_empty() || profile_script().is_none_or(|s| s.is_empty())
							on:click=move |_| {
								if let Some(text) = profile_script() {
									to_window(text);
								}
							}
						>
							{icon("file-code")}
							{t!("Open as script")}
						</button>
						<button
							class="primary"
							disabled=move || {
								sent.get() || !profile_problems().is_empty() || profile_script().is_none_or(|s| s.is_empty())
							}
							on:click=move |_| apply_profile()
						>
							{t!("Apply")}
						</button>
					</div>
				</fieldset>
			}
		})
	};

	let body = move |f: MailForm| {
		if !f.available {
			return view! { <p class="empty">{t!("This edition of SQL Server has no Database Mail.")}</p> }.into_any();
		}
		let editable = can_change();
		let whole = StoredValue::new(f.clone());
		let test_why = move || whole.with_value(|f| test.with(|t| test_problem(f, &t.0, &t.1)));
		let accounts = f.accounts.clone();
		let profiles = f.profiles.clone();
		let profile_names: Vec<String> = f.profiles.iter().map(|p| p.name.clone()).collect();
		let items = f.items.clone();
		let log = f.log.clone();
		let parameters_before = StoredValue::new(f.parameters.clone());
		let parameters_wrong =
			move || parameters.with(|after| parameters_before.with_value(|before| parameter_problems(before, after)));
		// Empty while something has to be fixed.
		let parameters_script = move || {
			if !parameters_wrong().is_empty() {
				return String::new();
			}
			parameters.with(|after| parameters_before.with_value(|before| script::mail_parameters_script(before, after)))
		};
		view! {
			<fieldset class="card">
				<legend>{t!("State")}</legend>
				{if f.enabled {
					let started = f.started;
					view! {
						<p>
							{if started {
								t!("Database Mail is on, and its queue sends messages.")
							} else {
								t!("Database Mail is on, but its queue is stopped: messages wait in it.")
							}}
						</p>
						<Show when=move || editable>
							<div class="inline-fields">
								<button
									class="flat"
									on:click=move |_| {
										let question = if started {
											t!("Stop Database Mail's queue? Messages wait until it starts again.")
										} else {
											t!("Start Database Mail's queue?")
										};
										run(
											script::mail_state_script(!started),
											question.to_owned(),
											if started { t!("Stop") } else { t!("Start") },
											started,
										);
									}
								>
									{icon(if started { "square" } else { "play" })}
									{if started { t!("Stop the queue") } else { t!("Start the queue") }}
								</button>
								<button class="flat" on:click=move |_| to_window(script::mail_state_script(!started))>
									{icon("file-code")}
									{t!("Open as script")}
								</button>
							</div>
						</Show>
					}
						.into_any()
				} else {
					view! {
						<p class="warning">{t!("Database Mail is off on this server (Database Mail XPs).")}</p>
						<Show when=move || editable>
							<div class="inline-fields">
								<button
									class="flat"
									on:click=move |_| {
										run(
											script::mail_enable_script(),
											t!("Turn on Database Mail on this server?").to_owned(),
											t!("Turn on"),
											false,
										);
									}
								>
									{icon("power-off")}
									{t!("Turn on")}
								</button>
								<button class="flat" on:click=move |_| to_window(script::mail_enable_script())>
									{icon("file-code")}
									{t!("Open as script")}
								</button>
							</div>
						</Show>
					}
						.into_any()
				}}
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Accounts")}</legend>
				{if accounts.is_empty() {
					view! { <p class="empty">{t!("No accounts yet.")}</p> }.into_any()
				} else {
					view! {
						<div class="table-scroll">
							<table class="details-table">
								<thead>
									<tr>
										<th>{t!("Name")}</th>
										<th>{t!("E-mail address")}</th>
										<th>{t!("SMTP server")}</th>
										<th>{t!("Sign-in")}</th>
										<th>
											<span class="visually-hidden">{t!("Actions")}</span>
										</th>
									</tr>
								</thead>
								<tbody>
									{accounts
										.into_iter()
										.map(|a| {
											let edit = a.clone();
											let name = a.name.clone();
											view! {
												<tr>
													<td>{a.name.clone()}</td>
													<td>{a.email.clone()}</td>
													<td>{format!("{}:{}{}", a.server, a.port, if a.ssl { " (SSL)" } else { "" })}</td>
													<td>{auth_text(&a.auth)}</td>
													<td>
														<Show when=move || editable>
															<button
																class="ghost"
																aria-label=t!("Change {0}", 0 = edit.name.clone())
																on:click={
																	let edit = edit.clone();
																	move |_| {
																		password.set(String::new());
																		account.set(Some((Some(edit.clone()), edit.clone())));
																		crate::features::admin::job::focus_id(id("account-name"));
																	}
																}
															>
																{icon("pencil")}
															</button>
															<button
																class="ghost"
																aria-label=t!("Script deleting {0}", 0 = name.clone())
																title=t!("Script deleting {0}", 0 = name.clone())
																on:click={
																	let name = name.clone();
																	move |_| to_window(script::mail_drop_account_script(&name))
																}
															>
																{icon("file-code")}
															</button>
															<button
																class="ghost"
																aria-label=t!("Delete {0}", 0 = name.clone())
																on:click={
																	let name = name.clone();
																	move |_| {
																		run(
																			script::mail_drop_account_script(&name),
																			t!(
																				"Delete the account {0}? Profiles that use it go on with their other accounts.",
																			0 = name.clone()
																			),
																			t!("Delete"),
																			true,
																		);
																	}
																}
															>
																{icon("trash-2")}
															</button>
														</Show>
													</td>
												</tr>
											}
										})
										.collect_view()}
								</tbody>
							</table>
						</div>
					}
						.into_any()
				}}
				<Show when=move || editable && !editing_account.get()>
					<div class="inline-fields">
						<button
							class="flat"
							id=id("new-account")
							on:click=move |_| {
								password.set(String::new());
								account.set(Some((None, MailAccount::new())));
								crate::features::admin::job::focus_id(id("account-name"));
							}
						>
							{icon("plus")}
							{t!("New account")}
						</button>
					</div>
				</Show>
			</fieldset>
			{account_editor}
			<fieldset class="card">
				<legend>{t!("Profiles")}</legend>
				{if profiles.is_empty() {
					view! { <p class="empty">{t!("No profiles yet: a profile sends through its accounts.")}</p> }.into_any()
				} else {
					view! {
						<div class="table-scroll">
							<table class="details-table">
								<thead>
									<tr>
										<th>{t!("Name")}</th>
										<th>{t!("Accounts")}</th>
										<th>{t!("Public")}</th>
										<th>
											<span class="visually-hidden">{t!("Actions")}</span>
										</th>
									</tr>
								</thead>
								<tbody>
									{profiles
										.into_iter()
										.map(|p| {
											let edit = p.clone();
											let name = p.name.clone();
											view! {
												<tr>
													<td>{p.name.clone()}</td>
													<td>{p.accounts.join(", ")}</td>
													<td>
														{match (p.public, p.default) {
															(true, true) => t!("Yes (the default)"),
															(true, false) => t!("Yes"),
															_ => t!("No"),
														}}
													</td>
													<td>
														<Show when=move || editable>
															<button
																class="ghost"
																aria-label=t!("Change {0}", 0 = edit.name.clone())
																on:click={
																	let edit = edit.clone();
																	move |_| {
																		profile.set(Some((Some(edit.clone()), edit.clone())));
																		crate::features::admin::job::focus_id(id("profile-name"));
																	}
																}
															>
																{icon("pencil")}
															</button>
															<button
																class="ghost"
																aria-label=t!("Script deleting {0}", 0 = name.clone())
																title=t!("Script deleting {0}", 0 = name.clone())
																on:click={
																	let name = name.clone();
																	move |_| to_window(script::mail_drop_profile_script(&name))
																}
															>
																{icon("file-code")}
															</button>
															<button
																class="ghost"
																aria-label=t!("Delete {0}", 0 = name.clone())
																on:click={
																	let name = name.clone();
																	move |_| {
																		run(
																			script::mail_drop_profile_script(&name),
																			t!(
																				"Delete the profile {0}? Messages waiting for it are not sent.",
																			0 = name.clone()
																			),
																			t!("Delete"),
																			true,
																		);
																	}
																}
															>
																{icon("trash-2")}
															</button>
														</Show>
													</td>
												</tr>
											}
										})
										.collect_view()}
								</tbody>
							</table>
						</div>
					}
						.into_any()
				}}
				<Show when=move || editable && !editing_profile.get()>
					<div class="inline-fields">
						<button
							class="flat"
							id=id("new-profile")
							on:click=move |_| {
								profile.set(Some((None, MailProfile::default())));
								crate::features::admin::job::focus_id(id("profile-name"));
							}
						>
							{icon("plus")}
							{t!("New profile")}
						</button>
					</div>
				</Show>
			</fieldset>
			{profile_editor}
			<fieldset class="card">
				<legend>{t!("Send a test e-mail")}</legend>
				<div class="form-grid">
					<label>
						{t!("Profile")}
						<select on:change=move |ev| {
							let v = event_target_value(&ev);
							test.update(|t| t.0 = v);
						}>
							{profile_names
								.into_iter()
								.map(|n| {
									let me = n.clone();
									let value = n.clone();
									view! {
										<option value=value prop:selected=move || test.with(|t| t.0 == me)>
											{n}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<label>
						{t!("To (addresses split by ;)")}
						<input
							type="text"
							inputmode="email"
							autocomplete="off"
							prop:value=move || test.with(|t| t.1.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								test.update(|t| t.1 = v);
							}
						/>
					</label>
					<label>
						{t!("Subject")}
						<input
							prop:value=move || test.with(|t| t.2.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								test.update(|t| t.2 = v);
							}
						/>
					</label>
					<label>
						{t!("Text")}
						<textarea
							rows="1"
							prop:value=move || test.with(|t| t.3.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								test.update(|t| t.3 = v);
							}
						/>
					</label>
				</div>
				<div class="inline-fields">
					<button
						class="flat"
						disabled=move || !editable || sent.get() || test_why().is_some()
						on:click=move |_| {
							let (p, to, subject, body) = test.get_untracked();
							run(
								script::mail_test_script(&p, &to, &subject, &body),
								t!("Send a test e-mail to {0}?", 0 = to.trim()),
								t!("Send"),
								false,
							);
						}
					>
						{icon("zap")}
						{t!("Send")}
					</button>
					<button
						class="flat"
						disabled=move || !editable || test_why().is_some()
						on:click=move |_| {
							let (p, to, subject, body) = test.get_untracked();
							to_window(script::mail_test_script(&p, &to, &subject, &body));
						}
					>
						{icon("file-code")}
						{t!("Open as script")}
					</button>
					<span class="hint" aria-live="polite">
						{test_why}
					</span>
				</div>
			</fieldset>
			<details class="card">
				<summary>{t!("System parameters")}</summary>
				<table class="details-table">
					<tbody>
						{parameters_before
							.get_value()
							.into_iter()
							.enumerate()
							.map(|(i, p)| {
								let label = p.name.clone();
								view! {
									<tr>
										<th scope="row">{p.name.clone()}</th>
										<td>
											<input
												aria-label=label
												aria-describedby=id(&format!("parameter-{i}"))
												disabled=!editable
												prop:value=move || {
													parameters.with(|all| all.get(i).map(|p| p.value.clone()).unwrap_or_default())
												}
												on:input=move |ev| {
													let v = event_target_value(&ev);
													parameters
														.update(|all| {
															if let Some(p) = all.get_mut(i) {
																p.value = v;
															}
														});
												}
											/>
										</td>
										<td class="hint" id=id(&format!("parameter-{i}"))>
											{p.description.clone()}
										</td>
									</tr>
								}
							})
							.collect_view()}
					</tbody>
				</table>
				{move || {
					let problems = parameters_wrong();
					(!problems.is_empty())
						.then(|| {
							view! {
								<ul class="problems">{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}</ul>
							}
						})
				}}
				<Show when=move || editable>
					<div class="inline-fields">
						<button
							class="flat"
							disabled=move || parameters_script().is_empty()
							on:click=move |_| to_window(parameters_script())
						>
							{icon("file-code")}
							{t!("Open as script")}
						</button>
						<button
							class="flat"
							disabled=move || sent.get() || parameters_script().is_empty()
							on:click=move |_| {
								run(parameters_script(), t!("Change Database Mail's parameters?").to_owned(), t!("Apply"), false);
							}
						>
							{t!("Apply")}
						</button>
					</div>
				</Show>
			</details>
			<details class="card">
				<summary>{t!("Recent messages")}</summary>
				{if items.is_empty() {
					view! { <p class="empty">{t!("Nothing sent yet.")}</p> }.into_any()
				} else {
					view! {
						<div class="table-scroll">
							<table class="details-table">
								<thead>
									<tr>
										<th>{t!("Asked for")}</th>
										<th>{t!("Profile")}</th>
										<th>{t!("To")}</th>
										<th>{t!("Subject")}</th>
										<th>{t!("State")}</th>
									</tr>
								</thead>
								<tbody>
									{items
										.into_iter()
										.map(|m| {
											let bad = m.status == "failed";
											view! {
												<tr class:bad=bad>
													<td>{m.requested}</td>
													<td>{m.profile}</td>
													<td>{m.recipients}</td>
													<td>{m.subject}</td>
													<td>{m.status}</td>
												</tr>
											}
										})
										.collect_view()}
								</tbody>
							</table>
						</div>
					}
						.into_any()
				}}
			</details>
			<details class="card">
				<summary>{t!("Log")}</summary>
				{if log.is_empty() {
					view! { <p class="empty">{t!("Nothing logged yet.")}</p> }.into_any()
				} else {
					view! {
						<div class="table-scroll">
							<table class="details-table">
								<thead>
									<tr>
										<th>{t!("Time")}</th>
										<th>{t!("Kind")}</th>
										<th>{t!("Message")}</th>
									</tr>
								</thead>
								<tbody>
									{log
										.into_iter()
										.map(|l| {
											let bad = l.kind == "error";
											view! {
												<tr class:bad=bad>
													<td>{l.time}</td>
													<td>{l.kind}</td>
													<td>{l.description}</td>
												</tr>
											}
										})
										.collect_view()}
								</tbody>
							</table>
						</div>
					}
						.into_any()
				}}
			</details>
		}
		.into_any()
	};

	view! {
		<div class="page-form mail-page" role="form" aria-label=t!("Database Mail")>
			<header class="page-head">
				<h2>{t!("Database Mail")}</h2>
			</header>
			{move || match form.get() {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(f)) => body(f),
			}}
			<footer class="page-actions">
				<button class="flat" on:click=move |_| load()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						if sent.get() {
							return Some(
								view! {
									<p class="hint">{t!("Running in a query window: this page reads it again when you come back.")}</p>
								}
									.into_any(),
							);
						}
						status
							.get()
							.map(|s| match s {
								Ok(m) => view! { <p class="hint">{m}</p> }.into_any(),
								Err(e) => {
									view! {
										<p class="auth-error" role="alert">
											{e}
										</p>
									}
										.into_any()
								}
							})
					}}
				</div>
			</footer>
		</div>
	}
}
