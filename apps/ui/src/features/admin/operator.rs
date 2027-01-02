//! New Operator and Operator Properties (SSMS: SQL Server Agent → Operators): the operator, the addresses it is
//! told at, when its pager is on duty, and (read-only) the alerts and jobs that tell it. Saving opens or runs the msdb
//! calls in a query window.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::agent_objects::{OperatorDefinition, OperatorForm};
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::objects::ObjectKind;
use ssmw_protocol::{AgentCall, ConnectionId, Reply};
use ssmw_scripting::agent_objects::{operator_drop_script, operator_save_script};
use ssmw_ui_kit::{Question, icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::admin::job_edit::{day_names, time_field, time_number};
use crate::workspace::use_open_servers;

/// The page's heading (and tab title).
pub(crate) fn operator_title(name: Option<&str>) -> String {
	name.map_or_else(
		|| t!("New Operator").to_owned(),
		|n| t!("Operator Properties · {0}", 0 = n),
	)
}

/// A pager time of the operator: how it is read and written.
type TimeField = (fn(&OperatorDefinition) -> i32, fn(&mut OperatorDefinition, i32));

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn OperatorView(doc: u32, connection: ConnectionId, name: Option<String>) -> impl IntoView {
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
	let form = RwSignal::new(None::<Result<OperatorForm, String>>);
	let operator = RwSignal::new(OperatorDefinition::default());
	let loaded = RwSignal::new(OperatorDefinition::default());
	let sent = RwSignal::new(false);
	let note = RwSignal::new(None::<String>);
	let load = move || {
		let was_sent = sent.get_untracked();
		let had = form.with_untracked(|f| f.as_ref().is_some_and(Result::is_ok));
		let read_before = form.with_untracked(|f| {
			f.as_ref()
				.and_then(|f| f.as_ref().ok())
				.and_then(|f| f.operator.clone())
		});
		if !had {
			form.set(None);
		}
		note.set(None);
		let name = wanted.get_value();
		spawn_local(async move {
			let read = match api
				.call(AgentCall::OperatorForm { connection, name })
				.await
				.map(|r| match r {
					Reply::OperatorForm(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = sent.try_set(false);
			match read {
				Ok(f) => {
					let start = f.operator.clone().unwrap_or_else(|| OperatorDefinition {
						enabled: true,
						weekday_start: 80_000,
						weekday_end: 180_000,
						saturday_start: 80_000,
						saturday_end: 180_000,
						sunday_start: 80_000,
						sunday_end: 180_000,
						..OperatorDefinition::default()
					});
					// The run changed nothing (it failed, or a new one isn't there): the edits stay.
					let kept = was_sent && f.operator == read_before;
					if kept {
						let _ = note.try_set(Some(
							t!("Nothing changed on the server: the query window says why.").to_owned(),
						));
					} else {
						let _ = operator.try_set(start.clone());
					}
					let _ = loaded.try_set(start);
					if let Some(o) = &f.operator {
						wanted.set_value(Some(o.name.clone()));
						docs.show_agent_object(doc, &o.name);
					}
					if was_sent
						&& !kept
						&& let Some(reload) = reload
					{
						reload.folder(connection, ObjectKind::OperatorsFolder);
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
	let before = move || read().and_then(|f| f.operator);
	let editable = move || can_change && !sent.get();
	let dirty = move || operator.with(|o| loaded.with(|l| o != l));
	let problems = move || {
		let mut out = operator.with(OperatorDefinition::problems);
		let name = operator.with(|o| o.name.trim().to_lowercase());
		let renamed = before().is_none_or(|b| b.name.trim().to_lowercase() != name);
		if renamed && read().is_some_and(|f| f.names.iter().any(|n| n.to_lowercase() == name)) {
			out.push(t!("Another operator has this name.").to_owned());
		}
		out
	};
	let script = move || {
		if !problems().is_empty() {
			return None;
		}
		Some(operator_save_script(before().as_ref(), &operator.get())).filter(|s| !s.is_empty())
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some("msdb".into()), Some(text));
			return;
		}
		let name = operator.with_untracked(|o| o.name.trim().to_owned());
		let question = if before().is_none() {
			t!("Create the operator {0}?", 0 = name)
		} else {
			t!("Change the operator {0}?", 0 = name)
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), false, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("msdb".into()),
				text,
				ObjectKind::OperatorsFolder,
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
			"Delete the operator {0}? The alerts and jobs that tell it stop telling anyone.",
			0 = b.name.clone()
		);
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Delete"), true, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("msdb".into()),
				operator_drop_script(&b.name),
				ObjectKind::OperatorsFolder,
			);
			docs.close(doc);
		});
	};

	let field =
		move |label: &'static str, get: fn(&OperatorDefinition) -> String, set: fn(&mut OperatorDefinition, String)| {
			view! {
				<label>
					{label}
					<input
						disabled=move || !editable()
						prop:value=move || operator.with(get)
						on:input=move |ev| {
							let v = event_target_value(&ev);
							operator.update(|o| set(o, v));
						}
					/>
				</label>
			}
		};
	let time = move |label: &'static str, (get, set): TimeField| {
		view! {
			<label>
				{label}
				<input
					type="time"
					step="1"
					disabled=move || !editable()
					prop:value=move || time_field(operator.with(get))
					on:change=move |ev| {
						if let Some(v) = time_number(&event_target_value(&ev)) {
							operator.update(|o| set(o, v));
						} else {
							operator.update(|_| {});
						}
					}
				/>
			</label>
		}
	};

	let body = move |f: OperatorForm| {
		let pager = !f.managed_instance;
		view! {
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					{field(t!("Name"), |o| o.name.clone(), |o, v| o.name = v)} <label class="check">
						<input
							type="checkbox"
							disabled=move || !editable()
							prop:checked=move || operator.with(|o| o.enabled)
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								operator.update(|o| o.enabled = on);
							}
						/>
						{t!("Enabled")}
					</label> {field(t!("E-mail name"), |o| o.email.clone(), |o, v| o.email = v)}
					{pager.then(|| field(t!("Pager e-mail name"), |o| o.pager.clone(), |o, v| o.pager = v))}
				</div>
			</fieldset>
			{pager
				.then(|| {
					view! {
						<fieldset class="card">
							<legend>{t!("Pager on duty")}</legend>
							<div class="checks role-checks">
								{(0..7)
									.map(|d| {
										let bit = 1 << d;
										view! {
											<label class="check">
												<input
													type="checkbox"
													disabled=move || !editable()
													prop:checked=move || operator.with(|o| o.pager_days & bit != 0)
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														operator
															.update(|o| {
																o.pager_days = if on { o.pager_days | bit } else { o.pager_days & !bit };
															});
													}
												/>
												{day_names(bit).join("")}
											</label>
										}
									})
									.collect_view()}
							</div>
							<div class="form-grid">
								{time(t!("Workdays from"), (|o| o.weekday_start, |o, v| o.weekday_start = v))}
								{time(t!("Workdays until"), (|o| o.weekday_end, |o, v| o.weekday_end = v))}
								{time(t!("Saturday from"), (|o| o.saturday_start, |o, v| o.saturday_start = v))}
								{time(t!("Saturday until"), (|o| o.saturday_end, |o, v| o.saturday_end = v))}
								{time(t!("Sunday from"), (|o| o.sunday_start, |o, v| o.sunday_start = v))}
								{time(t!("Sunday until"), (|o| o.sunday_end, |o, v| o.sunday_end = v))}
							</div>
						</fieldset>
					}
				})}
			<fieldset class="card">
				<legend>{t!("Who tells it")}</legend>
				{(f.alerts.is_empty() && f.jobs.is_empty())
					.then(|| view! { <p class="empty">{t!("No alerts or jobs tell it.")}</p> })}
				<ul class="paths">
					{f
						.alerts
						.iter()
						.map(|(alert, method)| {
							let how = match method {
								1 => t!("e-mail"),
								2 => t!("pager"),
								_ => t!("e-mail and pager"),
							};
							view! { <li>{t!("Alert {0} ({1})", 0 = alert.clone(), 1 = how)}</li> }
						})
						.collect_view()}
					{f.jobs.iter().map(|job| view! { <li>{t!("Job {0}", 0 = job.clone())}</li> }).collect_view()}
				</ul>
			</fieldset>
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page"
			role="form"
			aria-label=move || operator_title(before().map(|o| o.name).as_deref())
		>
			<header class="page-head">
				<h2>{move || operator_title(before().map(|o| o.name).as_deref())}</h2>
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
