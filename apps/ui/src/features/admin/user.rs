//! New User and User Properties in a database (SSMS: Database User - New, its General and Owned Schemas pages): the
//! user type, name, login, password (contained users), default schema and language. Save runs on the server — a
//! password never goes into a query window; Open as script shows the same change without it.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_domain::database_user::{UserChange, UserForm, UserKind};
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::metadata::PrincipalType;
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::login::Password;
use ssmw_scripting::user::user_script;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// A user type, as the page names it.
fn kind_text(kind: UserKind) -> &'static str {
	match kind {
		UserKind::Login => t!("SQL user with login"),
		UserKind::NoLogin => t!("SQL user without login"),
		UserKind::Password => t!("SQL user with password (contained)"),
		UserKind::External => t!("Microsoft Entra user or group"),
		UserKind::Other => t!("Mapped to a certificate, key or Windows principal"),
	}
}

/// A `<select>` over `names`, with `none` as the empty choice.
fn picker(
	label: &'static str,
	none: Option<&'static str>,
	mut names: Vec<String>,
	value: Signal<Option<String>>,
	set: Callback<Option<String>>,
	edited: Callback<()>,
) -> impl IntoView {
	// The value it has is a choice even when the list doesn't name it (a schema since dropped, say).
	if let Some(v) = value.get_untracked().filter(|v| !names.contains(v)) {
		names.insert(0, v);
	}
	view! {
		<label>
			{label}
			<select on:change=move |ev| {
				let v = event_target_value(&ev);
				set.run(Some(v).filter(|v| !v.is_empty()));
				edited.run(());
			}>
				{none
					.map(|none| {
						view! {
							<option value="" selected=move || value.with(Option::is_none)>
								{none}
							</option>
						}
					})}
				{names
					.into_iter()
					.map(|n| {
						let same = n.clone();
						view! {
							<option value=n.clone() selected=move || value.with(|v| v.as_deref() == Some(same.as_str()))>
								{n.clone()}
							</option>
						}
					})
					.collect_view()}
			</select>
		</label>
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its fields in order")]
pub(crate) fn UserView(doc: u32, connection: ConnectionId, database: String, name: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	// Microsoft Entra users: Azure SQL, and SQL Server 2022 or later.
	let entra = open.with_untracked(|o| {
		o.iter().find(|s| s.connection == connection).is_some_and(|s| {
			matches!(
				s.info.engine,
				Engine::AzureSqlDatabase | Engine::AzureSqlManagedInstance
			) || s.info.major_version >= 16
		})
	});
	let database = StoredValue::new(database);
	let target = RwSignal::new(name);
	let form = RwSignal::new(None::<Result<UserForm, String>>);
	let change = RwSignal::new(database.with_value(|d| UserChange::new_in(d)));
	let (password, repeat) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	let touched = RwSignal::new(false);
	let edited = Callback::new(move |()| {
		touched.set(true);
		status.set(None);
	});
	let name_input = NodeRef::<leptos::html::Input>::new();
	let status_line = NodeRef::<leptos::html::Div>::new();
	on_cleanup(move || {
		let _ = password.try_set(String::new());
		let _ = repeat.try_set(String::new());
	});

	let load = move || {
		let Some(name) = target.try_get_untracked() else { return };
		let database = database.get_value();
		let wanted = name.clone();
		spawn_local(async move {
			let call = SecurityCall::UserForm {
				connection,
				database: database.clone(),
				name,
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::UserForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				// Dropped or renamed elsewhere: not a New User form under its name.
				Ok(Ok(f)) if f.user.is_none() && wanted.is_some() => Err(t!(
					"There is no user {0} in {1} (any more): it was dropped or renamed.",
					0 = wanted.unwrap_or_default(),
					1 = database.clone()
				)),
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				let start = f.user.as_ref().map_or_else(
					|| UserChange::new_in(&database),
					|u| UserChange::from_user(&database, u),
				);
				let _ = change.try_set(start);
				let _ = touched.try_set(false);
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();
	Effect::new(move |done: Option<bool>| {
		if done == Some(true) || !target.with_untracked(Option::is_none) {
			return true;
		}
		name_input.get().is_some_and(|input| input.focus().is_ok())
	});

	let loaded =
		move |get: fn(&UserForm) -> bool| form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).is_some_and(get));
	let current = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.user.clone()));
	let contained = move || loaded(|f| f.contained);
	let is_new = move || target.with(Option::is_none);
	let with_password = move || change.with(|c| c.kind == UserKind::Password);
	// The change with the typed password: made only to save it.
	let typed = move || {
		let mut c = change.get_untracked();
		c.password =
			Some(Secret(password.get_untracked())).filter(|p| c.kind == UserKind::Password && !p.expose().is_empty());
		c
	};
	// The change as the checks and the script see it: a stand-in of the password's length.
	let shaped = move || {
		let mut c = change.get();
		let length = password.with(|p| p.chars().count());
		c.password = (length > 0).then(|| Secret("x".repeat(length)));
		c
	};
	let problems = move || -> Vec<String> {
		let c = shaped();
		let mut out: Vec<String> = c
			.problems(current().as_ref(), contained())
			.iter()
			.map(|p| known(p))
			.collect();
		if with_password() && password.with(|p| p.chars().any(char::is_control)) {
			out.push(known(
				"Passwords are at most 128 characters, without control characters.",
			));
		}
		if with_password() && repeat.with(|r| !r.is_empty() && password.with(|p| p != r)) {
			out.push(t!("The passwords don't match.").to_owned());
		}
		out
	};
	let script = move |shown: Password| {
		let mut c = shaped();
		// The window's script never has the password: a new user's is made up there, so none is needed yet.
		if shown == Password::Hidden && c.original.is_none() && c.kind == UserKind::Password && c.password.is_none() {
			c.password = Some(Secret("-".into()));
		}
		user_script(&c, current().as_ref(), contained(), shown).ok()
	};
	let nothing_to_do = move || !is_new() && script(Password::Hidden).is_some_and(|s| s.is_empty());
	let blocked = move || {
		!can_change
			|| busy.get()
			|| !problems().is_empty()
			|| nothing_to_do()
			|| (with_password() && password.with(|p| repeat.with(|r| p != r)))
	};

	let to_window = move |_| {
		let Some(text) = script(Password::Hidden) else { return };
		crate::workspace::open_script(open, docs, connection, Some(database.get_value()), text);
	};
	let save = move |_| {
		touched.set(true);
		if blocked() {
			return;
		}
		let user = change.with_untracked(|c| c.name.trim().to_owned());
		let db = database.get_value();
		let question = if is_new() {
			t!("Create the user {0} in {1}?", 0 = user.clone(), 1 = db)
		} else {
			t!("Change the user {0} in {1}?", 0 = user.clone(), 1 = db)
		};
		let action = if is_new() { t!("Create user") } else { t!("Save") };
		crate::workspace::confirm_change(confirm, open, connection, &question, action, false, move || {
			busy.set(true);
			status.set(None);
			let c = typed();
			let seen = current();
			let created = c.original.is_none();
			spawn_local(async move {
				let result = api
					.call(SecurityCall::SaveUser {
						connection,
						change: c,
						seen,
					})
					.await;
				match result {
					Ok(_) => {
						let _ = password.try_set(String::new());
						let _ = repeat.try_set(String::new());
						let text = if created {
							t!("User {0} created.", 0 = user.clone())
						} else {
							t!("User {0} saved.", 0 = user.clone())
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						docs.show_user(doc, &user);
						if let Some(reload) = reload {
							reload.folder(connection, ssmw_domain::objects::ObjectKind::UsersFolder);
						}
						// Busy until the page has the user again (Create isn't pressed twice).
						if target.try_set(Some(user)).is_none() {
							load();
						}
					}
					Err(e) => {
						let _ = busy.try_set(false);
						let _ = status.try_set(Some(Err(e.message)));
					}
				}
				if let Some(line) = status_line.get_untracked() {
					let _ = line.focus();
				}
			});
		});
	};

	let fields = move |f: UserForm| {
		let UserForm {
			user,
			logins,
			schemas,
			languages,
			contained,
			owned_schemas,
			roles,
		} = f;
		let fixed = user.as_ref().is_some_and(|u| u.built_in);
		let frozen = fixed || !can_change;
		let existing_kind = user.as_ref().map(|u| match (UserKind::of(u), u.kind) {
			(UserKind::Login, PrincipalType::WindowsUser) => t!("Windows user"),
			(UserKind::Login, PrincipalType::WindowsGroup) => t!("Windows group"),
			(k, _) => kind_text(k),
		});
		// A user of a login that is gone (restored from elsewhere, or its login dropped).
		let orphan = user
			.as_ref()
			.is_some_and(|u| UserKind::of(u) == UserKind::Login && u.login.is_none());
		let keeps = |v: Option<&String>| v.is_some() && user.is_some();
		let schema_none =
			(!keeps(user.as_ref().and_then(|u| u.default_schema.as_ref()))).then_some(t!("dbo (the default)"));
		let language_none =
			(!keeps(user.as_ref().and_then(|u| u.default_language.as_ref()))).then_some(t!("The database's default"));
		let field = move |get: fn(&UserChange) -> Option<String>| Signal::derive(move || change.with(get));
		let kind = move || change.with(|c| c.kind);
		let set_kind = move |k: UserKind| {
			if k != UserKind::Password {
				password.set(String::new());
				repeat.set(String::new());
			}
			change.update(|c| c.kind = k);
			edited.run(());
		};
		let user_list = format!("user-logins-{doc}");
		let list_id = user_list.clone();
		view! {
			<Show when=move || fixed>
				<p class="warning">
					{t!("dbo, guest, sys and INFORMATION_SCHEMA come with every database and aren't changed here.")}
				</p>
			</Show>
			<fieldset class="card" disabled=frozen>
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					{match existing_kind {
						Some(k) => {
							view! {
								<div class="field">
									<span>{t!("User type")}</span>
									<span class="field-value">{k}</span>
								</div>
							}
								.into_any()
						}
						None => {
							view! {
								<label>
									{t!("User type")}
									<select on:change=move |ev| {
										set_kind(
											match event_target_value(&ev).as_str() {
												"none" => UserKind::NoLogin,
												"password" => UserKind::Password,
												"entra" => UserKind::External,
												_ => UserKind::Login,
											},
										);
									}>
										<option value="login">{kind_text(UserKind::Login)}</option>
										<option value="none">{kind_text(UserKind::NoLogin)}</option>
										{contained.then(|| view! { <option value="password">{kind_text(UserKind::Password)}</option> })}
										{entra.then(|| view! { <option value="entra">{kind_text(UserKind::External)}</option> })}
									</select>
								</label>
							}
								.into_any()
						}
					}}
					<label>
						{t!("User name")}
						<input
							node_ref=name_input
							autocomplete="off"
							spellcheck="false"
							prop:value=move || change.with(|c| c.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.name = v);
								edited.run(());
							}
						/>
					</label> <Show when=move || kind() == UserKind::Login>
						<label>
							{t!("Login name")}
							<input
								autocomplete="off"
								spellcheck="false"
								list=user_list.clone()
								prop:value=move || change.with(|c| c.login.clone().unwrap_or_default())
								on:input=move |ev| {
									let v = event_target_value(&ev);
									change
										.update(|c| {
											if c.original.is_none() && (c.name.is_empty() || Some(&c.name) == c.login.as_ref()) {
												c.name.clone_from(&v);
											}
											c.login = Some(v);
										});
									edited.run(());
								}
							/>
						</label>
					</Show>
				</div>
				{orphan.then(|| view! { <p class="hint">{t!("Its login no longer exists: pick one to map the user to.")}</p> })}
				<datalist id=list_id
					.clone()>{logins.into_iter().map(|l| view! { <option value=l /> }).collect_view()}</datalist>
				<Show when=with_password>
					<div class="form-grid">
						<label>
							{move || if is_new() { t!("Password") } else { t!("New password (empty: unchanged)") }}
							<input
								type="password"
								autocomplete="new-password"
								data-1p-ignore=""
								data-lpignore="true"
								data-bwignore=""
								data-form-type="other"
								prop:value=move || password.get()
								on:input=move |ev| {
									password.set(event_target_value(&ev));
									edited.run(());
								}
							/>
						</label>
						<label>
							{t!("Repeat password")}
							<input
								type="password"
								autocomplete="new-password"
								data-1p-ignore=""
								data-lpignore="true"
								data-bwignore=""
								data-form-type="other"
								prop:value=move || repeat.get()
								on:input=move |ev| {
									repeat.set(event_target_value(&ev));
									edited.run(());
								}
							/>
						</label>
					</div>
				</Show>
				<div class="form-grid">
					{picker(
						t!("Default schema"),
						schema_none,
						schemas,
						field(|c| c.default_schema.clone()),
						Callback::new(move |v| change.update(|c| c.default_schema = v)),
						edited,
					)}
					<Show when=move || {
						kind().contained() && contained
					}>
						{picker(
							t!("Default language"),
							language_none,
							languages.clone(),
							field(|c| c.default_language.clone()),
							Callback::new(move |v| change.update(|c| c.default_language = v)),
							edited,
						)}
					</Show>
				</div>
			</fieldset>
			{(!owned_schemas.is_empty())
				.then(|| {
					view! {
						<fieldset class="card">
							<legend>{t!("Owned schemas")}</legend>
							<p>{owned_schemas.join(", ")}</p>
							{(!fixed)
								.then(|| {
									view! {
										<p class="hint">{t!("Deleting the user needs these schemas to have another owner first.")}</p>
									}
								})}
						</fieldset>
					}
				})}
			<crate::features::admin::role_checks::RoleChecks
				legend=t!("Membership")
				listed=roles
				changes=Signal::derive(move || change.with(|c| c.roles.clone()))
				set=Callback::new(move |roles| change.update(|c| c.roles = roles))
				frozen=frozen
				pinned=None
				edited=edited
			/>
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page"
			role="form"
			aria-label=move || if is_new() { t!("New User") } else { t!("User Properties") }
		>
			<header class="page-head">
				<h2>
					{move || {
						let db = database.get_value();
						match target.get() {
							None => t!("New User · {0}", 0 = db),
							Some(n) => t!("User Properties · {0}.{1}", 0 = db, 1 = n),
						}
					}}
				</h2>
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
				Some(Ok(f)) => fields(f),
			}}
			<footer class="page-actions">
				<button class="flat" disabled=move || script(Password::Hidden).is_none_or(|s| s.is_empty()) on:click=to_window>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				// Permissions are their own page (one Save each), for a user that exists.
				{move || {
					target
						.get()
						.map(|user| {
							let who = ssmw_domain::permissions::Subject::Grantee(user);
							let securables = move |_| {
								docs.open_permissions(connection, Some(database.get_value()), who.clone());
							};
							view! {
								<button
									class="flat"
									on:click=securables
								>
									{icon("shield-check")}
									{t!("Securables")}
								</button>
							}
						})
				}}
				<div class="page-status" aria-live="polite" tabindex="-1" node_ref=status_line>
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing users needs an operator.")}</p> }.into_any());
						}
						let problems = problems();
						if form.with(|f| !matches!(f, Some(Ok(_)))) || !touched.get() || problems.is_empty() {
							return status
								.get()
								.map(|s| match s {
									Ok(text) => view! { <p class="success">{text}</p> }.into_any(),
									Err(text) => {
										view! {
											<p class="auth-error" role="alert">
												{text}
											</p>
										}
											.into_any()
									}
								});
						}
						Some(
							view! { <ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul> }
								.into_any(),
						)
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=blocked on:click=save>
						{move || if is_new() { t!("Create user") } else { t!("Save") }}
					</button>
				</Show>
			</footer>
		</div>
	}
}
