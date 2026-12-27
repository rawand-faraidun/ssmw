//! New Role and Role Properties, for server roles and database roles (SSMS: Server Role - New / Database Role -
//! New, their General and Members pages): name, owner and members. Fixed roles change only their members; public
//! has none. Save runs on the server in one transaction; Open as script shows the same change.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::roles::{RoleChange, RoleForm};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::role::role_script;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its fields in order")]
pub(crate) fn RoleView(
	doc: u32,
	connection: ConnectionId,
	database: Option<String>,
	name: Option<String>,
) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let database = StoredValue::new(database);
	let server = database.with_value(Option::is_none);
	let target = RwSignal::new(name);
	let form = RwSignal::new(None::<Result<RoleForm, String>>);
	let change = RwSignal::new(database.with_value(|d| RoleChange::new_in(d.as_deref())));
	let adding = RwSignal::new(String::new());
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	let touched = RwSignal::new(false);
	let edited = move || {
		touched.set(true);
		status.set(None);
	};
	let name_input = NodeRef::<leptos::html::Input>::new();
	let add_input = NodeRef::<leptos::html::Input>::new();
	// What happened to the list, said politely (screen readers don't see chips come and go).
	let said = RwSignal::new(String::new());
	let status_line = NodeRef::<leptos::html::Div>::new();
	let folder = if server {
		ssmw_domain::objects::ObjectKind::ServerRolesFolder
	} else {
		ssmw_domain::objects::ObjectKind::DatabaseRolesFolder
	};

	let load = move || {
		let Some(name) = target.try_get_untracked() else { return };
		let database = database.get_value();
		let wanted = name.clone();
		spawn_local(async move {
			let call = SecurityCall::RoleForm {
				connection,
				database: database.clone(),
				name,
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::RoleForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) if f.role.is_none() && wanted.is_some() => Err(t!(
					"There is no role {0} (any more): it was dropped or renamed.",
					0 = wanted.unwrap_or_default()
				)),
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				let start = f.role.as_ref().map_or_else(
					|| RoleChange::new_in(database.as_deref()),
					|r| RoleChange::from_role(database.as_deref(), r),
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

	let current = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.role.clone()));
	let is_new = move || target.with(Option::is_none);
	let problems = move || -> Vec<String> {
		change
			.with(|c| c.problems(current().as_ref()))
			.iter()
			.map(|p| known(p))
			.chain(
				adding
					.with(|a| !a.trim().is_empty())
					.then(|| t!("Press Add for the member you typed, or clear it.").to_owned()),
			)
			.collect()
	};
	let script = move || {
		if adding.with(|a| !a.trim().is_empty()) {
			return None;
		}
		change.with(|c| role_script(c, current().as_ref()).ok())
	};
	let nothing_to_do = move || !is_new() && script().is_some_and(|s| s.is_empty());
	let blocked = move || !can_change || busy.get() || !problems().is_empty() || nothing_to_do();

	let to_window = move |_| {
		let Some(text) = script() else { return };
		let db = database.get_value().or_else(|| Some("master".into()));
		crate::workspace::open_script(open, docs, connection, db, text);
	};
	let save = move |_| {
		touched.set(true);
		if blocked() {
			return;
		}
		let role = change.with_untracked(|c| c.name.trim().to_owned());
		let question = if is_new() {
			t!("Create the role {0}?", 0 = role.clone())
		} else {
			t!("Change the role {0}?", 0 = role.clone())
		};
		let action = if is_new() { t!("Create role") } else { t!("Save") };
		crate::workspace::confirm_change(confirm, open, connection, &question, action, false, move || {
			busy.set(true);
			status.set(None);
			let c = change.get_untracked();
			let seen = current();
			let created = c.original.is_none();
			spawn_local(async move {
				let result = api
					.call(SecurityCall::SaveRole {
						connection,
						change: c,
						seen,
					})
					.await;
				match result {
					Ok(_) => {
						let text = if created {
							t!("Role {0} created.", 0 = role.clone())
						} else {
							t!("Role {0} saved.", 0 = role.clone())
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						let _ = adding.try_set(String::new());
						docs.show_role(doc, &role);
						if let Some(reload) = reload {
							reload.folder(connection, folder);
						}
						// Busy until the page has the role again (Create isn't pressed twice).
						if target.try_set(Some(role)).is_none() {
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

	let fields = move |f: RoleForm| {
		let RoleForm {
			role,
			principals,
			owners,
			owned_schemas,
		} = f;
		let fixed = role.as_ref().is_some_and(|r| r.definition.built_in);
		let public = role.as_ref().is_some_and(|r| r.public);
		let pinned = StoredValue::new(role.as_ref().map(|r| r.pinned.clone()).unwrap_or_default());
		let frozen = !can_change;
		let (owner_list, member_list) = (format!("role-owners-{doc}"), format!("role-members-{doc}"));
		let (owner_id, member_id) = (owner_list.clone(), member_list.clone());
		let refocus = move || {
			if let Some(input) = add_input.get_untracked() {
				let _ = input.focus();
			}
		};
		let add = move || {
			let name = adding.get_untracked().trim().to_owned();
			if name.is_empty() {
				return;
			}
			adding.set(String::new());
			if change.with_untracked(|c| c.members.iter().any(|m| m.eq_ignore_ascii_case(&name))) {
				said.set(t!("{0} is already a member.", 0 = name));
			} else {
				said.set(t!("{0} added.", 0 = name.clone()));
				change.update(|c| {
					c.members.push(name);
					c.members.sort();
				});
				edited();
			}
			refocus();
		};
		// Suggestions: not the role itself, nor who is in it already.
		let principals = StoredValue::new(principals);
		let owners = StoredValue::new(owners);
		let suggested = move || {
			change.with(|c| {
				principals.with_value(|p| {
					p.iter()
						.filter(|p| **p != c.name.trim() && !c.members.contains(p))
						.cloned()
						.collect::<Vec<_>>()
				})
			})
		};
		let owner_choices = move || {
			change.with(|c| owners.with_value(|o| o.iter().filter(|o| **o != c.name.trim()).cloned().collect::<Vec<_>>()))
		};
		view! {
			<Show when=move || fixed>
				<p class="hint">
					{if public {
						t!("Everyone is in public: it has no members to change.")
					} else {
						t!("This role comes with SQL Server: only its members change.")
					}}
				</p>
			</Show>
			<fieldset class="card" disabled=frozen || fixed>
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Role name")}
						<input
							node_ref=name_input
							autocomplete="off"
							spellcheck="false"
							prop:value=move || change.with(|c| c.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.name = v);
								edited();
							}
						/>
					</label>
					<label>
						{t!("Owner")}
						<input
							autocomplete="off"
							spellcheck="false"
							list=owner_list
							placeholder=move || is_new().then_some(t!("You (empty)"))
							prop:value=move || change.with(|c| c.owner.clone().unwrap_or_default())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.owner = Some(v).filter(|v| !v.trim().is_empty()));
								edited();
							}
						/>
					</label>
				</div>
				<datalist id=owner_id>
					<For each=owner_choices key=|o| o.clone() let:o>
						<option value=o />
					</For>
				</datalist>
			</fieldset>
			<Show when=move || !public>
				<fieldset class="card" disabled=frozen>
					<legend>{t!("Members")}</legend>
					<Show when=move || change.with(|c| c.members.is_empty())>
						<p class="empty">{t!("No members.")}</p>
					</Show>
					<ul class="member-list" role="list">
						<For each=move || change.with(|c| c.members.clone()) key=|m| m.clone() let:member>
							{
								let gone = member.clone();
								view! {
									<li>
										<span>{member.clone()}</span>
										<Show when={
											let m = member.clone();
											move || !pinned.with_value(|p| p.contains(&m))
										}>
											{
												let gone = gone.clone();
												let label = member.clone();
												view! {
													<button
														class="flat icon-only"
														aria-label=t!("Remove {0}", 0 = label)
														title=t!("Remove")
														on:click=move |_| {
															change.update(|c| c.members.retain(|m| m != &gone));
															said.set(t!("{0} removed.", 0 = gone.clone()));
															edited();
															refocus();
														}
													>
														{icon("x")}
													</button>
												}
											}
										</Show>
									</li>
								}
							}
						</For>
					</ul>
					<div class="member-add">
						<input
							node_ref=add_input
							autocomplete="off"
							spellcheck="false"
							list=member_list.clone()
							aria-label=t!("Member to add")
							placeholder=move || if server { t!("Login or server role") } else { t!("User or role") }
							prop:value=move || adding.get()
							on:input=move |ev| {
								adding.set(event_target_value(&ev));
								edited();
							}
							on:keydown=move |ev| {
								if ev.key() == "Enter" && !ev.is_composing() {
									ev.prevent_default();
									add();
								}
							}
						/>
						<button class="flat" disabled=move || adding.with(|a| a.trim().is_empty()) on:click=move |_| add()>
							{icon("plus")}
							{t!("Add")}
						</button>
					</div>
					<p class="visually-hidden" aria-live="polite">
						{move || said.get()}
					</p>
					<datalist id=member_id.clone()>
						<For each=suggested key=|p| p.clone() let:p>
							<option value=p />
						</For>
					</datalist>
				</fieldset>
			</Show>
			{(!owned_schemas.is_empty())
				.then(|| {
					view! {
						<fieldset class="card">
							<legend>{t!("Owned schemas")}</legend>
							<p>{owned_schemas.join(", ")}</p>
							<p class="hint">{t!("Deleting the role needs these schemas to have another owner first.")}</p>
						</fieldset>
					}
				})}
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page role-page"
			role="form"
			aria-label=move || {
				match (is_new(), server) {
					(true, true) => t!("New Server Role"),
					(true, false) => t!("New Database Role"),
					(false, true) => t!("Server Role Properties"),
					(false, false) => t!("Database Role Properties"),
				}
			}
		>
			<header class="page-head">
				<h2>
					{move || {
						match (database.get_value(), target.get()) {
							(None, None) => t!("New Server Role").to_owned(),
							(None, Some(n)) => t!("Server Role Properties · {0}", 0 = n),
							(Some(d), None) => t!("New Database Role · {0}", 0 = d),
							(Some(d), Some(n)) => t!("Database Role Properties · {0}.{1}", 0 = d, 1 = n),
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
				<button class="flat" disabled=move || script().is_none_or(|s| s.is_empty()) on:click=to_window>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				// A role that isn't fixed: its permissions are their own page.
				{move || {
					let fixed = form
						.with(|f| {
							f.as_ref()
								.and_then(|f| f.as_ref().ok())
								.and_then(|f| f.role.as_ref())
								.is_none_or(|r| r.definition.built_in)
						});
					target
						.get()
						.filter(|_| !fixed)
						.map(|role| {
							let db = database.get_value();
							let who = ssmw_domain::permissions::Subject::Grantee(role);
							let securables = move |_| {
								docs.open_permissions(connection, db.clone(), who.clone());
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
							return Some(view! { <p class="hint">{t!("Changing roles needs an operator.")}</p> }.into_any());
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
						{move || if is_new() { t!("Create role") } else { t!("Save") }}
					</button>
				</Show>
			</footer>
		</div>
	}
}
