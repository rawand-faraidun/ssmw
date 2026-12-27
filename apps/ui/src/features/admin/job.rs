//! New Job and Job Properties (SSMS: SQL Server Agent → Jobs): the job (name, owner, category, description, on or
//! off), its steps (what each runs, where, and what follows success or failure), its schedules, and who hears how it
//! went. Saving builds the msdb calls — a new job as Script As CREATE has it, an existing one only what changed, in one
//! transaction that refuses a job changed meanwhile — and opens or runs them in a query window in msdb.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::agent::JobForm;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::metadata::{JobDefinition, JobSchedule, JobStep};
use ssmw_domain::objects::ObjectKind;
use ssmw_protocol::{AgentCall, ConnectionId, Reply};
use ssmw_scripting::job_script::job_save_script;
use ssmw_ui_kit::{Question, icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::admin::job_edit::{
	ORDINALS, date_field, date_number, day_names, describe, ordinal, relative_day, renumber, time_field, time_number,
	unreachable,
};
use crate::workspace::use_open_servers;

/// A notification's operator: how it is read from and written to the job.
type OperatorField = (
	fn(&JobDefinition) -> Option<String>,
	fn(&mut JobDefinition, Option<String>),
);

/// The page's heading (and tab title).
pub(crate) fn job_title(name: Option<&str>) -> String {
	name.map_or_else(|| t!("New Job").to_owned(), |n| t!("Job Properties · {0}", 0 = n))
}

/// What a step does next, as the selects show it.
fn action_text(action: i32) -> &'static str {
	match action {
		1 => t!("Quit, reporting success"),
		2 => t!("Quit, reporting failure"),
		3 => t!("Go to the next step"),
		_ => t!("Go to step…"),
	}
}

/// A level of notifying: never, on success, on failure, when it completes.
fn level_text(level: i32) -> &'static str {
	match level {
		1 => t!("When it succeeds"),
		2 => t!("When it fails"),
		3 => t!("When it completes"),
		_ => t!("Never"),
	}
}

/// SSMS's defaults for a new step: T-SQL in master, success goes on (quits on the last), failure quits; named
/// "Step n" with the first number no other step's name has.
fn new_step(id: i32, last: bool, taken: &[JobStep]) -> JobStep {
	let name = (id..id.saturating_add(1000))
		.map(|n| t!("Step {0}", 0 = n))
		.find(|n| !taken.iter().any(|s| s.name.trim().eq_ignore_ascii_case(n)))
		.unwrap_or_default();
	JobStep {
		id,
		name,
		subsystem: "TSQL".into(),
		command: Some(String::new()),
		on_success_action: if last { 1 } else { 3 },
		on_fail_action: 2,
		database: Some("master".into()),
		..JobStep::default()
	}
}

/// Puts what the job uses (owner, category, operators, databases, subsystems, proxies) into the lists it picks from,
/// so a select shows it even when the lists don't have it (no permission to see it, or it is gone).
fn complete_lists(f: &mut JobForm, job: &JobDefinition) {
	fn add(list: &mut Vec<String>, value: Option<&String>) {
		if let Some(v) = value.filter(|v| !v.is_empty())
			&& !list.contains(v)
		{
			list.push(v.clone());
		}
	}
	add(&mut f.logins, job.owner.as_ref());
	add(&mut f.categories, job.category.as_ref());
	add(&mut f.operators, job.notify.email_operator.as_ref());
	add(&mut f.operators, job.notify.page_operator.as_ref());
	for s in &job.steps {
		add(&mut f.databases, s.database.as_ref());
		add(&mut f.subsystems, Some(&s.subsystem));
		if let Some(p) = &s.proxy
			&& !f.proxies.iter().any(|(n, _)| n == p)
		{
			f.proxies.push((p.clone(), vec![s.subsystem.clone()]));
		}
	}
}

/// A new job as SSMS starts one: enabled, the reader its owner, uncategorized, the event log told when it fails.
fn new_job(f: &JobForm) -> JobDefinition {
	let mut job = JobDefinition {
		name: String::new(),
		enabled: true,
		owner: Some(f.me.clone()),
		on_local_server: true,
		..JobDefinition::default()
	};
	job.category = f
		.categories
		.iter()
		.find(|c| c.as_str() == "[Uncategorized (Local)]")
		.cloned();
	if !f.linux && !f.managed_instance {
		job.notify.eventlog = 2;
	}
	job
}

/// Focuses the element with this id once it is drawn.
pub(crate) fn focus_id(id: String) {
	request_animation_frame(move || {
		use wasm_bindgen::JsCast as _;
		if let Some(el) = document()
			.get_element_by_id(&id)
			.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
		{
			let _ = el.focus();
		}
	});
}

/// After an edit to a page, focus what `selector` finds (once it is drawn).
pub(crate) fn focus_later(selector: &'static str) {
	request_animation_frame(move || {
		use wasm_bindgen::JsCast as _;
		if let Some(el) = document()
			.query_selector(selector)
			.ok()
			.flatten()
			.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
		{
			let _ = el.focus();
		}
	});
}

/// After step buttons move a step, the same button of its new place has focus (where the step went).
fn focus_after_move(to: usize, way: &'static str) {
	request_animation_frame(move || {
		use wasm_bindgen::JsCast as _;
		let selector = format!("[data-move=\"{way}-{to}\"]");
		let found = document().query_selector(&selector).ok().flatten();
		// At an end the button is off: the other way's one takes it.
		let other = if way == "up" { "down" } else { "up" };
		let fallback = || {
			document()
				.query_selector(&format!("[data-move=\"{other}-{to}\"]"))
				.ok()
				.flatten()
		};
		let target = found
			.and_then(|e| e.dyn_into::<web_sys::HtmlButtonElement>().ok())
			.filter(|b| !b.disabled())
			.or_else(|| fallback().and_then(|e| e.dyn_into::<web_sys::HtmlButtonElement>().ok()));
		if let Some(b) = target {
			let _ = b.focus();
		}
	});
}

/// A new schedule: daily at midnight, from today, no end.
fn new_schedule() -> JobSchedule {
	let today = js_sys::Date::new_0();
	let start = i32::try_from(today.get_full_year()).unwrap_or(2026) * 10_000
		+ i32::try_from(today.get_month() + 1).unwrap_or(1) * 100
		+ i32::try_from(today.get_date()).unwrap_or(1);
	JobSchedule {
		name: t!("Schedule").to_owned(),
		enabled: true,
		freq_type: 4,
		freq_interval: 1,
		freq_subday_type: 1,
		freq_recurrence_factor: 1,
		active_start_date: start,
		active_end_date: 99_991_231,
		active_end_time: 235_959,
		..JobSchedule::default()
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn JobView(
	doc: u32,
	connection: ConnectionId,
	job_id: Option<String>,
	name: Option<String>,
) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	let server = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	});
	let server = StoredValue::new(server);
	let wanted = StoredValue::new((job_id, name));
	let form = RwSignal::new(None::<Result<JobForm, String>>);
	let job = RwSignal::new(JobDefinition::default());
	// The step and schedule being edited (index), if any.
	let editing_step = RwSignal::new(None::<usize>);
	let editing_schedule = RwSignal::new(None::<usize>);
	let sent = RwSignal::new(false);
	// The job as it was read: what "changed" is measured against.
	let loaded = RwSignal::new(JobDefinition::default());
	// Why the last Refresh couldn't read the job, or what came of a run (the page stays as it was).
	let note = RwSignal::new(None::<String>);
	let load = move || {
		let was_sent = sent.get_untracked();
		let had = form.with_untracked(|f| f.as_ref().is_some_and(Result::is_ok));
		let read_version = form.with_untracked(|f| {
			f.as_ref()
				.and_then(|f| f.as_ref().ok())
				.and_then(|f| f.job.as_ref().map(|j| j.version))
		});
		if !had {
			form.set(None);
		}
		note.set(None);
		let (job_id, name) = wanted.get_value();
		spawn_local(async move {
			let read = match api
				.call(AgentCall::JobForm {
					connection,
					job_id,
					name,
				})
				.await
				.map(|r| match r {
					Reply::JobForm(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = sent.try_set(false);
			match read {
				Ok(mut f) => {
					let start = f.job.clone().unwrap_or_else(|| new_job(&f));
					complete_lists(&mut f, &start);
					// The run changed nothing (it failed): the edits stay, to fix and apply again.
					let kept = was_sent && f.job.as_ref().map(|j| j.version) == read_version;
					if kept {
						let _ = note.try_set(Some(
							t!("Nothing changed on the server: the query window says why.").to_owned(),
						));
						job.with_untracked(|j| complete_lists(&mut f, j));
					} else {
						let _ = job.try_set(start.clone());
						let _ = editing_step.try_set(None);
						let _ = editing_schedule.try_set(None);
					}
					let _ = loaded.try_set(start);
					if let Some(j) = &f.job
						&& let Some(id) = &j.job_id
					{
						wanted.set_value((Some(id.clone()), Some(j.name.clone())));
						docs.show_job(doc, id, &j.name);
					}
					if was_sent
						&& !kept
						&& let Some(reload) = reload
					{
						reload.folder(connection, ObjectKind::JobsFolder);
					}
					let _ = form.try_set(Some(Ok(f)));
				}
				// A page already showing keeps it (and its edits): a new job that isn't there yet, a lost connection.
				Err(e) if had => {
					if was_sent && read_version.is_none() {
						wanted.set_value((None, None));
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
	let multi = move || form.with(|f| matches!(f, Some(Ok(f)) if f.job.as_ref().is_some_and(|j| j.multi_server)));
	// Only sysadmin changes others' jobs (msdb's procedures refuse the rest), or who owns a job.
	let allowed = move || form.with(|f| matches!(f, Some(Ok(f)) if f.sysadmin || f.owned || f.job.is_none()));
	let sysadmin = move || form.with(|f| matches!(f, Some(Ok(f)) if f.sysadmin));
	// Fields can change: an operator's page, a job the reader may change, not a multiserver one, nothing sent and not
	// read back yet.
	let editable = move || can_change && allowed() && !multi() && !sent.get();
	let before = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.job.clone()));
	let is_new = move || before().is_none();
	let dirty = move || job.with(|j| loaded.with(|l| j != l));
	let problems = move || {
		let mut out = job.with(JobDefinition::problems);
		let name = job.with(|j| j.name.trim().to_lowercase());
		let renamed = before().is_none_or(|b| b.name.trim().to_lowercase() != name);
		if renamed && read().is_some_and(|f| f.job_names.iter().any(|n| n.to_lowercase() == name)) {
			out.push(t!("Another job has this name.").to_owned());
		}
		out
	};
	// The batch to run (`Ok(None)`: nothing to save), or why SSMW can't write one.
	let script = move || -> Result<Option<String>, String> {
		if !problems().is_empty() {
			return Ok(None);
		}
		job_save_script(before().as_ref(), &job.get())
			.map(|s| (!s.is_empty()).then_some(s))
			.map_err(|e| known(&e.to_string()))
	};
	let to_window = move |run: bool| {
		let Ok(Some(text)) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some("msdb".into()), Some(text));
			return;
		}
		let name = job.with_untracked(|j| j.name.clone());
		let question = if is_new() {
			t!("Create the job {0}?", 0 = name)
		} else {
			t!("Change the job {0}?", 0 = name)
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), false, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("msdb".into()),
				text,
				ObjectKind::JobsFolder,
			);
			sent.set(true);
			// A new job is known by its name until it is read back; an existing one keeps its id.
			if wanted.with_value(|(id, _)| id.is_none()) {
				wanted.set_value((None, Some(name.clone())));
			}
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
	let update_step = move |i: usize, f: &dyn Fn(&mut JobStep)| {
		job.update(|j| {
			if let Some(s) = j.steps.get_mut(i) {
				f(s);
			}
		});
	};
	let update_schedule = move |i: usize, f: &dyn Fn(&mut JobSchedule)| {
		job.update(|j| {
			if let Some(s) = j.schedules.get_mut(i) {
				f(s);
			}
		});
	};
	// Moves step `i` by `by` places (or removes it with `by == 0`), renumbering the rest.
	let reorder = move |i: usize, by: isize| {
		job.update(|j| {
			let mut order: Vec<i32> = j.steps.iter().map(|s| s.id).collect();
			if by == 0 {
				if i < order.len() {
					order.remove(i);
				}
			} else {
				let to = i.checked_add_signed(by).filter(|t| *t < order.len());
				let Some(to) = to else { return };
				order.swap(i, to);
			}
			j.start_step_id = renumber(&mut j.steps, &order, j.start_step_id);
		});
		editing_step.set(None);
	};

	let general = move |f: &JobForm| {
		let logins = f.logins.clone();
		let categories = f.categories.clone();
		view! {
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Name")}
						<input
							disabled=move || !editable()
							prop:value=move || job.with(|j| j.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								job.update(|j| j.name = v);
							}
						/>
					</label>
					<label>
						{t!("Owner")}
						<select
							disabled=move || !editable() || !sysadmin()
							on:change=move |ev| {
								let v = event_target_value(&ev);
								job.update(|j| j.owner = Some(v));
							}
						>
							{logins
								.into_iter()
								.map(|l| {
									let me = l.clone();
									let value = l.clone();
									view! {
										<option value=value prop:selected=move || job.with(|j| j.owner.as_deref() == Some(&me))>
											{l}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<label>
						{t!("Category")}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v = event_target_value(&ev);
								job.update(|j| j.category = Some(v));
							}
						>
							{categories
								.into_iter()
								.map(|c| {
									let me = c.clone();
									let value = c.clone();
									view! {
										<option value=value prop:selected=move || job.with(|j| j.category.as_deref() == Some(&me))>
											{c}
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
							prop:checked=move || job.with(|j| j.enabled)
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								job.update(|j| j.enabled = on);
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
						prop:value=move || job.with(|j| j.description.clone().unwrap_or_default())
						on:input=move |ev| {
							let v = event_target_value(&ev);
							job.update(|j| j.description = (!v.trim().is_empty()).then_some(v));
						}
					/>
				</label>
			</fieldset>
		}
	};

	let step_editor = move |i: usize, f: &JobForm| {
		let subsystems: Vec<String> = f
			.subsystems
			.iter()
			.filter(|s| !f.linux || *s == "TSQL")
			.cloned()
			.collect();
		let databases = f.databases.clone();
		let proxies = StoredValue::new(f.proxies.clone());
		let text = move |label: &'static str, get: fn(&JobStep) -> String, set: fn(&mut JobStep, String)| {
			view! {
				<label>
					{label}
					<input
						disabled=move || !editable()
						prop:value=move || job.with(|j| j.steps.get(i).map(get).unwrap_or_default())
						on:input=move |ev| {
							let v = event_target_value(&ev);
							update_step(i, &|s| set(s, v.clone()));
						}
					/>
				</label>
			}
		};
		// A count: written when the field is left (typing isn't fought), what isn't a number keeps the old value.
		let count = move |label: &'static str, get: fn(&JobStep) -> i32, set: fn(&mut JobStep, i32)| {
			view! {
				<label>
					{label}
					<input
						type="number"
						class="number"
						min="0"
						disabled=move || !editable()
						prop:value=move || job.with(|j| j.steps.get(i).map(get).unwrap_or_default().to_string())
						on:change=move |ev| {
							if let Ok(v) = event_target_value(&ev).trim().parse::<i32>() {
								update_step(i, &|s| set(s, v.max(0)));
							} else {
								job.update(|_| {});
							}
						}
					/>
				</label>
			}
		};
		let action = move |label: &'static str, success: bool| {
			let get = move |s: &JobStep| {
				if success {
					(s.on_success_action, s.on_success_step)
				} else {
					(s.on_fail_action, s.on_fail_step)
				}
			};
			view! {
				<label>
					{label}
					<select
						disabled=move || !editable()
						on:change=move |ev| {
							let v: i32 = event_target_value(&ev).parse().unwrap_or(1);
							update_step(
								i,
								&|s| {
									let (action, target) = if v > 100 { (4, v - 100) } else { (v, 0) };
									if success {
										s.on_success_action = action;
										s.on_success_step = target;
									} else {
										s.on_fail_action = action;
										s.on_fail_step = target;
									}
								},
							);
						}
					>
						{move || {
							let (now, target) = job.with(|j| j.steps.get(i).map_or((1, 0), get));
							let count = job.with(|j| j.steps.len());
							let mut options = vec![(1, action_text(1).to_owned()), (2, action_text(2).to_owned())];
							if i + 1 < count {
								options.push((3, action_text(3).to_owned()));
							}
							for other in job
								.with(|j| {
									j.steps
										.iter()
										.filter(|s| s.id != i32::try_from(i).unwrap_or(0) + 1)
										.map(|s| (s.id, s.name.clone()))
										.collect::<Vec<_>>()
								})
							{
								options.push((100 + other.0, t!("Go to step {0}: {1}", 0 = other.0, 1 = other.1)));
							}
							let selected = if now == 4 { 100 + target } else { now };
							options
								.into_iter()
								.map(|(v, label)| {
									view! {
										<option value=v.to_string() selected=v == selected>
											{label}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</label>
			}
		};
		view! {
			<fieldset class="card job-editor">
				<legend>{move || t!("Step {0}", 0 = i + 1)}</legend>
				<div class="form-grid">
					{text(t!("Step name"), |s| s.name.clone(), |s, v| s.name = v)}
					<label>
						{t!("Type")}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v = event_target_value(&ev);
								update_step(
									i,
									&|s| {
										s.subsystem.clone_from(&v);
										if v == "TSQL" {
											s.proxy = None;
											if s.database.is_none() {
												s.database = Some("master".into());
											}
										} else {
											s.database = None;
											s.database_user = None;
										}
									},
								);
							}
						>
							{subsystems
								.into_iter()
								.map(|sub| {
									let me = sub.clone();
									let value = sub.clone();
									view! {
										<option
											value=value
											prop:selected=move || job.with(|j| j.steps.get(i).is_some_and(|s| s.subsystem == me))
										>
											{sub}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label> <Show when=move || job.with(|j| j.steps.get(i).is_some_and(|s| s.subsystem == "TSQL"))>
						<label>
							{t!("Database")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v = event_target_value(&ev);
									update_step(i, &|s| s.database = Some(v.clone()));
								}
							>
								{databases
									.iter()
									.map(|d| {
										let me = d.clone();
										view! {
											<option
												value=d.clone()
												prop:selected=move || {
													job.with(|j| j.steps.get(i).is_some_and(|s| s.database.as_deref() == Some(&me)))
												}
											>
												{d.clone()}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
					</Show> <Show when=move || job.with(|j| j.steps.get(i).is_some_and(|s| s.subsystem != "TSQL"))>
						<label>
							{t!("Run as (proxy)")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v = event_target_value(&ev);
									update_step(i, &|s| s.proxy = (!v.is_empty()).then(|| v.clone()));
								}
							>
								<option value="">{t!("SQL Server Agent's service account")}</option>
								{move || {
									let subsystem = job.with(|j| j.steps.get(i).map(|s| s.subsystem.clone()).unwrap_or_default());
									proxies
										.with_value(|proxies| {
											proxies
												.iter()
												.filter(|(_, subs)| subs.contains(&subsystem))
												.map(|(p, _)| {
													let me = p.clone();
													view! {
														<option
															value=p.clone()
															prop:selected=move || {
																job.with(|j| j.steps.get(i).is_some_and(|s| s.proxy.as_deref() == Some(&me)))
															}
														>
															{p.clone()}
														</option>
													}
												})
												.collect_view()
										})
								}}
							</select>
						</label>
					</Show>
				</div>
				<label>
					{t!("Command")}
					<textarea
						class="mono"
						rows="6"
						dir="ltr"
						disabled=move || !editable()
						prop:value=move || job.with(|j| j.steps.get(i).and_then(|s| s.command.clone()).unwrap_or_default())
						on:input=move |ev| {
							let v = event_target_value(&ev);
							update_step(i, &|s| s.command = Some(v.clone()));
						}
					/>
				</label>
				<div class="form-grid">
					{action(t!("On success"), true)} {action(t!("On failure"), false)}
					{count(t!("Retry attempts"), |s| s.retry_attempts, |s, v| s.retry_attempts = v)}
					{count(t!("Retry interval (minutes)"), |s| s.retry_interval, |s, v| s.retry_interval = v)}
					{text(
						t!("Output file"),
						|s| s.output_file.clone().unwrap_or_default(),
						|s, v| s.output_file = (!v.trim().is_empty()).then(|| v.trim().to_owned()),
					)} <label class="check">
						<input
							type="checkbox"
							disabled=move || !editable()
							prop:checked=move || job.with(|j| j.steps.get(i).is_some_and(|s| s.flags & 2 != 0))
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								update_step(i, &|s| s.flags = if on { s.flags | 2 } else { s.flags & !2 });
							}
						/>
						{t!("Append to the output file")}
					</label>
				</div>
				<button
					class="ghost"
					on:click=move |_| {
						editing_step.set(None);
						focus_later(".job-new-step");
					}
				>
					{t!("Close")}
				</button>
			</fieldset>
		}
	};

	let schedule_editor = move |i: usize| {
		let get = move |f: fn(&JobSchedule) -> i32| job.with(|j| j.schedules.get(i).map(f).unwrap_or_default());
		// Written when the field is left (typing isn't fought); what isn't a number keeps the old value.
		let number =
			move |label: &'static str, min: &'static str, read: fn(&JobSchedule) -> i32, write: fn(&mut JobSchedule, i32)| {
				view! {
					<label>
						{label}
						<input
							type="number"
							class="number"
							min=min
							disabled=move || !editable()
							prop:value=move || get(read).to_string()
							on:change=move |ev| {
								if let Ok(v) = event_target_value(&ev).trim().parse::<i32>() {
									update_schedule(i, &|s| write(s, v));
								} else {
									job.update(|_| {});
								}
							}
						/>
					</label>
				}
			};
		// A select of `(value, label)` writing one number of the schedule.
		let pick = move |label: &'static str,
		                 choices: Vec<(i32, String)>,
		                 read: fn(&JobSchedule) -> i32,
		                 write: fn(&mut JobSchedule, i32)| {
			view! {
				<label>
					{label}
					<select
						disabled=move || !editable()
						on:change=move |ev| {
							if let Ok(v) = event_target_value(&ev).parse::<i32>() {
								update_schedule(i, &|s| write(s, v));
							}
						}
					>
						{choices
							.into_iter()
							.map(|(v, text)| {
								view! {
									<option value=v.to_string() prop:selected=move || get(read) == v>
										{text}
									</option>
								}
							})
							.collect_view()}
					</select>
				</label>
			}
		};
		view! {
			<fieldset class="card job-editor">
				<legend>{move || job.with(|j| j.schedules.get(i).map(|s| s.name.clone()).unwrap_or_default())}</legend>
				<p class="hint">{move || job.with(|j| j.schedules.get(i).map(describe).unwrap_or_default())}</p>
				{move || {
					(get(|s| s.job_count) > 1)
						.then(|| {
							view! { <p class="warning">{t!("Other jobs run on this schedule too: changing it changes theirs.")}</p> }
						})
				}}
				<div class="form-grid">
					<label>
						{t!("Name")}
						<input
							disabled=move || !editable()
							prop:value=move || job.with(|j| j.schedules.get(i).map(|s| s.name.clone()).unwrap_or_default())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								update_schedule(i, &|s| s.name.clone_from(&v));
							}
						/>
					</label>
					<label>
						{t!("Runs")}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v: i32 = event_target_value(&ev).parse().unwrap_or(4);
								update_schedule(
									i,
									&|s| {
										s.freq_type = v;
										s.freq_interval = 1;
										s.freq_recurrence_factor = 1;
										s.freq_relative_interval = i32::from(v == 32);
									},
								);
							}
						>
							{[
								(1, t!("Once")),
								(4, t!("Daily")),
								(8, t!("Weekly")),
								(16, t!("Monthly")),
								(32, t!("Monthly, on a relative day")),
								(64, t!("When SQL Server Agent starts")),
								(128, t!("When the CPUs become idle")),
							]
								.into_iter()
								.map(|(v, label)| {
									view! {
										<option value=v.to_string() prop:selected=move || get(|s| s.freq_type) == v>
											{label}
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
							prop:checked=move || job.with(|j| j.schedules.get(i).is_some_and(|s| s.enabled))
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								update_schedule(i, &|s| s.enabled = on);
							}
						/>
						{t!("Enabled")}
					</label>
				</div>
				<Show when=move || get(|s| s.freq_type) == 4>
					<div class="form-grid">
						{number(t!("Every … days"), "1", |s| s.freq_interval, |s, v| s.freq_interval = v.max(1))}
					</div>
				</Show>
				<Show when=move || get(|s| s.freq_type) == 8>
					<div class="form-grid">
						{number(
							t!("Every … weeks"),
							"1",
							|s| s.freq_recurrence_factor,
							|s, v| s.freq_recurrence_factor = v.max(1),
						)}
					</div>
					<div class="checks role-checks">
						{(0..7)
							.map(|d| {
								let bit = 1 << d;
								view! {
									<label class="check">
										<input
											type="checkbox"
											disabled=move || !editable()
											prop:checked=move || get(|s| s.freq_interval) & bit != 0
											on:change=move |ev| {
												let on = event_target_checked(&ev);
												update_schedule(
													i,
													&|s| s.freq_interval = if on { s.freq_interval | bit } else { s.freq_interval & !bit },
												);
											}
										/>
										{day_names(bit).join("")}
									</label>
								}
							})
							.collect_view()}
					</div>
				</Show>
				<Show when=move || get(|s| s.freq_type) == 16>
					<div class="form-grid">
						{number(t!("Day of the month"), "1", |s| s.freq_interval, |s, v| s.freq_interval = v.clamp(1, 31))}
						{number(
							t!("Every … months"),
							"1",
							|s| s.freq_recurrence_factor,
							|s, v| s.freq_recurrence_factor = v.max(1),
						)}
					</div>
				</Show>
				<Show when=move || get(|s| s.freq_type) == 32>
					<div class="form-grid">
						{pick(
							t!("Week"),
							ORDINALS.iter().map(|n| (*n, ordinal(*n).to_owned())).collect(),
							|s| s.freq_relative_interval,
							|s, v| s.freq_relative_interval = v,
						)}
						{pick(
							t!("Day"),
							(1..=10).map(|n| (n, relative_day(n))).collect(),
							|s| s.freq_interval,
							|s, v| s.freq_interval = v,
						)}
						{number(
							t!("Every … months"),
							"1",
							|s| s.freq_recurrence_factor,
							|s, v| s.freq_recurrence_factor = v.max(1),
						)}
					</div>
				</Show>
				<Show when=move || matches!(get(|s| s.freq_type), 4 | 8 | 16 | 32)>
					<div class="form-grid">
						<label>
							{t!("How often in a day")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v: i32 = event_target_value(&ev).parse().unwrap_or(1);
									update_schedule(
										i,
										&|s| {
											s.freq_subday_type = v;
											s.freq_subday_interval = if v == 1 { 0 } else { s.freq_subday_interval.max(1) };
										},
									);
								}
							>
								{[
									(1, t!("Once")),
									(8, t!("Every … hours")),
									(4, t!("Every … minutes")),
									(2, t!("Every … seconds")),
								]
									.into_iter()
									.map(|(v, label)| {
										view! {
											<option value=v.to_string() prop:selected=move || get(|s| s.freq_subday_type) == v>
												{label}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
						<Show when=move || {
							get(|s| s.freq_subday_type) != 1
						}>{number(t!("Every"), "1", |s| s.freq_subday_interval, |s, v| s.freq_subday_interval = v.max(1))}</Show>
					</div>
				</Show>
				<Show when=move || !matches!(get(|s| s.freq_type), 64 | 128)>
					<div class="form-grid">
						<label>
							{t!("Starts on")}
							<input
								type="date"
								disabled=move || !editable()
								prop:value=move || date_field(get(|s| s.active_start_date))
								on:input=move |ev| {
									let v = date_number(&event_target_value(&ev), 0);
									update_schedule(i, &|s| s.active_start_date = v);
								}
							/>
						</label>
						<label>
							{t!("At (or from)")}
							<input
								type="time"
								step="1"
								disabled=move || !editable()
								prop:value=move || time_field(get(|s| s.active_start_time))
								on:input=move |ev| {
									if let Some(v) = time_number(&event_target_value(&ev)) {
										update_schedule(i, &|s| s.active_start_time = v);
									}
								}
							/>
						</label>
						<label>
							{t!("Until (in a day)")}
							<input
								type="time"
								step="1"
								disabled=move || !editable()
								prop:value=move || time_field(get(|s| s.active_end_time))
								on:input=move |ev| {
									if let Some(v) = time_number(&event_target_value(&ev)) {
										update_schedule(i, &|s| s.active_end_time = v);
									}
								}
							/>
						</label>
						<label>
							{t!("Ends on (empty: never)")}
							<input
								type="date"
								disabled=move || !editable()
								prop:value=move || date_field(get(|s| s.active_end_date))
								on:input=move |ev| {
									let v = date_number(&event_target_value(&ev), 99_991_231);
									update_schedule(i, &|s| s.active_end_date = v);
								}
							/>
						</label>
					</div>
				</Show>
				<button
					class="ghost"
					on:click=move |_| {
						editing_schedule.set(None);
						focus_later(".job-new-schedule");
					}
				>
					{t!("Close")}
				</button>
			</fieldset>
		}
	};

	let body = move |f: JobForm| {
		let multi = f.job.as_ref().is_some_and(|j| j.multi_server);
		let page_shown = !f.managed_instance || f.job.as_ref().is_some_and(|j| j.notify.page_operator.is_some());
		let operators = StoredValue::new(f.operators.clone());
		let f2 = StoredValue::new(f.clone());
		let notify = move |label: &'static str,
		                   level: fn(&JobDefinition) -> i32,
		                   set_level: fn(&mut JobDefinition, i32),
		                   operator: Option<OperatorField>| {
			view! {
				<div class="form-grid">
					<label>
						{label}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v: i32 = event_target_value(&ev).parse().unwrap_or(0);
								job.update(|j| set_level(j, v));
							}
						>
							{(0..4)
								.map(|v| {
									view! {
										<option value=v.to_string() prop:selected=move || job.with(level) == v>
											{level_text(v)}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					{operator
						.map(|(get, set)| {
							view! {
								<label>
									{t!("Operator")}
									<select
										disabled=move || !editable()
										on:change=move |ev| {
											let v = event_target_value(&ev);
											job.update(|j| set(j, (!v.is_empty()).then(|| v.clone())));
										}
									>
										<option value="" prop:selected=move || job.with(get).is_none()>
											{t!("(none)")}
										</option>
										{operators
											.with_value(|all| {
												all
													.iter()
													.map(|o| {
														let me = o.clone();
														view! {
															<option value=o.clone() prop:selected=move || job.with(get).as_deref() == Some(&me)>
																{o.clone()}
															</option>
														}
													})
													.collect_view()
											})}
									</select>
								</label>
							}
						})}
				</div>
			}
		};
		view! {
			{multi.then(|| view! { <p class="warning">{t!("A multiserver job is changed on its master server.")}</p> })}
			{(f.job.is_some() && !f.sysadmin && !f.owned)
				.then(|| view! { <p class="warning">{t!("Only sysadmin changes a job someone else owns.")}</p> })}
			{f
				.running
				.then(|| {
					view! {
						<p class="warning">{t!("The job is running: changing its steps now can mix up this run's history.")}</p>
					}
				})}
			{general(&f)}
			<fieldset class="card">
				<legend>{t!("Steps")}</legend>
				<Show when=move || job.with(|j| j.steps.is_empty())>
					<p class="empty">{t!("No steps yet.")}</p>
				</Show>
				<ol class="paths">
					<For each=move || 0..job.with(|j| j.steps.len()) key=|i| *i let(i)>
						<li>
							<span>
								{move || {
									job
										.with(|j| {
											j.steps
												.get(i)
												.map(|s| {
													format!(
														"{} · {} · {} / {}",
														s.name,
														s.subsystem,
														action_text(s.on_success_action),
														action_text(s.on_fail_action),
													)
												})
												.unwrap_or_default()
										})
								}}
							</span>
							<Show when=editable>
								<button
									class="ghost"
									aria-label=t!("Edit step {0}", 0 = i + 1)
									aria-expanded=move || (editing_step.get() == Some(i)).to_string()
									on:click=move |_| {
										editing_step.set(Some(i));
										focus_later(".job-editor input");
									}
								>
									{t!("Edit")}
								</button>
								<button
									class="ghost"
									data-move=format!("up-{i}")
									aria-label=t!("Move step {0} up", 0 = i + 1)
									disabled=i == 0
									on:click=move |_| {
										reorder(i, -1);
										focus_after_move(i.saturating_sub(1), "up");
									}
								>
									"↑"
								</button>
								<button
									class="ghost"
									data-move=format!("down-{i}")
									aria-label=t!("Move step {0} down", 0 = i + 1)
									disabled=move || { i + 1 >= job.with(|j| j.steps.len()) }
									on:click=move |_| {
										reorder(i, 1);
										focus_after_move(i + 1, "down");
									}
								>
									"↓"
								</button>
								<button
									class="ghost"
									aria-label=t!("Delete step {0}", 0 = i + 1)
									on:click=move |_| {
										reorder(i, 0);
										focus_later(".job-new-step");
									}
								>
									{t!("Delete")}
								</button>
							</Show>
						</li>
					</For>
				</ol>
				<Show when=editable>
					<div class="inline-fields">
						<button
							class="ghost job-new-step"
							on:click=move |_| {
								job
									.update(|j| {
										let id = i32::try_from(j.steps.len()).unwrap_or(0) + 1;
										let step = new_step(id, true, &j.steps);
										if let Some(last) = j.steps.last_mut() && last.on_success_action == 1 {
											last.on_success_action = 3;
										}
										j.steps.push(step);
										if j.start_step_id == 0 {
											j.start_step_id = 1;
										}
									});
								editing_step.set(Some(job.with_untracked(|j| j.steps.len() - 1)));
								focus_later(".job-editor input");
							}
						>
							{icon("plus")}
							{t!("New step")}
						</button>
						<label>
							{t!("Starts with")}
							<select
								disabled=move || !editable()
								on:change=move |ev| {
									let v = event_target_value(&ev).parse().unwrap_or(1);
									job.update(|j| j.start_step_id = v);
								}
							>
								{move || {
									job
										.with(|j| {
											j.steps
												.iter()
												.map(|s| {
													let id = s.id;
													view! {
														<option value=id.to_string() prop:selected=move || job.with(|j| j.start_step_id == id)>
															{format!("{id}: {}", s.name)}
														</option>
													}
												})
												.collect_view()
										})
								}}
							</select>
						</label>
					</div>
				</Show>
				{move || editing_step.get().map(|i| f2.with_value(|f| step_editor(i, f)))}
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Schedules")}</legend>
				<Show when=move || job.with(|j| j.schedules.is_empty())>
					<p class="empty">{t!("It runs only when started.")}</p>
				</Show>
				<ul class="paths">
					<For each=move || 0..job.with(|j| j.schedules.len()) key=|i| *i let(i)>
						<li>
							<span>
								{move || {
									job
										.with(|j| j.schedules.get(i).map(|s| format!("{} — {}", s.name, describe(s))).unwrap_or_default())
								}}
							</span>
							<Show when=editable>
								<button
									class="ghost"
									aria-label=move || {
										t!(
											"Edit schedule {0}", 0 = job.with(|j| j.schedules.get(i).map(|s| s.name.clone()).unwrap_or_default())
										)
									}
									aria-expanded=move || (editing_schedule.get() == Some(i)).to_string()
									on:click=move |_| {
										editing_schedule.set(Some(i));
										focus_later(".job-editor input");
									}
								>
									{t!("Edit")}
								</button>
								<button
									class="ghost"
									aria-label=move || {
										t!(
											"Remove schedule {0}", 0 = job.with(|j| j.schedules.get(i).map(|s| s.name.clone()).unwrap_or_default())
										)
									}
									on:click=move |_| {
										job
											.update(|j| {
												if i < j.schedules.len() {
													j.schedules.remove(i);
												}
											});
										editing_schedule.set(None);
										focus_later(".job-new-schedule");
									}
								>
									{t!("Remove")}
								</button>
							</Show>
						</li>
					</For>
				</ul>
				<Show when=editable>
					<button
						class="ghost job-new-schedule"
						on:click=move |_| {
							job.update(|j| j.schedules.push(new_schedule()));
							editing_schedule.set(Some(job.with_untracked(|j| j.schedules.len() - 1)));
							focus_later(".job-editor input");
						}
					>
						{icon("plus")}
						{t!("New schedule")}
					</button>
				</Show>
				{move || editing_schedule.get().map(schedule_editor)}
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Notifications")}</legend>
				{notify(
					t!("E-mail"),
					|j| j.notify.email,
					|j, v| j.notify.email = v,
					Some((|j| j.notify.email_operator.clone(), |j, v| j.notify.email_operator = v)),
				)}
				{page_shown
					.then(|| notify(
						t!("Page"),
						|j| j.notify.page,
						|j, v| j.notify.page = v,
						Some((|j| j.notify.page_operator.clone(), |j, v| j.notify.page_operator = v)),
					))}
				{(!f.linux && !f.managed_instance)
					.then(|| notify(
						t!("Write to the Windows event log"),
						|j| j.notify.eventlog,
						|j, v| j.notify.eventlog = v,
						None,
					))}
				{notify(t!("Delete the job"), |j| j.delete_level, |j, v| j.delete_level = v, None)}
			</fieldset>
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page job-page"
			role="form"
			aria-label=move || job_title(before().map(|j| j.name).as_deref())
		>
			<header class="page-head">
				<h2>{move || job_title(before().map(|j| j.name).as_deref())}</h2>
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
				<button class="flat" disabled=move || !matches!(script(), Ok(Some(_))) on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing jobs needs an operator.")}</p> }.into_any());
						}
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
						if !problems.is_empty() {
							return Some(
								view! {
									<ul class="problems">
										{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
									</ul>
								}
									.into_any(),
							);
						}
						if let Err(e) = script() {
							return Some(
								view! {
									<p class="auth-error" role="alert">
										{e}
									</p>
								}
									.into_any(),
							);
						}
						let lost = job
							.with(|j| if j.steps.is_empty() { Vec::new() } else { unreachable(&j.steps, j.start_step_id) });
						(!lost.is_empty())
							.then(|| {
								view! { <p class="warning">{t!("Nothing leads to these steps: {0}.", 0 = lost.join(", "))}</p> }
									.into_any()
							})
					}}
				</div>
				<Show when=editable>
					<button
						class="primary"
						disabled=move || !matches!(script(), Ok(Some(_))) || sent.get()
						on:click=move |_| to_window(true)
					>
						{t!("Apply")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
