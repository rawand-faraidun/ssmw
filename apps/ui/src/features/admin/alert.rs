//! New Alert and Alert Properties (SSMS: SQL Server Agent → Alerts): what it answers (an error by number, a
//! severity, a performance counter crossing a value), the job it starts, the operators it tells and how, and its
//! options. Saving opens or runs the msdb calls in a query window.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::agent_objects::{AlertDefinition, AlertForm, AlertKind, AlertNotification};
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::objects::ObjectKind;
use ssmw_protocol::{AgentCall, ConnectionId, Reply};
use ssmw_scripting::agent_objects::{alert_drop_script, alert_save_script};
use ssmw_ui_kit::{Question, icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The page's heading (and tab title).
pub(crate) fn alert_title(name: Option<&str>) -> String {
	name.map_or_else(|| t!("New Alert").to_owned(), |n| t!("Alert Properties · {0}", 0 = n))
}

const KINDS: [(AlertKind, &str); 3] = [
	(AlertKind::Message, "message"),
	(AlertKind::Severity, "severity"),
	(AlertKind::Performance, "performance"),
];

fn kind_text(kind: &AlertKind) -> &'static str {
	match kind {
		AlertKind::Message => t!("An error by its number"),
		AlertKind::Severity => t!("Errors of a severity"),
		AlertKind::Performance => t!("A performance counter"),
		AlertKind::Wmi => t!("A WMI event"),
	}
}

/// A text of the alert: how it is read and written.
type TextField = (fn(&AlertDefinition) -> String, fn(&mut AlertDefinition, String));

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn AlertView(doc: u32, connection: ConnectionId, name: Option<String>) -> impl IntoView {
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
	let form = RwSignal::new(None::<Result<AlertForm, String>>);
	let alert = RwSignal::new(AlertDefinition::default());
	let loaded = RwSignal::new(AlertDefinition::default());
	let sent = RwSignal::new(false);
	let note = RwSignal::new(None::<String>);
	let load = move || {
		let was_sent = sent.get_untracked();
		let had = form.with_untracked(|f| f.as_ref().is_some_and(Result::is_ok));
		let read_before = form.with_untracked(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.alert.clone()));
		if !had {
			form.set(None);
		}
		note.set(None);
		let name = wanted.get_value();
		spawn_local(async move {
			let read = match api
				.call(AgentCall::AlertForm { connection, name })
				.await
				.map(|r| match r {
					Reply::AlertForm(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = sent.try_set(false);
			match read {
				Ok(mut f) => {
					let start = f.alert.clone().unwrap_or_else(|| AlertDefinition {
						enabled: true,
						kind: AlertKind::Severity,
						severity: 17,
						include_description: 1,
						..AlertDefinition::default()
					});
					// Every operator gets a row (told or not), as SSMS's Response page lists them.
					let mut start = start;
					for o in &f.operators {
						if !start.notifications.iter().any(|n| n.operator == *o) {
							start.notifications.push(AlertNotification {
								operator: o.clone(),
								..AlertNotification::default()
							});
						}
					}
					start.notifications.sort_by(|a, b| a.operator.cmp(&b.operator));
					if let Some(a) = f.alert.as_mut() {
						a.notifications.clone_from(&start.notifications);
					}
					let kept = was_sent && f.alert == read_before;
					if kept {
						let _ = note.try_set(Some(
							t!("Nothing changed on the server: the query window says why.").to_owned(),
						));
					} else {
						let _ = alert.try_set(start.clone());
					}
					let _ = loaded.try_set(start);
					if let Some(a) = &f.alert {
						wanted.set_value(Some(a.name.clone()));
						docs.show_agent_object(doc, &a.name);
					}
					if was_sent
						&& !kept
						&& let Some(reload) = reload
					{
						reload.folder(connection, ObjectKind::AlertsFolder);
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
	let before = move || read().and_then(|f| f.alert);
	let wmi = move || alert.with(|a| a.kind == AlertKind::Wmi);
	let editable = move || can_change && !sent.get() && !wmi();
	let dirty = move || alert.with(|a| loaded.with(|l| a != l));
	// The chosen counter's instances (none: it has none).
	let instances = move || {
		let (object, counter) = alert.with(|a| (a.condition.object.clone(), a.condition.counter.clone()));
		form.with(|f| {
			f.as_ref()
				.and_then(|f| f.as_ref().ok())
				.and_then(|f| f.counters.iter().find(|(o, _)| *o == object))
				.and_then(|(_, counters)| counters.iter().find(|(c, _)| *c == counter))
				.map(|(_, instances)| instances.clone())
				.unwrap_or_default()
		})
	};
	let problems = move || {
		let mut out = alert.with(AlertDefinition::problems);
		if alert.with(|a| a.kind == AlertKind::Performance && a.condition.instance.trim().is_empty())
			&& !instances().is_empty()
		{
			out.push(t!("Pick the counter's instance.").to_owned());
		}
		let name = alert.with(|a| a.name.trim().to_lowercase());
		let renamed = before().is_none_or(|b| b.name.trim().to_lowercase() != name);
		if renamed && read().is_some_and(|f| f.names.iter().any(|n| n.to_lowercase() == name)) {
			out.push(t!("Another alert has this name.").to_owned());
		}
		out
	};
	let script = move || {
		if !problems().is_empty() || wmi() {
			return None;
		}
		let prefix = read().map(|f| f.counter_prefix).unwrap_or_default();
		Some(alert_save_script(before().as_ref(), &alert.get(), &prefix)).filter(|s| !s.is_empty())
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some("msdb".into()), Some(text));
			return;
		}
		let name = alert.with_untracked(|a| a.name.trim().to_owned());
		let question = if before().is_none() {
			t!("Create the alert {0}?", 0 = name)
		} else {
			t!("Change the alert {0}?", 0 = name)
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), false, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("msdb".into()),
				text,
				ObjectKind::AlertsFolder,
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
		let question = t!("Delete the alert {0}?", 0 = b.name.clone());
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Delete"), true, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("msdb".into()),
				alert_drop_script(&b.name),
				ObjectKind::AlertsFolder,
			);
			docs.close(doc);
		});
	};

	let field = move |label: &'static str, (get, set): TextField| {
		view! {
			<label>
				{label}
				<input
					disabled=move || !editable()
					prop:value=move || alert.with(get)
					on:input=move |ev| {
						let v = event_target_value(&ev);
						alert.update(|a| set(a, v));
					}
				/>
			</label>
		}
	};
	let number = move |label: &'static str,
	                   min: &'static str,
	                   get: fn(&AlertDefinition) -> i32,
	                   set: fn(&mut AlertDefinition, i32)| {
		view! {
			<label>
				{label}
				<input
					type="number"
					class="number"
					min=min
					disabled=move || !editable()
					prop:value=move || alert.with(get).to_string()
					on:change=move |ev| {
						if let Ok(v) = event_target_value(&ev).trim().parse::<i32>() {
							alert.update(|a| set(a, v));
						} else {
							alert.update(|_| {});
						}
					}
				/>
			</label>
		}
	};

	let body = move |f: AlertForm| {
		// The alert's database stays pickable when it is no longer there (dropped, offline).
		let mut databases = f.databases.clone();
		if let Some(d) = f.alert.as_ref().and_then(|a| a.database.clone())
			&& !databases.contains(&d)
		{
			databases.insert(0, d);
		}
		let jobs = f.jobs.clone();
		let objects = StoredValue::new(f.counters.clone());
		let pager = !f.managed_instance;
		view! {
			{move || wmi().then(|| view! { <p class="warning">{t!("WMI alerts are changed in a query window.")}</p> })}
			{f
				.linux
				.then(|| {
					view! { <p class="warning">{t!("SQL Server Agent on Linux keeps alerts but doesn't raise them.")}</p> }
				})}
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					{field(t!("Name"), (|a| a.name.clone(), |a, v| a.name = v))} <label class="check">
						<input
							type="checkbox"
							disabled=move || !editable()
							prop:checked=move || alert.with(|a| a.enabled)
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								alert.update(|a| a.enabled = on);
							}
						/>
						{t!("Enabled")}
					</label>
					<label>
						{t!("It answers")}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v = event_target_value(&ev);
								if let Some((kind, _)) = KINDS.iter().find(|(_, key)| *key == v) {
									alert.update(|a| a.kind = kind.clone());
								}
							}
						>
							{KINDS
								.iter()
								.map(|(kind, key)| {
									let me = kind.clone();
									view! {
										<option value=*key prop:selected=move || alert.with(|a| a.kind == me)>
											{kind_text(kind)}
										</option>
									}
								})
								.collect_view()}
							{move || {
								wmi()
									.then(|| {
										view! {
											<option value="wmi" selected>
												{kind_text(&AlertKind::Wmi)}
											</option>
										}
									})
							}}
						</select>
					</label>
				</div>
				<Show when=wmi>
					<div class="form-grid">
						<label>
							{t!("Namespace")}
							<input type="text" readonly prop:value=move || alert.with(|a| a.wmi_namespace.clone()) />
						</label>
						<label>
							{t!("Query")} <input type="text" readonly prop:value=move || alert.with(|a| a.wmi_query.clone()) />
						</label>
					</div>
				</Show>
				<Show when=move || alert.with(|a| matches!(a.kind, AlertKind::Message | AlertKind::Severity))>
					<div class="form-grid">
						<Show
							when=move || alert.with(|a| a.kind == AlertKind::Message)
							fallback=move || number(t!("Severity (1–25)"), "1", |a| a.severity, |a, v| a.severity = v)
						>
							{number(t!("Error number"), "1", |a| a.message_id, |a, v| a.message_id = v)}
						</Show>
						<label>
							{t!("Database")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v = event_target_value(&ev);
									alert.update(|a| a.database = (!v.is_empty()).then_some(v));
								}
							>
								<option value="" prop:selected=move || alert.with(|a| a.database.is_none())>
									{t!("(any)")}
								</option>
								{databases
									.iter()
									.map(|d| {
										let me = d.clone();
										view! {
											<option value=d.clone() prop:selected=move || alert.with(|a| a.database.as_deref() == Some(&me))>
												{d.clone()}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
						{field(t!("Message contains"), (|a| a.keyword.clone(), |a, v| a.keyword = v))}
					</div>
				</Show>
				<Show when=move || alert.with(|a| a.kind == AlertKind::Performance)>
					<div class="form-grid">
						<label>
							{t!("Object")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v = event_target_value(&ev);
									alert
										.update(|a| {
											a.condition.object = v;
											a.condition.counter.clear();
											a.condition.instance.clear();
										});
								}
							>
								<option value="" prop:selected=move || alert.with(|a| a.condition.object.is_empty())>
									{t!("(pick one)")}
								</option>
								{objects
									.with_value(|all| {
										all
											.iter()
											.map(|(o, _)| {
												let me = o.clone();
												view! {
													<option value=o.clone() prop:selected=move || alert.with(|a| a.condition.object == me)>
														{o.clone()}
													</option>
												}
											})
											.collect_view()
									})}
							</select>
						</label>
						<label>
							{t!("Counter")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v = event_target_value(&ev);
									alert
										.update(|a| {
											a.condition.counter = v;
											a.condition.instance.clear();
										});
								}
							>
								<option value="" prop:selected=move || alert.with(|a| a.condition.counter.is_empty())>
									{t!("(pick one)")}
								</option>
								{move || {
									let object = alert.with(|a| a.condition.object.clone());
									objects
										.with_value(|all| {
											all
												.iter()
												.find(|(o, _)| *o == object)
												.map(|(_, counters)| counters.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>())
												.unwrap_or_default()
										})
										.into_iter()
										.map(|c| {
											let me = c.clone();
											let value = c.clone();
											view! {
												<option value=value prop:selected=move || alert.with(|a| a.condition.counter == me)>
													{c}
												</option>
											}
										})
										.collect_view()
								}}
							</select>
						</label>
						<Show when=move || !instances().is_empty() || alert.with(|a| !a.condition.instance.is_empty())>
							<label>
								{t!("Instance")}
								<select
									disabled=move || !editable()
									on:change=move |ev| {
										let v = event_target_value(&ev);
										alert.update(|a| a.condition.instance = v);
									}
								>
									<option value="" prop:selected=move || alert.with(|a| a.condition.instance.is_empty())>
										{t!("(pick one)")}
									</option>
									{move || {
										let mut list = instances();
										let current = alert.with(|a| a.condition.instance.clone());
										if !current.is_empty() && !list.contains(&current) {
											list.insert(0, current);
										}
										list
											.into_iter()
											.map(|i| {
												let me = i.clone();
												let value = i.clone();
												view! {
													<option value=value prop:selected=move || alert.with(|a| a.condition.instance == me)>
														{i}
													</option>
												}
											})
											.collect_view()
									}}
								</select>
							</label>
						</Show>
						<label>
							{t!("Alert when the counter")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v = event_target_value(&ev);
									alert.update(|a| a.condition.comparator = v);
								}
							>
								<option value="" prop:selected=move || alert.with(|a| a.condition.comparator.is_empty())>
									{t!("(pick one)")}
								</option>
								{[(">", t!("rises above")), ("<", t!("falls below")), ("=", t!("becomes equal to"))]
									.into_iter()
									.map(|(v, label)| {
										view! {
											<option value=v prop:selected=move || alert.with(|a| a.condition.comparator == v)>
												{label}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
						{field(t!("Value"), (|a| a.condition.value.clone(), |a, v| a.condition.value = v))}
					</div>
				</Show>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Response")}</legend>
				<label>
					{t!("Start a job")}
					<select
						disabled=move || !editable()
						on:change=move |ev| {
							let v = event_target_value(&ev);
							alert.update(|a| a.job_id = (!v.is_empty()).then_some(v));
						}
					>
						<option value="" prop:selected=move || alert.with(|a| a.job_id.is_none())>
							{t!("(none)")}
						</option>
						{jobs
							.iter()
							.map(|(id, name)| {
								let me = id.to_lowercase();
								view! {
									<option
										value=id.clone()
										prop:selected=move || alert.with(|a| a.job_id.as_deref().is_some_and(|j| j.to_lowercase() == me))
									>
										{name.clone()}
									</option>
								}
							})
							.collect_view()}
					</select>
				</label>
				{move || {
					alert
						.with(|a| a.notifications.is_empty())
						.then(|| view! { <p class="empty">{t!("There are no operators to tell yet.")}</p> })
				}}
				<table
					class="details-table"
					aria-label=t!("Who to tell")
					hidden=move || alert.with(|a| a.notifications.is_empty())
				>
					<thead>
						<tr>
							<th scope="col">{t!("Operator")}</th>
							<th scope="col">{t!("E-mail")}</th>
							{pager.then(|| view! { <th scope="col">{t!("Pager")}</th> })}
						</tr>
					</thead>
					<tbody>
						<For each=move || 0..alert.with(|a| a.notifications.len()) key=|i| *i let(i)>
							<tr>
								<td>
									{move || alert.with(|a| a.notifications.get(i).map(|n| n.operator.clone()).unwrap_or_default())}
								</td>
								<td>
									<input
										type="checkbox"
										aria-label=move || {
											t!(
												"E-mail {0}",
												0 = alert.with(|a| a.notifications.get(i).map(|n| n.operator.clone()).unwrap_or_default())
											)
										}
										disabled=move || !editable()
										prop:checked=move || alert.with(|a| a.notifications.get(i).is_some_and(|n| n.email))
										on:change=move |ev| {
											let on = event_target_checked(&ev);
											alert
												.update(|a| {
													if let Some(n) = a.notifications.get_mut(i) {
														n.email = on;
													}
												});
										}
									/>
								</td>
								{pager
									.then(|| {
										view! {
											<td>
												<input
													type="checkbox"
													aria-label=move || {
														t!(
															"Page {0}",
															0 = alert.with(|a| a.notifications.get(i).map(|n| n.operator.clone()).unwrap_or_default())
														)
													}
													disabled=move || !editable()
													prop:checked=move || alert.with(|a| a.notifications.get(i).is_some_and(|n| n.pager))
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														alert
															.update(|a| {
																if let Some(n) = a.notifications.get_mut(i) {
																	n.pager = on;
																}
															});
													}
												/>
											</td>
										}
									})}
							</tr>
						</For>
					</tbody>
				</table>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Options")}</legend>
				<div class="checks">
					{[(1, t!("Include the error's text in the e-mail")), (2, t!("Include the error's text in the page"))]
						.into_iter()
						.filter(|(bit, _)| pager || *bit == 1)
						.map(|(bit, label)| {
							view! {
								<label class="check">
									<input
										type="checkbox"
										disabled=move || !editable()
										prop:checked=move || alert.with(|a| a.include_description & bit != 0)
										on:change=move |ev| {
											let on = event_target_checked(&ev);
											alert
												.update(|a| {
													a.include_description = if on {
														a.include_description | bit
													} else {
														a.include_description & !bit
													};
												});
										}
									/>
									{label}
								</label>
							}
						})
						.collect_view()}
				</div>
				<div class="form-grid">
					{field(t!("Message to send too"), (|a| a.message.clone(), |a, v| a.message = v))}
					{number(t!("Wait between answers (seconds)"), "0", |a| a.delay_seconds, |a, v| a.delay_seconds = v)}
				</div>
			</fieldset>
		}
		.into_any()
	};

	view! {
		<div class="page-form login-page" role="form" aria-label=move || alert_title(before().map(|a| a.name).as_deref())>
			<header class="page-head">
				<h2>{move || alert_title(before().map(|a| a.name).as_deref())}</h2>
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
