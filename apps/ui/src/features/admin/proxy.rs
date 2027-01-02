//! New Proxy and Proxy Properties (SSMS: SQL Server Agent → Proxies): the credential a job step other than T-SQL
//! runs as, the subsystems it may run, and the logins and roles that may use it. Saving opens or runs the msdb calls
//! in a query window.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::agent_objects::{ProxyDefinition, ProxyForm, ProxyPrincipal};
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::objects::ObjectKind;
use ssmw_protocol::{AgentCall, ConnectionId, Reply};
use ssmw_scripting::agent_objects::{proxy_drop_script, proxy_save_script};
use ssmw_ui_kit::{Question, icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// Subsystems and principals in one order, so taking one out and back isn't a change.
fn tidy(p: &mut ProxyDefinition) {
	p.subsystems.sort_by_key(|s| s.to_lowercase());
	p.principals.sort();
}

/// The page's heading (and tab title).
pub(crate) fn proxy_title(name: Option<&str>) -> String {
	name.map_or_else(|| t!("New Proxy").to_owned(), |n| t!("Proxy Properties · {0}", 0 = n))
}

/// A principal kind's picker: its label, its names and how one is made.
type PrincipalPick = (&'static str, Vec<String>, fn(String) -> ProxyPrincipal);

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn ProxyView(doc: u32, connection: ConnectionId, name: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = StoredValue::new(open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	}));
	let wanted = StoredValue::new(name);
	let form = RwSignal::new(None::<Result<ProxyForm, String>>);
	let proxy = RwSignal::new(ProxyDefinition::default());
	let loaded = RwSignal::new(ProxyDefinition::default());
	let sent = RwSignal::new(false);
	let note = RwSignal::new(None::<String>);
	// The principal being added: its kind (0 login, 1 server role, 2 msdb role) and name.
	let adding = RwSignal::new((0_usize, String::new()));
	let load = move || {
		let was_sent = sent.get_untracked();
		let had = form.with_untracked(|f| f.as_ref().is_some_and(Result::is_ok));
		let read_before = form.with_untracked(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.proxy.clone()));
		if !had {
			form.set(None);
		}
		note.set(None);
		let name = wanted.get_value();
		spawn_local(async move {
			let read = match api
				.call(AgentCall::ProxyForm { connection, name })
				.await
				.map(|r| match r {
					Reply::ProxyForm(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = sent.try_set(false);
			match read {
				Ok(mut f) => {
					if let Some(p) = f.proxy.as_mut() {
						tidy(p);
					}
					let start = f.proxy.clone().unwrap_or_else(|| ProxyDefinition {
						enabled: true,
						..ProxyDefinition::default()
					});
					let kept = was_sent && f.proxy == read_before;
					if kept {
						let _ = note.try_set(Some(
							t!("Nothing changed on the server: the query window says why.").to_owned(),
						));
					} else {
						let _ = proxy.try_set(start.clone());
					}
					let _ = loaded.try_set(start);
					if let Some(p) = &f.proxy {
						wanted.set_value(Some(p.name.clone()));
						docs.show_agent_object(doc, &p.name);
					}
					if was_sent
						&& !kept
						&& let Some(reload) = reload
					{
						reload.folder(connection, ObjectKind::ProxiesFolder);
					}
					let _ = form.try_set(Some(Ok(f)));
				}
				// A page already showing keeps it (and its edits): a new or renamed one that isn't there, a lost
				// connection. The next Refresh reads the one the page had.
				Err(e) if had => {
					if was_sent {
						wanted.set_value(read_before.as_ref().map(|b| b.name.clone()));
						let _ = note.try_set(Some(
							t!("Nothing changed on the server: the query window says why.").to_owned(),
						));
					} else {
						let _ = note.try_set(Some(e));
					}
				}
				Err(e) => {
					let _ = form.try_set(Some(Err(e)));
				}
			}
		});
	};
	load();
	let read = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).cloned());
	let before = move || read().and_then(|f| f.proxy);
	let editable = move || can_change && !sent.get();
	let dirty = move || proxy.with(|p| loaded.with(|l| p != l));
	let problems = move || {
		let mut out = proxy.with(ProxyDefinition::problems);
		let name = proxy.with(|p| p.name.trim().to_lowercase());
		let renamed = before().is_none_or(|b| b.name.trim().to_lowercase() != name);
		if renamed && read().is_some_and(|f| f.names.iter().any(|n| n.to_lowercase() == name)) {
			out.push(t!("Another proxy has this name.").to_owned());
		}
		out
	};
	let script = move || {
		if !problems().is_empty() {
			return None;
		}
		Some(proxy_save_script(before().as_ref(), &proxy.get())).filter(|s| !s.is_empty())
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some("msdb".into()), Some(text));
			return;
		}
		let name = proxy.with_untracked(|p| p.name.trim().to_owned());
		let question = if before().is_none() {
			t!("Create the proxy {0}?", 0 = name)
		} else {
			t!("Change the proxy {0}?", 0 = name)
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), false, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("msdb".into()),
				text,
				ObjectKind::ProxiesFolder,
			);
			sent.set(true);
			wanted.set_value(Some(name.clone()));
		});
	};
	let refresh = move || {
		if dirty() && !sent.get_untracked() {
			confirm.ask(
				Question::new(t!("Discard the changes that were not saved?"), t!("Discard changes")).danger(),
				load,
			);
		} else {
			load();
		}
	};
	let drop = move || {
		let Some(b) = before() else { return };
		let question = t!(
			"Delete the proxy {0}? SQL Server refuses while job steps run in it.",
			0 = b.name.clone()
		);
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Delete"), true, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("msdb".into()),
				proxy_drop_script(&b.name),
				ObjectKind::ProxiesFolder,
			);
			docs.close(doc);
		});
	};

	let body = move |f: ProxyForm| {
		let credentials = f.credentials.clone();
		let subsystems = f.subsystems.clone();
		let picks: StoredValue<Vec<PrincipalPick>> = StoredValue::new(vec![
			(
				t!("Login"),
				f.logins.clone(),
				ProxyPrincipal::Login as fn(String) -> ProxyPrincipal,
			),
			(t!("Server role"), f.server_roles.clone(), ProxyPrincipal::ServerRole),
			(t!("msdb role"), f.msdb_roles.clone(), ProxyPrincipal::MsdbRole),
		]);
		let used_by = f.used_by.clone();
		view! {
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Name")}
						<input
							disabled=move || !editable()
							prop:value=move || proxy.with(|p| p.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								proxy.update(|p| p.name = v);
							}
						/>
					</label>
					<label>
						{t!("Credential")}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v = event_target_value(&ev);
								proxy.update(|p| p.credential = v);
							}
						>
							<option value="" prop:selected=move || proxy.with(|p| p.credential.is_empty())>
								{t!("(pick one)")}
							</option>
							{credentials
								.iter()
								.map(|c| {
									let me = c.clone();
									view! {
										<option value=c.clone() prop:selected=move || proxy.with(|p| p.credential == me)>
											{c.clone()}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<label class="check">
						<input
							type="checkbox"
							disabled=move || !editable()
							prop:checked=move || proxy.with(|p| p.enabled)
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								proxy.update(|p| p.enabled = on);
							}
						/>
						{t!("Enabled")}
					</label>
				</div>
				<label>
					{t!("Description")}
					<textarea
						rows="2"
						disabled=move || !editable()
						prop:value=move || proxy.with(|p| p.description.clone())
						on:input=move |ev| {
							let v = event_target_value(&ev);
							proxy.update(|p| p.description = v);
						}
					/>
				</label>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Subsystems it may run")}</legend>
				<div class="checks role-checks">
					{subsystems
						.into_iter()
						.map(|s| {
							let me = s.clone();
							let me2 = s.clone();
							view! {
								<label class="check">
									<input
										type="checkbox"
										disabled=move || !editable()
										prop:checked=move || proxy.with(|p| p.subsystems.contains(&me))
										on:change=move |ev| {
											let on = event_target_checked(&ev);
											let s = me2.clone();
											proxy
												.update(|p| {
													p.subsystems.retain(|x| *x != s);
													if on {
														p.subsystems.push(s);
													}
													tidy(p);
												});
										}
									/>
									{s}
								</label>
							}
						})
						.collect_view()}
				</div>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Who may use it")}</legend>
				<p class="hint">{t!("sysadmin may use every proxy.")}</p>
				<ul class="paths">
					<For each=move || proxy.with(|p| p.principals.clone()) key=Clone::clone let(principal)>
						{
							let label = match &principal {
								ProxyPrincipal::Login(n) => t!("Login {0}", 0 = n.clone()),
								ProxyPrincipal::ServerRole(n) => t!("Server role {0}", 0 = n.clone()),
								ProxyPrincipal::MsdbRole(n) => t!("msdb role {0}", 0 = n.clone()),
							};
							let aria = t!("Remove {0}", 0 = label.clone());
							view! {
								<li>
									<span>{label}</span>
									<Show when=editable>
										<button
											class="ghost"
											aria-label=aria.clone()
											on:click={
												let principal = principal.clone();
												move |_| {
													let gone = principal.clone();
													proxy.update(|p| p.principals.retain(|x| *x != gone));
													crate::features::admin::job::focus_later(".proxy-kind");
												}
											}
										>
											{t!("Remove")}
										</button>
									</Show>
								</li>
							}
						}
					</For>
				</ul>
				<Show when=editable>
					<div class="inline-fields">
						<label>
							{t!("Kind")}
							<select
								class="proxy-kind"
								on:change=move |ev| {
									let v = event_target_value(&ev).parse().unwrap_or(0);
									adding.set((v, String::new()));
								}
							>
								{picks
									.with_value(|all| {
										all
											.iter()
											.enumerate()
											.map(|(i, (label, _, _))| {
												view! {
													<option value=i.to_string() prop:selected=move || adding.with(|a| a.0 == i)>
														{*label}
													</option>
												}
											})
											.collect_view()
									})}
							</select>
						</label>
						<label>
							{t!("Member")}
							<select
								class="proxy-member"
								on:change=move |ev| {
									let v = event_target_value(&ev);
									adding.update(|a| a.1 = v);
								}
							>
								<option value="" prop:selected=move || adding.with(|a| a.1.is_empty())>
									{t!("(pick one)")}
								</option>
								{move || {
									let kind = adding.with(|a| a.0);
									picks
										.with_value(|all| all.get(kind).map(|(_, names, _)| names.clone()).unwrap_or_default())
										.into_iter()
										.map(|n| {
											let me = n.clone();
											let value = n.clone();
											view! {
												<option value=value prop:selected=move || adding.with(|a| a.1 == me)>
													{n}
												</option>
											}
										})
										.collect_view()
								}}
							</select>
						</label>
						<button
							class="ghost"
							disabled=move || adding.with(|a| a.1.is_empty())
							on:click=move |_| {
								let (kind, name) = adding.get_untracked();
								let Some(make) = picks.with_value(|all| all.get(kind).map(|(_, _, make)| *make)) else {
									return;
								};
								let principal = make(name);
								proxy
									.update(|p| {
										if !p.principals.contains(&principal) {
											p.principals.push(principal);
										}
										tidy(p);
									});
								adding.update(|a| a.1.clear());
								crate::features::admin::job::focus_later(".proxy-member");
							}
						>
							{icon("plus")}
							{t!("Add")}
						</button>
					</div>
				</Show>
			</fieldset>
			{(!used_by.is_empty())
				.then(|| {
					view! {
						<fieldset class="card">
							<legend>{t!("Job steps that run in it")}</legend>
							<ul class="paths">
								{used_by
									.iter()
									.map(|(job, step)| view! { <li>{t!("{0} · step {1}", 0 = job.clone(), 1 = step.clone())}</li> })
									.collect_view()}
							</ul>
						</fieldset>
					}
				})}
		}
		.into_any()
	};

	view! {
		<div class="page-form login-page" role="form" aria-label=move || proxy_title(before().map(|p| p.name).as_deref())>
			<header class="page-head">
				<h2>{move || proxy_title(before().map(|p| p.name).as_deref())}</h2>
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
				<button class="flat" on:click=move |_| refresh()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<Show when=move || can_change && !sent.get() && before().is_some()>
					<button class="flat" on:click=move |_| drop()>
						{icon("trash-2")}
						{t!("Delete…")}
					</button>
				</Show>
				<div class="page-status" aria-live="polite">
					{move || {
						if sent.get() {
							return Some(
								view! { <p class="hint">{t!("Running in a query window: Refresh to see the result.")}</p> }.into_any(),
							);
						}
						if form.with(|f| !matches!(f, Some(Ok(_)))) {
							return None;
						}
						if let Some(n) = note.get() {
							return Some(
								view! {
									<p class="warning" role="status">
										{n}
									</p>
								}
									.into_any(),
							);
						}
						let problems = problems();
						(!problems.is_empty())
							.then(|| {
								view! {
									<ul class="problems">
										{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
									</ul>
								}
									.into_any()
							})
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=move || script().is_none() || sent.get() on:click=move |_| to_window(true)>
						{t!("Apply")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
