//! SSMW accounts in Settings: your own (change your password) and, for administrators, everyone's (create, change,
//! rename, disable, delete, reset a password). With SSMW's own sign-in, a sign-in service (then only administrators
//! have passwords) or behind a sign-in proxy (then nobody has).

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos::wasm_bindgen::JsCast as _;
use ssmw_domain::Secret;
use ssmw_domain::UserId;
use ssmw_domain::identity::{Role, User};
use ssmw_protocol::http::{AuthMode, PasswordChange};
use ssmw_protocol::{AccountCall, Reply};
use ssmw_ui_kit::{Question, icon, takes_focus, tr, use_confirm};

use crate::connection::use_link;

/// Who is signed in, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Me {
	pub(crate) user: User,
	pub(crate) mode: AuthMode,
	/// Whether they have a password here.
	pub(crate) has_password: bool,
}

impl Me {
	/// SSMW has a sign-in page, and signing out means something.
	pub(crate) const fn sign_in(&self) -> bool {
		matches!(self.mode, AuthMode::Local | AuthMode::Oidc)
	}

	/// Behind a sign-in proxy accounts have no password: the user name is the one the proxy sends.
	pub(crate) const fn proxy(&self) -> bool {
		matches!(self.mode, AuthMode::Proxy)
	}

	/// There are accounts to manage, and to make API tokens for.
	pub(crate) const fn has_accounts(&self) -> bool {
		self.sign_in() || self.proxy()
	}
}

pub(crate) fn use_me() -> Option<Me> {
	use_context::<Me>()
}

/// What the server asks of a new password (`MIN_PASSWORD_CHARS`).
const MIN_PASSWORD: usize = 10;

const ROLES: [(Role, &str, &str); 3] = [
	(
		Role::Reader,
		n!("Reader"),
		n!("Browses servers; no query windows, backups or changes."),
	),
	(Role::Operator, n!("Operator"), n!("Runs queries and manages servers.")),
	(
		Role::Admin,
		n!("Administrator"),
		n!("Operator, and manages SSMW's users and shared servers."),
	),
];

fn role_name(role: Role) -> &'static str {
	tr(ROLES.iter().find(|r| r.0 == role).map_or("", |r| r.1))
}

fn role_about(role: Role) -> &'static str {
	tr(ROLES.iter().find(|r| r.0 == role).map_or("", |r| r.2))
}

const fn role_code(role: Role) -> &'static str {
	match role {
		Role::Reader => "reader",
		Role::Operator => "operator",
		Role::Admin => "admin",
	}
}

fn role_from(code: &str) -> Role {
	match code {
		"admin" => Role::Admin,
		"operator" => Role::Operator,
		_ => Role::Reader,
	}
}

/// What is wrong with a new password and its repetition, if anything.
fn password_problem(password: &str, again: &str) -> Option<String> {
	if password.chars().count() < MIN_PASSWORD {
		Some(t!("The password needs at least {0} characters.", 0 = MIN_PASSWORD))
	} else if password != again {
		Some(t!("The passwords don't match.").to_owned())
	} else {
		None
	}
}

/// Focuses the element with this `data-focus` mark once the page has caught up, or `fallback` when it is gone.
fn focus_later(mark: String, fallback: NodeRef<html::H2>) {
	request_animation_frame(move || {
		let found = document()
			.query_selector(&format!("[data-focus=\"{mark}\"]"))
			.ok()
			.flatten()
			.and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok());
		match found {
			Some(el) => {
				let _ = el.focus();
			}
			None => {
				if let Some(h) = fallback.get_untracked() {
					let _ = h.focus();
				}
			}
		}
	});
}

/// A new password typed twice.
fn password_pair(label: &'static str, password: RwSignal<String>, again: RwSignal<String>) -> impl IntoView {
	view! {
		<label class="field">
			<span>{label}</span>
			<input
				type="password"
				autocomplete="new-password"
				prop:value=move || password.get()
				on:input=move |ev| password.set(event_target_value(&ev))
			/>
		</label>
		<label class="field">
			<span>{t!("Type it again")}</span>
			<input
				type="password"
				autocomplete="new-password"
				prop:value=move || again.get()
				on:input=move |ev| again.set(event_target_value(&ev))
			/>
		</label>
	}
}

/// A line that is always on the page (screen readers announce a live region's changes, not its arrival).
fn status_line(text: RwSignal<Option<String>>) -> impl IntoView {
	view! {
		<p class="hint ok-line message-line" role="status">
			{move || text.get()}
		</p>
	}
}

fn alert_line(text: RwSignal<Option<String>>) -> impl IntoView {
	view! {
		<p class="auth-error message-line" role="alert">
			{move || text.get()}
		</p>
	}
}

/// Your account: who you are, and changing your password.
#[component]
pub(crate) fn AccountPage() -> impl IntoView {
	let Some(me) = use_me() else {
		return ().into_any();
	};
	let current = RwSignal::new(String::new());
	let password = RwSignal::new(String::new());
	let again = RwSignal::new(String::new());
	let busy = RwSignal::new(false);
	let done = RwSignal::new(None::<String>);
	let failed = RwSignal::new(None::<String>);
	let submit = move |ev: leptos::ev::SubmitEvent| {
		ev.prevent_default();
		if busy.get_untracked() {
			return;
		}
		done.set(None);
		let problem = if current.with_untracked(String::is_empty) {
			Some(t!("Type your current password.").to_owned())
		} else {
			password_problem(&password.get_untracked(), &again.get_untracked())
		};
		if let Some(problem) = problem {
			failed.set(Some(problem));
			return;
		}
		failed.set(None);
		busy.set(true);
		let change = PasswordChange {
			current: Secret(current.get_untracked()),
			new: Secret(password.get_untracked()),
		};
		spawn_local(async move {
			let result = crate::api::post_only("/api/auth/password", &change).await;
			let _ = busy.try_set(false);
			match result {
				Ok(()) => {
					for field in [current, password, again] {
						let _ = field.try_set(String::new());
					}
					let _ = done.try_set(Some(
						t!("Password changed. Your other sessions are signed out.").to_owned(),
					));
				}
				Err(e) => {
					let _ = failed.try_set(Some(e.0));
				}
			}
		});
	};
	let username = me.user.username.as_str().to_owned();
	let tokens = me.has_accounts();
	view! {
		<section class="account">
			<h2>{t!("Account")}</h2>
			<p>
				{t!("Signed in as")} " " <strong>
					<bdi>{username.clone()}</bdi>
				</strong> " · " {role_name(me.user.role)}
			</p>
			{if me.has_password {
				view! {
					<form class="account-form" novalidate on:submit=submit>
						<h3>{t!("Change password")}</h3>
						// For password managers: whose password this is.
						<input
							class="visually-hidden"
							type="text"
							autocomplete="username"
							readonly
							tabindex="-1"
							aria-hidden="true"
							value=username
						/>
						<label class="field">
							<span>{t!("Current password")}</span>
							<input
								type="password"
								autocomplete="current-password"
								prop:value=move || current.get()
								on:input=move |ev| current.set(event_target_value(&ev))
							/>
						</label>
						{password_pair(t!("New password"), password, again)}
						<p class="hint">
							{t!("At least {0} characters. Your other sessions are signed out; this one stays.", 0 = MIN_PASSWORD)}
						</p>
						{alert_line(failed)}
						<div class="form-actions">
							<button type="submit" class="primary" aria-disabled=move || busy.get().to_string()>
								{t!("Change password")}
							</button>
						</div>
						{status_line(done)}
					</form>
				}
					.into_any()
			} else if me.sign_in() {
				view! { <p class="hint">{t!("The sign-in service knows you: change your password there.")}</p> }.into_any()
			} else if me.proxy() {
				view! { <p class="hint">{t!("A sign-in proxy in front of SSMW signs you in: change your password there.")}</p> }
					.into_any()
			} else {
				view! {
					<p class="hint">{t!("SSMW runs without sign-in (SSMW_AUTH_MODE=none): there are no passwords to change.")}</p>
				}
					.into_any()
			}}
			{tokens.then(super::tokens::tokens)}
		</section>
	}
	.into_any()
}

/// What the users page is doing beside the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Editing {
	None,
	New,
	Change(User),
	Reset(User),
}

/// What the open form needs from the page.
#[derive(Clone, Copy)]
struct Forms {
	/// Runs changes in order, stopping at the first that fails.
	run: Callback<(Vec<AccountCall>, String)>,
	/// Closes the open form, giving the focus back to what opened it.
	close: Callback<()>,
	busy: RwSignal<bool>,
	failed: RwSignal<Option<String>>,
	/// The users as last read (for the name a user has now).
	list: RwSignal<Vec<User>>,
}

/// Everyone's accounts (administrators).
#[component]
pub(crate) fn UsersPage() -> impl IntoView {
	let api = use_link();
	let confirm = use_confirm();
	let me = use_me().map(|m| m.user.id);
	// Behind a sign-in proxy nobody has a password to reset; with a sign-in service only administrators can.
	let mode = use_me().map_or(AuthMode::Local, |m| m.mode);
	let outside = mode != AuthMode::Local;
	let list = RwSignal::new(Vec::<User>::new());
	let loaded = RwSignal::new(false);
	let load_failed = RwSignal::new(None::<String>);
	let editing = RwSignal::new(Editing::None);
	let busy = RwSignal::new(false);
	let done = RwSignal::new(None::<String>);
	let failed = RwSignal::new(None::<String>);
	let heading = NodeRef::<html::H2>::new();
	// What opened the form (its `data-focus` mark), to go back to.
	let opener = StoredValue::new(String::new());
	let reload = move || {
		spawn_local(async move {
			match api.call(AccountCall::Users).await {
				Ok(Reply::Users(users)) => {
					let _ = list.try_set(users);
					let _ = load_failed.try_set(None);
				}
				Ok(_) => {
					let _ = load_failed.try_set(Some(t!("unexpected reply").to_owned()));
				}
				Err(e) => {
					let _ = load_failed.try_set(Some(e.message));
				}
			}
			let _ = loaded.try_set(true);
		});
	};
	reload();
	let open = move |next: Editing, mark: String| {
		if editing.get_untracked() != next {
			opener.set_value(mark);
			failed.set(None);
			editing.set(next);
		}
	};
	let close = Callback::new(move |()| {
		editing.set(Editing::None);
		failed.set(None);
		focus_later(opener.get_value(), heading);
	});
	let run = Callback::new(move |(calls, message): (Vec<AccountCall>, String)| {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		done.set(None);
		failed.set(None);
		spawn_local(async move {
			let mut problem = None;
			for call in calls {
				match api.call(call).await {
					Ok(Reply::User(_) | Reply::Done) => {}
					Ok(_) => problem = Some(t!("unexpected reply").to_owned()),
					Err(e) => problem = Some(e.message),
				}
				if problem.is_some() {
					break;
				}
			}
			let _ = busy.try_set(false);
			reload();
			if let Some(problem) = problem {
				let _ = failed.try_set(Some(problem));
				return;
			}
			let _ = done.try_set(Some(message));
			if editing.try_get_untracked().is_some_and(|e| e != Editing::None) {
				close.run(());
			} else {
				focus_later(opener.get_value(), heading);
			}
		});
	});
	let forms = Forms {
		run,
		close,
		busy,
		failed,
		list,
	};
	let delete = move |user: User| {
		let name = user.username.as_str().to_owned();
		// The row goes: afterwards the heading takes the focus.
		opener.set_value(String::new());
		let question = if outside {
			t!(
				"Delete the user {0}? Their saved servers, scripts and history go with them. If whoever signs them in still lets them in, they may get a new, empty account: disable them to keep them out.",
				0 = name.clone()
			)
		} else {
			t!(
				"Delete the user {0}? Their saved servers, scripts and history go with them, and they are signed out.",
				0 = name.clone()
			)
		};
		confirm.ask(Question::new(&question, t!("Delete user")).danger(), move || {
			run.run((
				vec![AccountCall::DeleteUser { id: user.id }],
				t!("Deleted {0}.", 0 = name),
			));
		});
	};
	view! {
		<section class="account users-page">
			<div class="section-head">
				<h2 id="users-heading" tabindex="-1" node_ref=heading>
					{t!("Users")}
				</h2>
				<button class="primary" data-focus="new-user" on:click=move |_| open(Editing::New, "new-user".into())>
					{icon("user-plus")}
					{t!("New user")}
				</button>
			</div>
			<p class="hint">{t!("Who can sign in to SSMW, and what they may do. Their SQL Server logins are their own.")}</p>
			{status_line(done)}
			<p class="auth-error message-line" role="alert">
				{move || (editing.get() == Editing::None).then(|| failed.get()).flatten()}
			</p>
			{move || match editing.get() {
				Editing::None => ().into_any(),
				Editing::New => view! { <NewUser forms=forms /> }.into_any(),
				Editing::Change(user) => view! { <ChangeUser user=user forms=forms /> }.into_any(),
				Editing::Reset(user) => view! { <ResetPassword user=user forms=forms /> }.into_any(),
			}}
			<p class="empty" hidden=move || loaded.get()>
				{t!("Loading…")}
			</p>
			{move || {
				load_failed
					.get()
					.map(|e| {
						view! {
							<div class="callout">
								<p class="auth-error">{e}</p>
								<button on:click=move |_| reload()>{t!("Try again")}</button>
							</div>
						}
					})
			}}
			<table class="details-table boxed" aria-labelledby="users-heading" hidden=move || !loaded.get()>
				<thead>
					<tr>
						<th scope="col">{t!("User name")}</th>
						<th scope="col">{t!("Display name")}</th>
						<th scope="col">{t!("Role")}</th>
						<th scope="col">{t!("Status")}</th>
						<th scope="col">
							<span class="visually-hidden">{t!("Actions")}</span>
						</th>
					</tr>
				</thead>
				<tbody>
					<For
						each=move || list.get()
						key=|u| (u.id, u.username.as_str().to_owned(), u.display_name.clone(), role_code(u.role), u.disabled)
						let:user
					>
						{
							let mine = Some(user.id) == me;
							let passwords = match mode {
								AuthMode::Oidc => user.role == Role::Admin,
								other => other == AuthMode::Local,
							};
							let name = user.username.as_str().to_owned();
							let (change, reset, gone) = (user.clone(), user.clone(), user.clone());
							let mark = |action: &str| format!("{action}-{}", user.id);
							let (change_mark, reset_mark) = (mark("change"), mark("reset"));
							view! {
								<tr>
									<th scope="row">
										<bdi>{name.clone()}</bdi>
										{mine.then(|| view! { <span class="hint">{t!(" (you)")}</span> })}
									</th>
									<td>
										<bdi>{user.display_name.clone()}</bdi>
									</td>
									<td>{role_name(user.role)}</td>
									<td>{if user.disabled { t!("Disabled") } else { t!("Enabled") }}</td>
									<td class="row-actions">
										<button
											class="ghost"
											data-focus=change_mark.clone()
											aria-label=t!("Change {0}", 0 = name.clone())
											on:click=move |_| open(Editing::Change(change.clone()), change_mark.clone())
										>
											{t!("Change")}
										</button>
										{(!mine)
											.then(|| {
												let reset = reset.clone();
												let gone = gone.clone();
												let reset_mark = reset_mark.clone();
												view! {
													{passwords
														.then(|| {
															let name = name.clone();
															view! {
																<button
																	class="ghost"
																	data-focus=reset_mark.clone()
																	aria-label=t!("Reset password: {0}", 0 = name)
																	on:click=move |_| open(Editing::Reset(reset.clone()), reset_mark.clone())
																>
																	{t!("Reset password")}
																</button>
															}
														})}
													<button
														class="ghost"
														aria-label=t!("Delete {0}", 0 = name.clone())
														on:click=move |_| delete(gone.clone())
													>
														{t!("Delete")}
													</button>
												}
											})}
									</td>
								</tr>
							}
						}
					</For>
				</tbody>
			</table>
		</section>
	}
}

/// The role, with what it may do under it (its description, not part of its name).
fn role_select(role: RwSignal<Role>, locked: bool, about: &'static str) -> impl IntoView {
	view! {
		<label class="field">
			<span>{t!("Role")}</span>
			<select disabled=locked aria-describedby=about on:change=move |ev| role.set(role_from(&event_target_value(&ev)))>
				{ROLES
					.iter()
					.map(|&(r, name, _)| {
						view! {
							<option value=role_code(r) prop:selected=move || role.get() == r>
								{tr(name)}
							</option>
						}
					})
					.collect_view()}
			</select>
		</label>
		<p class="hint" id=about>
			{move || role_about(role.get())}
		</p>
	}
}

fn text_field(label: &'static str, value: RwSignal<String>, autocomplete: &'static str) -> impl IntoView {
	described_field(label, value, autocomplete, None, false)
}

/// A text field with a note under it (`note`: its id and text), or read-only.
fn described_field(
	label: &'static str,
	value: RwSignal<String>,
	autocomplete: &'static str,
	note: Option<(&'static str, &'static str)>,
	readonly: bool,
) -> impl IntoView {
	view! {
		<label class="field">
			<span>{label}</span>
			<input
				type="text"
				autocomplete=autocomplete
				readonly=readonly
				aria-describedby=note.map(|(id, _)| id)
				prop:value=move || value.get()
				on:input=move |ev| value.set(event_target_value(&ev))
			/>
		</label>
		{note
			.map(|(id, text)| {
				view! {
					<p class="hint" id=id>
						{text}
					</p>
				}
			})}
	}
}

/// An inline form: its heading takes the focus when it opens, Escape closes it.
fn account_form(
	title: String,
	forms: Forms,
	action: &'static str,
	submit: impl Fn() + 'static,
	fields: impl IntoView + 'static,
) -> impl IntoView {
	let busy = forms.busy;
	view! {
		<form
			class="account-form boxed"
			novalidate
			on:submit=move |ev| {
				ev.prevent_default();
				if !busy.get_untracked() {
					submit();
				}
			}
			on:keydown=move |ev| {
				if ev.key() == "Escape" {
					ev.prevent_default();
					forms.close.run(());
				}
			}
		>
			<h3 tabindex="-1" use:takes_focus>
				{title}
			</h3>
			{fields}
			{alert_line(forms.failed)}
			<div class="form-actions">
				<button type="submit" class="primary" aria-disabled=move || busy.get().to_string()>
					{action}
				</button>
				<button type="button" on:click=move |_| forms.close.run(())>
					{t!("Cancel")}
				</button>
			</div>
		</form>
	}
}

#[component]
fn NewUser(forms: Forms) -> impl IntoView {
	let username = RwSignal::new(String::new());
	let display = RwSignal::new(String::new());
	let mode = use_me().map_or(AuthMode::Local, |m| m.mode);
	// People of a sign-in service get their account when they come; made here, it is an administrator's own way in.
	let service = mode == AuthMode::Oidc;
	let role = RwSignal::new(if service { Role::Admin } else { Role::Operator });
	let password = RwSignal::new(String::new());
	let again = RwSignal::new(String::new());
	// Behind a sign-in proxy accounts have no password: the user name is the one the proxy sends.
	let passwords = mode != AuthMode::Proxy;
	let submit = move || {
		let name = username.get_untracked().trim().to_owned();
		let problem = if name.is_empty() {
			Some(t!("Type a user name.").to_owned())
		} else if passwords {
			password_problem(&password.get_untracked(), &again.get_untracked())
		} else {
			None
		};
		if let Some(p) = problem {
			forms.failed.set(Some(p));
			return;
		}
		forms.run.run((
			vec![AccountCall::CreateUser {
				username: name.clone(),
				display_name: display.get_untracked(),
				role: role.get_untracked(),
				password: Secret(password.get_untracked()),
			}],
			t!("Created {0}.", 0 = name),
		));
	};
	let name_note = (!passwords).then(|| {
		(
			"new-user-name-note",
			t!("The user name the sign-in proxy sends for them, e.g. their e-mail address."),
		)
	});
	let fields = view! {
		{described_field(t!("User name"), username, "off", name_note, false)}
		{text_field(t!("Display name"), display, "off")}
		{role_select(role, service, "new-user-role")}
		{service
			.then(|| {
				view! {
					<p class="hint">
						{t!(
							"An administrator who can sign in with a password when the sign-in service can't be reached. Everybody else gets an account when they sign in there."
						)}
					</p>
				}
			})}
		{passwords.then(|| password_pair(t!("Password"), password, again))}
	};
	account_form(t!("New user").to_owned(), forms, t!("Create user"), submit, fields)
}

#[component]
fn ChangeUser(user: User, forms: Forms) -> impl IntoView {
	let mine = use_me().is_some_and(|m| m.user.id == user.id);
	let proxy = use_me().is_some_and(|m| m.proxy());
	let username = RwSignal::new(user.username.as_str().to_owned());
	let display = RwSignal::new(user.display_name.clone());
	let role = RwSignal::new(user.role);
	let disabled = RwSignal::new(user.disabled);
	let id = user.id;
	let submit = move || {
		let name = username.get_untracked().trim().to_owned();
		if name.is_empty() {
			forms.failed.set(Some(t!("Type a user name.").to_owned()));
			return;
		}
		// The name the user has now: an earlier try may have renamed them already.
		let now = current_name(forms.list, id).unwrap_or_default();
		let change = AccountCall::ChangeUser {
			id,
			display_name: display.get_untracked(),
			role: role.get_untracked(),
			disabled: disabled.get_untracked(),
		};
		// The new name first: if it is taken, nothing else changes.
		let calls = if name == now {
			vec![change]
		} else {
			vec![
				AccountCall::RenameUser {
					id,
					username: name.clone(),
				},
				change,
			]
		};
		forms.run.run((calls, t!("Saved {0}.", 0 = name)));
	};
	// Behind a sign-in proxy the user name is the one it sends: yours can't change, someone else's must match.
	let name_note = proxy.then(|| {
		(
			"change-user-name-note",
			if mine {
				t!("Your user name is the one the sign-in proxy sends.")
			} else {
				t!("It must be the user name the sign-in proxy sends for them.")
			},
		)
	});
	let fields = view! {
		{described_field(t!("User name"), username, "off", name_note, mine && proxy)}
		{text_field(t!("Display name"), display, "off")}
		{role_select(role, mine, "change-user-role")}
		<label class="check">
			<input type="checkbox" disabled=mine aria-describedby="change-user-note" bind:checked=disabled />
			{t!("Disabled: can't sign in")}
		</label>
		<p class="hint" id="change-user-note">
			{if mine {
				t!("You can't change your own role or disable yourself.")
			} else if proxy {
				t!("A new role or disabling takes effect in their open windows within 30 seconds.")
			} else {
				t!("A new role or disabling signs them out everywhere.")
			}}
		</p>
	};
	account_form(
		t!("Change {0}", 0 = user.username.as_str().to_owned()),
		forms,
		t!("Save"),
		submit,
		fields,
	)
}

fn current_name(list: RwSignal<Vec<User>>, id: UserId) -> Option<String> {
	list.with_untracked(|l| l.iter().find(|u| u.id == id).map(|u| u.username.as_str().to_owned()))
}

#[component]
fn ResetPassword(user: User, forms: Forms) -> impl IntoView {
	let password = RwSignal::new(String::new());
	let again = RwSignal::new(String::new());
	let id = user.id;
	let name = user.username.as_str().to_owned();
	let title = t!("Reset the password of {0}", 0 = name.clone());
	let submit = move || {
		if let Some(p) = password_problem(&password.get_untracked(), &again.get_untracked()) {
			forms.failed.set(Some(p));
			return;
		}
		forms.run.run((
			vec![AccountCall::ResetPassword {
				id,
				password: Secret(password.get_untracked()),
			}],
			t!("New password set for {0}; they are signed out.", 0 = name.clone()),
		));
	};
	let fields = view! {
		{password_pair(t!("New password"), password, again)}
		<p class="hint">{t!("They are signed out everywhere. Tell them the new password in a safe way.")}</p>
	};
	account_form(title, forms, t!("Reset password"), submit, fields)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn passwords_need_length_and_a_match() {
		assert!(password_problem("short", "short").is_some());
		assert!(password_problem("long enough pw", "long enough pv").is_some());
		assert_eq!(password_problem("long enough pw", "long enough pw"), None);
		for (role, _, _) in ROLES {
			assert_eq!(role_from(role_code(role)), role);
		}
	}
}
