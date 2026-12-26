//! Securables for a database user or role (SSMS: Database User / Database Role → Securables): the database, schemas
//! and objects it has explicit permissions on, and for the one picked a row per permission (and grantor) set to
//! nothing, Grant, With Grant or Deny. Changes wait for Save, which runs them in one transaction; Open as script shows
//! the same statements. Column permissions are shown, not changed. For a user, Effective shows what SQL Server says it
//! ends up with on the securable (roles and ownership included).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::permissions::{
	EffectivePermissions, PermissionChange, PermissionState, PermissionsChange, Securable, SecurableKind, SecurablesForm,
};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::permission::permissions_script;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The kind of a securable, as the list and the grid's legend name it.
fn kind_text(kind: SecurableKind) -> &'static str {
	match kind {
		SecurableKind::Database => t!("Database"),
		SecurableKind::Schema => t!("Schema"),
		SecurableKind::Table => t!("Table"),
		SecurableKind::View => t!("View"),
		SecurableKind::Procedure => t!("Procedure"),
		SecurableKind::ScalarFunction | SecurableKind::TableFunction | SecurableKind::InlineFunction => t!("Function"),
		SecurableKind::Synonym => t!("Synonym"),
		SecurableKind::Sequence => t!("Sequence"),
		SecurableKind::Queue => t!("Queue"),
		SecurableKind::Object => t!("Object"),
	}
}

/// How a securable is named: its kind, then its name kept left to right.
fn label(s: &Securable) -> impl IntoView + use<> {
	let name = (s.kind != SecurableKind::Database).then(|| {
		view! {
			" "
			<bdi dir="ltr">{s.display()}</bdi>
		}
	});
	view! {
		{kind_text(s.kind)}
		{name}
	}
}

fn state_text(state: PermissionState) -> &'static str {
	match state {
		PermissionState::None => t!("None"),
		PermissionState::Grant => t!("Grant"),
		PermissionState::WithGrant => t!("With Grant"),
		PermissionState::Deny => t!("Deny"),
		PermissionState::ColumnRevoke => t!("Revoke"),
	}
}

const STATES: [(PermissionState, &str); 4] = [
	(PermissionState::None, "none"),
	(PermissionState::Grant, "grant"),
	(PermissionState::WithGrant, "with-grant"),
	(PermissionState::Deny, "deny"),
];

/// The select value of a state (a column revoke never shows in a select).
fn state_value(state: PermissionState) -> &'static str {
	STATES.iter().find(|(s, _)| *s == state).map_or("none", |(_, v)| *v)
}

/// A key that tells securables apart (kind class and name).
fn securable_key(s: &Securable) -> String {
	format!("{}|{}", s.kind.class(), s.display())
}

/// The securables with entries, each once, the database first.
fn listed_of(form: &SecurablesForm) -> Vec<Securable> {
	let mut out: Vec<Securable> = Vec::new();
	for e in &form.entries {
		if !out.iter().any(|s| s.same(&e.securable)) {
			out.push(e.securable.clone());
		}
	}
	out.sort_by_key(|s| {
		(
			s.kind != SecurableKind::Database,
			s.kind != SecurableKind::Schema,
			s.display(),
		)
	});
	out
}

/// One row of the grid: a permission, and the grantor of its entry (`None`: no entry yet).
#[derive(Clone, PartialEq)]
struct Row {
	/// Securable, permission, grantor and loaded state: a reload with other entries renders fresh rows.
	key: String,
	permission: String,
	grantor: Option<String>,
	state: PermissionState,
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(crate) fn SecurablesView(doc: u32, connection: ConnectionId, database: String, grantee: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let database = StoredValue::new(database);
	let grantee = StoredValue::new(grantee);
	let form = RwSignal::new(None::<Result<SecurablesForm, String>>);
	let listed = RwSignal::new(Vec::<Securable>::new());
	let selected = RwSignal::new(None::<Securable>);
	let edits = RwSignal::new(Vec::<PermissionChange>::new());
	let filter = RwSignal::new(String::new());
	let (adding_kind, adding) = (RwSignal::new(SecurableKind::Schema), RwSignal::new(String::new()));
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let status_line = NodeRef::<leptos::html::Div>::new();

	let load = move || {
		spawn_local(async move {
			let call = SecurityCall::SecurablesForm {
				connection,
				database: database.get_value(),
				grantee: grantee.get_value(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::SecurablesForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				// Securables added by hand stay in the list after a save.
				let mut list = listed_of(f);
				let _ = listed.try_update(|old| {
					let kept: Vec<Securable> = old
						.iter()
						.filter(|s| !list.iter().any(|l| l.same(s)))
						.cloned()
						.collect();
					list.extend(kept);
					*old = list;
				});
				let _ = edits.try_set(Vec::new());
				let _ = selected.try_update(|sel| {
					if sel.is_none() {
						*sel = listed.get_untracked().first().cloned();
					}
				});
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();

	// Effective permissions of the picked securable, read when that view is on (and again after each load).
	let effective_view = RwSignal::new(false);
	let effective = RwSignal::new(None::<Result<EffectivePermissions, String>>);
	Effect::new(move |_| {
		form.track();
		if !effective_view.get() {
			return;
		}
		let Some(sec) = selected.get() else { return };
		let key = securable_key(&sec);
		effective.set(None);
		spawn_local(async move {
			let call = SecurityCall::EffectivePermissions {
				connection,
				database: database.get_value(),
				grantee: grantee.get_value(),
				securable: sec,
			};
			let got = match api.call(call).await.map(|r| match r {
				Reply::EffectivePermissions(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(e)) => Ok(e),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			// Only if that securable is still the one picked.
			if selected.with_untracked(|s| s.as_ref().map(securable_key)).as_ref() == Some(&key) {
				let _ = effective.try_set(Some(got));
			}
		});
	});
	let effective_panel = move || {
		let needle = filter.with(|t| t.trim().to_uppercase());
		match effective.get() {
			None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
			Some(Err(e)) => view! {
				<p class="auth-error" role="alert">
					{e}
				</p>
			}
			.into_any(),
			Some(Ok(e)) if e.windows_unresolved => view! {
				<p class="hint">
					{t!(
						"SQL Server couldn't look up the Windows account of {0}, so it can't work out its permissions.",
						0 = grantee.get_value(),
					)}
				</p>
			}
			.into_any(),
			Some(Ok(e)) if !e.impersonated => view! {
				<p class="hint">
					{t!(
						"SQL Server won't let this connection act as {0}: working out its permissions needs IMPERSONATE on the user.",
						0 = grantee.get_value(),
					)}
				</p>
			}
			.into_any(),
			Some(Ok(e)) => {
				let cut = usize::try_from(e.total).unwrap_or(usize::MAX) > e.permissions.len();
				let rows: Vec<_> = e
					.permissions
					.into_iter()
					.filter(|p| needle.is_empty() || p.permission.contains(&needle))
					.collect();
				view! {
					<p class="hint">
						{t!(
							"What {0} ends up with in this database, through its own permissions, its roles and ownership, as SQL Server works it out. Permissions its login has on the server don't show.",
							0 = grantee.get_value(),
						)}
					</p>
					{cut.then(|| view! { <p class="warning">{t!("A long list: only the first rows show.")}</p> })}
					{if rows.is_empty() {
						view! { <p class="empty">{t!("No permissions.")}</p> }.into_any()
					} else {
						view! {
							<div class="grant-scroll">
								<table class="details-table grant-table" aria-label=t!("Effective permissions")>
									<thead>
										<tr>
											<th scope="col">{t!("Permission")}</th>
											<th scope="col">{t!("Column")}</th>
										</tr>
									</thead>
									<tbody>
										{rows
											.into_iter()
											.map(|p| {
												view! {
													<tr>
														<th scope="row">{p.permission}</th>
														<td>
															<bdi dir="ltr">{p.column.unwrap_or_default()}</bdi>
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
				}
				.into_any()
			}
		}
	};

	let loaded = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).cloned());
	let change = move || PermissionsChange {
		database: database.get_value(),
		grantee: grantee.get_value(),
		changes: edits.get(),
	};
	let problems = move || -> Vec<String> {
		let Some(f) = loaded() else { return Vec::new() };
		change().problems(&f).iter().map(|p| known(p)).collect()
	};
	let script = move || loaded().and_then(|f| permissions_script(&change(), &f).ok());
	let blocked = move || !can_change || busy.get() || edits.with(Vec::is_empty) || !problems().is_empty();

	// The grid's rows for the picked securable: each permission, once per grantor that has an entry.
	let rows = move || -> Vec<Row> {
		let (Some(f), Some(sec)) = (loaded(), selected.get()) else {
			return Vec::new();
		};
		let needle = filter.with(|t| t.trim().to_uppercase());
		let mut out = Vec::new();
		for permission in f.permissions_of(&sec) {
			if !needle.is_empty() && !permission.contains(&needle) {
				continue;
			}
			let mut any = false;
			for e in f
				.entries
				.iter()
				.filter(|e| e.column.is_none() && e.securable.same(&sec) && e.permission == permission)
			{
				any = true;
				out.push(Row {
					key: format!(
						"{}|{permission}|{}|{}",
						securable_key(&sec),
						e.grantor,
						state_value(e.state)
					),
					permission: permission.clone(),
					grantor: Some(e.grantor.clone()),
					state: e.state,
				});
			}
			if !any {
				out.push(Row {
					key: format!("{}|{permission}||", securable_key(&sec)),
					permission,
					grantor: None,
					state: PermissionState::None,
				});
			}
		}
		// What is set first; staged edits don't move rows under the pointer.
		out.sort_by_key(|r| r.state == PermissionState::None);
		out
	};
	let set = move |permission: String, grantor: Option<String>, from: PermissionState, to: PermissionState| {
		let Some(sec) = selected.get_untracked() else { return };
		edits.update(|e| {
			e.retain(|c| !(c.securable.same(&sec) && c.permission == permission && c.grantor == grantor));
			if from != to {
				e.push(PermissionChange {
					securable: sec,
					permission,
					grantor,
					from,
					to,
				});
			}
		});
		status.set(None);
	};
	let shown = move |permission: &str, grantor: &Option<String>, state: PermissionState| {
		let sec = selected.get()?;
		Some(edits.with(|e| {
			e.iter()
				.find(|c| c.securable.same(&sec) && c.permission == permission && &c.grantor == grantor)
				.map_or(state, |c| c.to)
		}))
	};
	let add = move || {
		let Some(f) = loaded() else { return };
		let typed = adding.get_untracked().trim().to_owned();
		let found = match adding_kind.get_untracked() {
			SecurableKind::Database => Some(Securable::database()),
			SecurableKind::Schema => f.schemas.iter().find(|s| **s == typed).map(|s| Securable::schema(s)),
			_ => f.objects.iter().find(|o| o.display() == typed).cloned(),
		};
		let Some(found) = found else {
			status.set(Some(Err(t!("Pick a schema or object from the list.").to_owned())));
			return;
		};
		listed.update(|l| {
			if !l.iter().any(|s| s.same(&found)) {
				l.push(found.clone());
			}
		});
		selected.set(Some(found));
		adding.set(String::new());
		status.set(None);
	};

	let to_window = move |_| {
		let Some(text) = script() else { return };
		crate::workspace::open_script(open, docs, connection, Some(database.get_value()), text);
	};
	let save = move |_| {
		if blocked() {
			return;
		}
		let who = grantee.get_value();
		let question = if edits.with(|e| e.iter().any(PermissionChange::cascades)) {
			t!(
				"Change the permissions of {0}? Taking back a grant option also takes back what {0} granted on to others.",
				0 = who.clone()
			)
		} else {
			t!("Change the permissions of {0}?", 0 = who.clone())
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Save"), false, move || {
			busy.set(true);
			status.set(None);
			let c = change();
			spawn_local(async move {
				match api.call(SecurityCall::SavePermissions { connection, change: c }).await {
					Ok(_) => {
						let text = t!("Permissions of {0} saved.", 0 = who);
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						// Busy until the page has the entries again.
						load();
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

	let body = move |f: SecurablesForm| {
		let refused = f.refused.is_some();
		let frozen = !can_change || refused;
		let sees_all = f.sees_all;
		let impersonable = f.impersonable;
		let schemas = StoredValue::new(f.schemas.clone());
		let objects = StoredValue::new(f.objects.iter().map(Securable::display).collect::<Vec<_>>());
		let pick_list = format!("securable-picks-{doc}");
		let pick_id = pick_list.clone();
		let refusal = f.refused.map(|_| {
			PermissionsChange {
				database: String::new(),
				grantee: String::new(),
				changes: Vec::new(),
			}
			.problems(&f)
			.pop()
			.map(|p| known(&p))
			.unwrap_or_default()
		});
		let entries = StoredValue::new(f.entries);
		let columns = move || {
			let Some(sec) = selected.get() else { return Vec::new() };
			entries.with_value(|all| {
				all
					.iter()
					.filter(|e| e.column.is_some() && e.securable.same(&sec))
					.cloned()
					.collect::<Vec<_>>()
			})
		};
		view! {
			{refusal.map(|why| view! { <p class="hint">{why}</p> })}
			{(!sees_all)
				.then(|| {
					view! { <p class="hint">{t!("Without VIEW DEFINITION on the database, some entries may not show.")}</p> }
				})}
			<div class="securables">
				<fieldset class="card securable-list">
					<legend>{t!("Securables")}</legend>
					<Show when=move || listed.with(Vec::is_empty)>
						<p class="empty">{t!("No explicit permissions.")}</p>
					</Show>
					<ul role="list">
						<For each=move || listed.get() key=securable_key let:s>
							{
								let pick = s.clone();
								let same = s.clone();
								let changed = s.clone();
								view! {
									<li>
										<button
											class="flat"
											class:is-active=move || selected.with(|sel| sel.as_ref().is_some_and(|x| x.same(&same)))
											aria-pressed=move || { selected.with(|sel| sel.as_ref().is_some_and(|x| x.same(&s))).to_string() }
											on:click=move |_| selected.set(Some(pick.clone()))
										>
											{label(&changed)}
										</button>
									</li>
								}
							}
						</For>
					</ul>
					{(!frozen)
						.then(|| {
							view! {
								<div class="member-add">
									<select
										aria-label=t!("Kind of securable")
										on:change=move |ev| {
											adding_kind
												.set(
													match event_target_value(&ev).as_str() {
														"database" => SecurableKind::Database,
														"object" => SecurableKind::Object,
														_ => SecurableKind::Schema,
													},
												);
										}
									>
										<option value="schema">{t!("Schema")}</option>
										<option value="object">{t!("Object")}</option>
										<option value="database">{t!("Database")}</option>
									</select>
									<input
										autocomplete="off"
										spellcheck="false"
										list=pick_list
										aria-label=t!("Securable to add")
										placeholder=move || {
											if adding_kind.get() == SecurableKind::Schema { t!("Schema") } else { t!("schema.name") }
										}
										disabled=move || adding_kind.get() == SecurableKind::Database
										prop:value=move || adding.get()
										on:input=move |ev| adding.set(event_target_value(&ev))
										on:keydown=move |ev| {
											if ev.key() == "Enter" && !ev.is_composing() {
												ev.prevent_default();
												add();
											}
										}
									/>
									<button class="flat" on:click=move |_| add()>
										{icon("plus")}
										{t!("Add")}
									</button>
									<datalist id=pick_id>
										{move || {
											let names = if adding_kind.get() == SecurableKind::Schema {
												schemas.get_value()
											} else {
												objects.get_value()
											};
											names.into_iter().map(|n| view! { <option value=n /> }).collect_view()
										}}
									</datalist>
								</div>
							}
						})}
				</fieldset>
				<fieldset class="card securable-grants">
					<legend>
						{move || { selected.get().map_or_else(|| t!("Permissions").into_any(), |s| label(&s).into_any()) }}
					</legend>
					<Show
						when=move || selected.with(Option::is_some)
						fallback=|| view! { <p class="empty">{t!("Pick or add a securable.")}</p> }
					>
						{impersonable
							.then(|| {
								view! {
									<div class="segmented-buttons" role="group" aria-label=t!("Which permissions")>
										<button
											class="flat"
											aria-pressed=move || (!effective_view.get()).to_string()
											on:click=move |_| effective_view.set(false)
										>
											{t!("Explicit")}
										</button>
										<button
											class="flat"
											aria-pressed=move || effective_view.get().to_string()
											on:click=move |_| effective_view.set(true)
										>
											{t!("Effective")}
										</button>
									</div>
								}
							})}
						<input
							class="mapping-filter"
							type="search"
							autocomplete="off"
							aria-label=t!("Filter permissions")
							placeholder=t!("Filter")
							prop:value=move || filter.get()
							on:input=move |ev| filter.set(event_target_value(&ev))
						/>
						<Show when=move || !effective_view.get() fallback=effective_panel>
							<div class="grant-scroll">
								<table class="details-table grant-table" aria-label=t!("Permissions")>
									<thead>
										<tr>
											<th scope="col">{t!("Permission")}</th>
											<th scope="col">{t!("Grantor")}</th>
											<th scope="col">{t!("State")}</th>
										</tr>
									</thead>
									<tbody>
										<For each=rows key=|r| r.key.clone() let:r>
											{
												let Row { permission, grantor, state, .. } = r;
												let (p1, g1) = (permission.clone(), grantor.clone());
												let (p2, g2) = (permission.clone(), grantor.clone());
												let now = Memo::new(move |_| shown(&p1, &g1, state).unwrap_or(state));
												let changed = move || now.get() != state;
												let name = grantor
													.as_ref()
													.map_or_else(
														|| t!("{0}: state", 0 = permission.clone()),
														|g| t!("{0} from {1}: state", 0 = permission.clone(), 1 = g.clone()),
													);
												view! {
													<tr class:changed=changed>
														<th scope="row">{permission}</th>
														<td>
															<bdi dir="ltr">{grantor.clone().unwrap_or_default()}</bdi>
														</td>
														<td>
															<select
																aria-label=name
																disabled=frozen
																prop:value=move || state_value(now.get())
																on:change=move |ev| {
																	let to = STATES
																		.iter()
																		.find(|(_, v)| *v == event_target_value(&ev))
																		.map_or(PermissionState::None, |(s, _)| *s);
																	set(p2.clone(), g2.clone(), state, to);
																}
															>
																{STATES
																	.iter()
																	.map(|&(s, v)| {
																		view! {
																			<option value=v selected=move || now.get() == s>
																				{state_text(s)}
																			</option>
																		}
																	})
																	.collect_view()}
															</select>
														</td>
													</tr>
												}
											}
										</For>
									</tbody>
								</table>
							</div>
							{move || {
								let sec = selected.get()?;
								let cols = columns();
								let mut replaced: Vec<String> = edits
									.with(|e| {
										e.iter()
											.filter(|c| c.securable.same(&sec))
											.map(|c| c.permission.clone())
											.filter(|p| cols.iter().any(|e| &e.permission == p))
											.collect()
									});
								replaced.sort();
								replaced.dedup();
								(!replaced.is_empty())
									.then(|| {
										view! {
											<p class="warning">
												{t!(
													"Changing {0} on the whole object replaces its column permissions for {0}.",
																0 = replaced.join(", "),
												)}
											</p>
										}
									})
							}}
							{move || {
								let cols = columns();
								(!cols.is_empty())
									.then(|| {
										view! {
											<p class="hint">{t!("Column permissions (shown, not changed here):")}</p>
											<ul class="column-grants">
												{cols
													.into_iter()
													.map(|e| {
														view! {
															<li>
																{e.permission} " (" <bdi dir="ltr">{e.column.unwrap_or_default()}</bdi> "): "
																{state_text(e.state)} " · " <bdi dir="ltr">{e.grantor}</bdi>
															</li>
														}
													})
													.collect_view()}
											</ul>
										}
									})
							}}
						</Show>
					</Show>
				</fieldset>
			</div>
		}
		.into_any()
	};

	view! {
		<div class="page-form login-page securables-page" role="form" aria-label=t!("Securables")>
			<header class="page-head">
				<h2>{move || t!("Securables · {0}.{1}", 0 = database.get_value(), 1 = grantee.get_value())}</h2>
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
				<button
					class="flat"
					disabled=move || busy.get()
					on:click=move |_| {
						busy.set(true);
						status.set(None);
						load();
					}
				>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none_or(|s| s.is_empty()) on:click=to_window>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite" tabindex="-1" node_ref=status_line>
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing permissions needs an operator.")}</p> }.into_any());
						}
						let problems = problems();
						if problems.is_empty() || edits.with(Vec::is_empty) {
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
						{move || {
							let n = edits.with(Vec::len);
							if n == 0 { t!("Save").to_owned() } else { t!("Save ({0})", 0 = n) }
						}}
					</button>
				</Show>
			</footer>
		</div>
	}
}
