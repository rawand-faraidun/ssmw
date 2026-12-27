//! New Login and Login Properties (SSMS: Login - New, its General and Status pages): name, how it signs in, the
//! password and its policy, default database and language, mapped credential, whether it may connect and is enabled,
//! unlocking. Save runs on the server — the password never goes into a query window; Open as script shows the same
//! change without it.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::metadata::PrincipalType;
use ssmw_domain::security::{LoginChange, LoginDetails, LoginForm};
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::login::{Password, login_script};
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// How a login signs in, as the dialog names it.
fn kind_text(kind: PrincipalType) -> &'static str {
	match kind {
		PrincipalType::Sql => t!("SQL Server authentication"),
		PrincipalType::WindowsUser => t!("Windows user"),
		PrincipalType::WindowsGroup => t!("Windows group"),
		PrincipalType::ExternalUser => t!("Microsoft Entra user or application"),
		PrincipalType::ExternalGroup => t!("Microsoft Entra group"),
		PrincipalType::Certificate => t!("Mapped to a certificate"),
		PrincipalType::AsymmetricKey => t!("Mapped to an asymmetric key"),
	}
}

/// A `<select>` over `names`, with `none` as the empty choice.
fn picker(
	label: &'static str,
	none: &'static str,
	names: Vec<String>,
	value: Signal<Option<String>>,
	set: Callback<Option<String>>,
	edited: Callback<()>,
) -> impl IntoView {
	view! {
		<label>
			{label}
			<select on:change=move |ev| {
				let v = event_target_value(&ev);
				set.run(Some(v).filter(|v| !v.is_empty()));
				edited.run(());
			}>
				<option value="" selected=move || value.get().is_none()>
					{none}
				</option>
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

/// A check box bound to one flag of the change (`off`: greyed out while it says so).
fn flag(
	change: RwSignal<LoginChange>,
	label: &'static str,
	get: fn(&LoginChange) -> bool,
	set: fn(&mut LoginChange, bool),
	off: Signal<bool>,
	edited: Callback<()>,
) -> impl IntoView {
	view! {
		<label class="check">
			<input
				type="checkbox"
				disabled=move || off.get()
				prop:checked=move || change.with(get)
				on:change=move |ev| {
					let on = event_target_checked(&ev);
					change.update(|c| set(c, on));
					edited.run(());
				}
			/>
			{label}
		</label>
	}
}

/// A new login starts like SSMS's: the password policy, its expiration and a change at the first sign-in.
fn fresh() -> LoginChange {
	LoginChange {
		check_expiration: true,
		must_change: true,
		..LoginChange::new_sql("")
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one dialog, its fields in order")]
pub(crate) fn LoginView(doc: u32, connection: ConnectionId, name: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let server_permissions = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.is_none_or(|s| s.info.engine != ssmw_domain::server::Engine::AzureSqlDatabase)
	});
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	// Managed Instance has no Windows logins; Microsoft Entra logins came to SQL Server with 2022.
	let (windows_logins, entra_logins) = open.with_untracked(|o| {
		o.iter().find(|s| s.connection == connection).map_or((true, true), |s| {
			let mi = s.info.engine == Engine::AzureSqlManagedInstance;
			(!mi, mi || s.info.major_version >= 16)
		})
	});
	let target = RwSignal::new(name);
	let form = RwSignal::new(None::<Result<LoginForm, String>>);
	let change = RwSignal::new(fresh());
	let (password, repeat) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	// Problems show once something was typed (or Save tried), not on an empty form.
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

	let mapping = RwSignal::new(Vec::<crate::features::admin::login_mapping::MapRow>::new());
	let load = move || {
		let Some(name) = target.try_get_untracked() else { return };
		let wanted = name.clone();
		spawn_local(async move {
			let loaded = match api
				.call(SecurityCall::LoginForm { connection, name })
				.await
				.map(|r| match r {
					Reply::LoginForm(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				// Dropped or renamed elsewhere: not a New Login form under its name.
				Ok(Ok(f)) if f.login.is_none() && wanted.is_some() => Err(t!(
					"There is no login {0} (any more): it was dropped or renamed.",
					0 = wanted.unwrap_or_default()
				)),
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				let start = f.login.as_ref().map_or_else(fresh, LoginChange::from_details);
				let _ = change.try_set(start);
				let _ = mapping.try_set(crate::features::admin::login_mapping::rows_of(&f.mappings));
				let _ = touched.try_set(false);
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();
	// The name takes the focus once, on a new login (a properties page doesn't start in its rename field).
	Effect::new(move |done: Option<bool>| {
		if done == Some(true) || !target.with_untracked(Option::is_none) {
			return true;
		}
		name_input.get().is_some_and(|input| input.focus().is_ok())
	});

	let current = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.login.clone()));
	let is_new = move || target.with(Option::is_none);
	// The change with the typed password (when there is one, and the login has passwords): made only to save it.
	let typed = move || {
		let mut c = change.get_untracked();
		c.password = Some(Secret(password.get_untracked())).filter(|p| c.is_sql() && !p.expose().is_empty());
		c.mappings = mapping.with_untracked(|rows| crate::features::admin::login_mapping::changes(rows, &c.name));
		c
	};
	// The change as the checks and the script see it: a stand-in of the password's length, not copies of it.
	let shaped = move || {
		let mut c = change.get();
		let length = password.with(|p| p.chars().count());
		c.password = (c.is_sql() && length > 0).then(|| Secret("x".repeat(length)));
		c.mappings = mapping.with(|rows| crate::features::admin::login_mapping::changes(rows, &c.name));
		c
	};
	let problems = move || -> Vec<String> {
		let c = shaped();
		let mut out: Vec<String> = c.problems(current().as_ref()).iter().map(|p| known(p)).collect();
		if c.is_sql() && password.with(|p| p.chars().any(char::is_control)) {
			out.push(known("Passwords can't contain control characters."));
		}
		if c.is_sql() && repeat.with(|r| !r.is_empty() && password.with(|p| p != r)) {
			out.push(t!("The passwords don't match.").to_owned());
		}
		out
	};
	let script = move |shown: Password| {
		let mut c = shaped();
		// The window's script never has the password: a new SQL login's is made up there, so none is needed yet.
		if shown == Password::Hidden && c.is_sql() && c.original.is_none() && c.password.is_none() {
			c.password = Some(Secret("-".into()));
		}
		login_script(&c, current().as_ref(), shown).ok()
	};
	let nothing_to_do = move || !is_new() && script(Password::Hidden).is_some_and(|s| s.is_empty());
	let blocked = move || {
		!can_change
			|| busy.get()
			|| !problems().is_empty()
			|| nothing_to_do()
			|| (change.with(LoginChange::is_sql) && password.with(|p| repeat.with(|r| p != r)))
	};

	let to_window = move |_| {
		let Some(text) = script(Password::Hidden) else { return };
		crate::workspace::open_script(open, docs, connection, Some("master".into()), text);
	};
	let save = move |_| {
		touched.set(true);
		if blocked() {
			return;
		}
		let login = change.with_untracked(|c| c.name.trim().to_owned());
		let mut question = if is_new() {
			t!("Create the login {0}?", 0 = login.clone())
		} else {
			t!("Change the login {0}?", 0 = login.clone())
		};
		// Dropping a user also drops its permissions and role memberships: always asked, named.
		let dropped = mapping.with_untracked(|rows| crate::features::admin::login_mapping::dropped(rows, &login));
		if !dropped.is_empty() {
			question.push(' ');
			question.push_str(&t!(
				"Its users in {0} are dropped, with their permissions and roles.",
				0 = dropped.join(", ")
			));
		}
		let action = if is_new() { t!("Create login") } else { t!("Save") };
		let always = !dropped.is_empty();
		crate::workspace::confirm_change(confirm, open, connection, &question, action, always, move || {
			busy.set(true);
			status.set(None);
			let c = typed();
			let seen = current();
			let created = c.original.is_none();
			spawn_local(async move {
				let result = api
					.call(SecurityCall::SaveLogin {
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
							t!("Login {0} created.", 0 = login.clone())
						} else {
							t!("Login {0} saved.", 0 = login.clone())
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						docs.show_login(doc, &login);
						if let Some(reload) = reload {
							reload.folder(connection, ssmw_domain::objects::ObjectKind::LoginsFolder);
						}
						// Busy until the page has the login again (Create isn't pressed twice).
						if target.try_set(Some(login)).is_none() {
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

	let fields = move |f: LoginForm| {
		let LoginForm {
			login,
			databases,
			languages,
			credentials,
			mappings: _,
			server_roles,
		} = f;
		// sa never leaves sysadmin.
		let sa = login.as_ref().is_some_and(|l| l.definition.built_in && !l.system());
		let fixed = login.as_ref().is_some_and(LoginDetails::system);
		let frozen = fixed || !can_change;
		let locked = login.as_ref().is_some_and(|l| l.locked);
		let existing_kind = login.as_ref().map(|l| l.definition.kind);
		let show_credentials = !credentials.is_empty() || login.as_ref().is_some_and(|l| l.credential.is_some());
		let sql = move || change.with(LoginChange::is_sql);
		let signs_in = move || {
			!matches!(
				change.with(|c| c.kind),
				PrincipalType::Certificate | PrincipalType::AsymmetricKey
			)
		};
		let field = move |get: fn(&LoginChange) -> Option<String>| Signal::derive(move || change.with(get));
		let never = Signal::derive(|| false);
		// Must change goes with a new password (SSMS greys it out too).
		let no_new_password = Signal::derive(move || !is_new() && password.with(String::is_empty));
		view! {
			<Show when=move || fixed>
				<p class="warning">{t!("SQL Server's own ##…## logins aren't changed by hand.")}</p>
			</Show>
			<fieldset class="card" disabled=frozen>
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Login name")}
						<input
							node_ref=name_input
							autocomplete="off"
							spellcheck="false"
							placeholder=move || {
								change
									.with(|c| matches!(c.kind, PrincipalType::WindowsUser | PrincipalType::WindowsGroup))
									.then_some("DOMAIN\\name")
							}
							prop:value=move || change.with(|c| c.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.name = v);
								edited.run(());
							}
						/>
					</label>
					{match existing_kind {
						Some(kind) => {
							view! {
								<div class="field">
									<span>{t!("Signs in with")}</span>
									<span class="field-value">{kind_text(kind)}</span>
								</div>
							}
								.into_any()
						}
						None => {
							view! {
								<label>
									{t!("Signs in with")}
									<select on:change=move |ev| {
										let kind = match event_target_value(&ev).as_str() {
											"windows" => PrincipalType::WindowsUser,
											"entra" => PrincipalType::ExternalUser,
											_ => PrincipalType::Sql,
										};
										change.update(|c| c.kind = kind);
										edited.run(());
									}>
										<option value="sql">{kind_text(PrincipalType::Sql)}</option>
										{windows_logins.then(|| view! { <option value="windows">{t!("Windows (user or group)")}</option> })}
										{entra_logins
											.then(|| {
												view! { <option value="entra">{t!("Microsoft Entra (user, group or application)")}</option> }
											})}
									</select>
								</label>
							}
								.into_any()
						}
					}}
				</div>
				<Show when=sql>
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
					<div class="checks">
						{flag(
							change,
							t!("Enforce password policy"),
							|c| c.check_policy,
							|c, on| {
								c.check_policy = on;
								if !on {
									c.check_expiration = false;
									c.must_change = false;
								}
							},
							never,
							edited,
						)}
						{flag(
							change,
							t!("Enforce password expiration"),
							|c| c.check_expiration,
							|c, on| {
								c.check_expiration = on;
								if on {
									c.check_policy = true;
								} else {
									c.must_change = false;
								}
							},
							never,
							edited,
						)}
						{flag(
							change,
							t!("Must change the password at the next sign-in"),
							|c| c.must_change,
							|c, on| {
								c.must_change = on;
								if on {
									c.check_policy = true;
									c.check_expiration = true;
								}
							},
							no_new_password,
							edited,
						)}
					</div>
					<Show when=move || no_new_password.get()>
						<p class="hint">{t!("Must change goes with a new password.")}</p>
					</Show>
				</Show>
				<Show when=signs_in>
					<div class="form-grid">
						{picker(
							t!("Default database"),
							t!("The server's default (master)"),
							databases.clone(),
							field(|c| c.default_database.clone()),
							Callback::new(move |v| change.update(|c| c.default_database = v)),
							edited,
						)}
						{picker(
							t!("Default language"),
							t!("The server's default"),
							languages.clone(),
							field(|c| c.default_language.clone()),
							Callback::new(move |v| change.update(|c| c.default_language = v)),
							edited,
						)}
					</div>
				</Show>
				{show_credentials
					.then(|| {
						view! {
							<div class="form-grid">
								{picker(
									t!("Mapped credential"),
									t!("None"),
									credentials.clone(),
									field(|c| c.credential.clone()),
									Callback::new(move |v| change.update(|c| c.credential = v)),
									edited,
								)}
							</div>
						}
					})}
			</fieldset>
			<crate::features::admin::role_checks::RoleChecks
				legend=t!("Server Roles")
				listed=server_roles
				changes=Signal::derive(move || change.with(|c| c.server_roles.clone()))
				set=Callback::new(move |roles| change.update(|c| c.server_roles = roles))
				frozen=frozen
				pinned=sa.then_some("sysadmin")
				edited=edited
			/>
			<crate::features::admin::login_mapping::UserMapping
				rows=mapping
				login=Signal::derive(move || change.with(|c| c.name.clone()))
				frozen=frozen
				edited=edited
			/>
			<fieldset class="card" disabled=frozen>
				<legend>{t!("Status")}</legend>
				<div class="checks">
					{flag(
						change,
						t!("May connect to the server (off: DENY CONNECT SQL)"),
						|c| c.connect,
						|c, on| c.connect = on,
						never,
						edited,
					)} {flag(change, t!("Enabled"), |c| c.enabled, |c, on| c.enabled = on, never, edited)}
					{locked
						.then(|| {
							flag(
								change,
								t!(
									"Unlock (the password policy locked it out; without a new password this clears its password history)"
								),
								|c| c.unlock,
								|c, on| c.unlock = on,
								never,
								edited,
							)
						})}
				</div>
			</fieldset>
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page"
			role="form"
			aria-label=move || if is_new() { t!("New Login") } else { t!("Login Properties") }
		>
			<header class="page-head">
				<h2>
					{move || {
						match target.get() {
							None => t!("New Login").to_owned(),
							Some(n) => t!("Login Properties · {0}", 0 = n),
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
				// Permissions are their own page (one Save each), for a login that exists. Azure SQL Database has none.
				{move || {
					target
						.get()
						.filter(|_| server_permissions)
						.map(|login| {
							let who = ssmw_domain::permissions::Subject::Grantee(login);
							let securables = move |_| {
								docs.open_permissions(connection, None, who.clone());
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
							return Some(view! { <p class="hint">{t!("Changing logins needs an operator.")}</p> }.into_any());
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
						{move || if is_new() { t!("Create login") } else { t!("Save") }}
					</button>
				</Show>
			</footer>
		</div>
	}
}
