//! Job Activity Monitor (SQL Server Agent): every job with what it is doing now, how it last ended and when it runs
//! next, refreshed while the tab is in front; start, stop, enable or disable a job and read its history.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::agent::{Job, JobAction, JobRun};
use ssmw_protocol::{AgentCall, ConnectionId, Reply};
use ssmw_ui_kit::{HeadColumn, KeyedRows, Sort, SortHead, SortKey, icon, sort_rows};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// `1 h 02 min`, `3 min 20 s`, `12 s`.
fn duration(seconds: i64) -> String {
	match seconds {
		..60 => t!("{seconds} s", seconds = seconds),
		60..3600 => t!(
			"{0} min {1} s",
			0 = seconds / 60,
			1 = format_args!("{:02}", seconds % 60)
		),
		_ => t!(
			"{0} h {1} min",
			0 = seconds / 3600,
			1 = format_args!("{:02}", seconds % 3600 / 60)
		),
	}
}

fn outcome_class(outcome: &str) -> &'static str {
	match outcome {
		"Failed" => "failed",
		"Canceled" | "Retry" | "Unknown" => "warning",
		_ => "",
	}
}

/// Start / stop / enable / disable as msdb calls (the first one active, the others commented out).
fn job_script(job: &Job) -> String {
	// The id is a GUID (checked server-side too); the name only goes into a comment, without line breaks.
	let id = &job.id;
	let name = ssmw_tsql::comment_text(&job.name);
	format!(
		"-- Job \"{name}\"\nEXEC msdb.dbo.sp_start_job @job_id = '{id}';\n-- EXEC msdb.dbo.sp_stop_job @job_id = '{id}';\n\
		 -- EXEC msdb.dbo.sp_update_job @job_id = '{id}', @enabled = {};\n",
		u8::from(!job.enabled)
	)
}

fn matches(job: &Job, filter: &str) -> bool {
	filter.is_empty()
		|| [&job.name, &job.category, &job.owner]
			.iter()
			.any(|f| f.to_lowercase().contains(filter))
}

/// The Jobs table's columns, in order.
const JOB_COLUMNS: [HeadColumn; 9] = [
	HeadColumn::text(n!("Name")),
	HeadColumn::text(n!("Enabled")),
	HeadColumn::text(n!("Status")),
	HeadColumn::text(n!("Last outcome")),
	HeadColumn::text(n!("Last run")),
	HeadColumn::number(n!("Duration")),
	HeadColumn::text(n!("Next run")),
	HeadColumn::text(n!("Category")),
	HeadColumn::text(n!("Owner")),
];

/// A job's history, in order.
const RUN_COLUMNS: [HeadColumn; 5] = [
	HeadColumn::text(n!("Run")),
	HeadColumn::number(n!("Step")),
	HeadColumn::text(n!("Outcome")),
	HeadColumn::number(n!("Duration")),
	HeadColumn::text(n!("Message")),
];

fn run_sort_key(run: &JobRun, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&run.run),
		1 => SortKey::wide(run.step_id.into()),
		2 => SortKey::text(&run.outcome),
		3 => SortKey::wide(run.duration_s),
		_ => SortKey::text(&run.message),
	}
}

/// What a job sorts as in a column of [`JOB_COLUMNS`] (times are `yyyy-mm-dd hh:mm:ss` text, which sorts as time).
fn job_sort_key(job: &Job, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&job.name),
		1 => SortKey::text(if job.enabled { "yes" } else { "no" }),
		2 => SortKey::text(&job.status),
		3 => SortKey::text(job.last_outcome.as_deref().unwrap_or_default()),
		4 => SortKey::text(job.last_run.as_deref().unwrap_or_default()),
		5 => job.last_duration_s.map_or(SortKey::Missing, SortKey::wide),
		6 => SortKey::text(job.next_run.as_deref().unwrap_or_default()),
		7 => SortKey::text(&job.category),
		_ => SortKey::text(&job.owner),
	}
}

#[component]
pub(crate) fn JobActivityMonitor(doc: u32, connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = ssmw_ui_kit::use_confirm();
	let jobs = RwSignal::new(None::<Result<Vec<Job>, String>>);
	let filter = RwSignal::new(String::new());
	let selected = RwSignal::new(None::<String>);
	let history = RwSignal::new(None::<Result<Vec<JobRun>, String>>);
	let message = RwSignal::new(None::<String>);
	let agent_running = RwSignal::new(None::<bool>);
	Effect::new(move |_| {
		if message.with(Option::is_some)
			&& let Ok(handle) = set_timeout_with_handle(
				move || {
					let _ = message.try_set(None);
				},
				std::time::Duration::from_secs(8),
			) {
			on_cleanup(move || handle.clear());
		}
	});
	let busy = RwSignal::new(false);

	let refresh = move || {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		spawn_local(async move {
			if let Ok(Reply::AgentRunning(running)) = api.call(AgentCall::Status { connection }).await {
				let _ = agent_running.try_set(running);
			}
			let result = match api.call(AgentCall::Jobs { connection }).await {
				Ok(Reply::Jobs(list)) => Ok(list),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = jobs.try_set(Some(result));
			let _ = busy.try_set(false);
		});
	};
	let load_history = move |job_id: String| {
		history.set(None);
		spawn_local(async move {
			let result = match api.call(AgentCall::JobHistory { connection, job_id }).await {
				Ok(Reply::JobHistory(runs)) => Ok(runs),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = history.try_set(Some(result));
		});
	};
	refresh();
	// F5, and coming back to this tab, refresh at once.
	Effect::new(move |seen: Option<(u32, bool)>| {
		let now = (docs.refresh.get(), docs.active.get() == doc);
		if let Some((n, was_active)) = seen
			&& now.1
			&& (now.0 != n || !was_active)
		{
			refresh();
		}
		now
	});
	if let Ok(handle) = set_interval_with_handle(
		move || {
			if docs.active.get_untracked() == doc {
				refresh();
			}
		},
		std::time::Duration::from_secs(10),
	) {
		on_cleanup(move || handle.clear());
	}

	let current = move || {
		let id = selected.get()?;
		jobs.with(|j| {
			j.as_ref()
				.and_then(|r| r.as_ref().ok())
				.and_then(|list| list.iter().find(|job| job.id == id).cloned())
		})
	};
	let run_sort = RwSignal::new(None::<Sort>);
	// Start at Step: the job's steps once asked for, and the one picked.
	let steps = RwSignal::new(None::<(String, Vec<(i32, String)>)>);
	let step_pick = RwSignal::new(String::new());
	// Another job chosen: the picker goes.
	Effect::new(move |_| {
		selected.track();
		steps.set(None);
	});
	let can_open =
		use_context::<ssmw_domain::identity::Role>().is_some_and(|r| r.allows(ssmw_domain::identity::Permission::Operate));
	let focus = |selector: &'static str| {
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
	};
	let pick_step = move |job: Job| {
		let id = job.id.clone();
		spawn_local(async move {
			match api
				.call(AgentCall::JobSteps {
					connection,
					job_id: id.clone(),
				})
				.await
			{
				Ok(Reply::JobSteps(list)) => {
					let _ = step_pick.try_set(list.first().map(|(_, n)| n.clone()).unwrap_or_default());
					let _ = steps.try_set(Some((id, list)));
					focus(".job-step-pick");
				}
				Ok(_) => {}
				Err(e) => {
					let _ = message.try_set(Some(e.message));
				}
			}
		});
	};
	let start_at = move |job: Job, step: String| {
		let what = t!(
			"Start job \"{0}\" at step \"{1}\"?",
			0 = job.name.clone(),
			1 = step.clone()
		);
		crate::workspace::confirm_change(confirm, open, connection, &what, t!("Start job"), false, move || {
			spawn_local(async move {
				let call = AgentCall::ControlJob {
					connection,
					job_id: job.id.clone(),
					action: JobAction::Start,
					step: Some(step.clone()),
				};
				let text = match api.call(call).await {
					Ok(_) => t!("Job \"{0}\" started at step \"{1}\".", 0 = job.name, 1 = step),
					Err(e) => e.message,
				};
				let _ = message.try_set(Some(text));
				let _ = steps.try_set(None);
				focus(".job-start-at");
				refresh();
			});
		});
	};
	let act = move |job: Job, action: JobAction| {
		let question = match action {
			JobAction::Stop => Some(t!("Stop job \"{0}\"? The step running now is cancelled.", 0 = job.name)),
			JobAction::Disable => Some(t!("Disable job \"{0}\"? Its schedules stop starting it.", 0 = job.name)),
			JobAction::Start | JobAction::Enable => None,
		};
		let (what, always) = match question {
			Some(q) => (q, true),
			None => (
				t!(
					"{0} job \"{1}\"?",
					0 = if action == JobAction::Start {
						t!("Start")
					} else {
						t!("Enable")
					},
					1 = job.name
				),
				false,
			),
		};
		let button = match action {
			JobAction::Start => t!("Start job"),
			JobAction::Stop => t!("Stop job"),
			JobAction::Enable => t!("Enable job"),
			JobAction::Disable => t!("Disable job"),
		};
		crate::workspace::confirm_change(confirm, open, connection, &what, button, always, move || {
			spawn_local(async move {
				let call = AgentCall::ControlJob {
					connection,
					job_id: job.id.clone(),
					action,
					step: None,
				};
				let text = match api.call(call).await {
					Ok(_) => match action {
						JobAction::Start => t!("Job \"{0}\" started.", 0 = job.name),
						JobAction::Stop => t!("Job \"{0}\" is stopping.", 0 = job.name),
						JobAction::Enable => t!("Job \"{0}\" enabled.", 0 = job.name),
						JobAction::Disable => t!("Job \"{0}\" disabled.", 0 = job.name),
					},
					Err(e) => e.message,
				};
				let _ = message.try_set(Some(text));
				refresh();
			});
		});
	};

	let sort = RwSignal::new(None::<Sort>);
	let rows = move || {
		let Some(Ok(list)) = jobs.get() else {
			return Vec::new();
		};
		let filter = filter.get().trim().to_lowercase();
		let mut list = list.into_iter().filter(|j| matches(j, &filter)).collect::<Vec<_>>();
		sort_rows(&mut list, sort.get(), job_sort_key);
		list
	};

	let job_row = move |job: Memo<Job>| {
		let id = StoredValue::new(job.with_untracked(|j| j.id.clone()));
		let choose = move || {
			selected.set(Some(id.get_value()));
			load_history(id.get_value());
		};
		view! {
			<tr
				class:selected=move || selected.with(|s| s.as_deref() == Some(id.get_value().as_str()))
				class:dimmed=move || job.with(|j| !j.enabled)
				tabindex="0"
				on:click=move |_| choose()
				on:keydown=move |ev| {
					if ev.key() == "Enter" || ev.key() == " " {
						ev.prevent_default();
						choose();
					}
				}
			>
				{move || job.with(job_cells)}
			</tr>
		}
	};

	view! {
		<div class="page-form activity-monitor" role="region" aria-label=t!("Job Activity Monitor")>
			<header class="page-head">
				<h2>{t!("Job Activity Monitor")}</h2>
				<p class="hint">{t!("SQL Server Agent jobs; refreshed every 10 s. Times are the server's.")}</p>
			</header>
			<div class="toolbar">
				<input
					type="search"
					placeholder=t!("Filter by name, category or owner")
					aria-label=t!("Filter jobs")
					prop:value=move || filter.get()
					on:input=move |ev| filter.set(event_target_value(&ev))
				/>
				<button class="ghost" on:click=move |_| refresh() disabled=move || busy.get()>
					{icon("refresh-cw")}
					{t!("Refresh now")}
				</button>
			</div>
			<Show when=move || agent_running.get() == Some(false)>
				<p class="auth-error" role="alert">
					{t!("SQL Server Agent isn't running on this server: no job runs until it is started.")}
				</p>
			</Show>
			// Always present, so screen readers announce what is put into it; it clears itself.
			<p class="hint status-line" role="status">
				{move || message.get()}
			</p>
			{move || match jobs.get() {
				None => Some(view! { <p class="empty">{t!("Loading…")}</p> }.into_any()),
				Some(Err(e)) => {
					Some(
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any(),
					)
				}
				Some(Ok(list)) if list.is_empty() => {
					Some(
						view! {
							<p class="empty">
								{t!("No jobs — or none this login may see (the msdb SQLAgent roles grant access).")}
							</p>
						}
							.into_any(),
					)
				}
				Some(Ok(_)) => None,
			}}
			<div class="table-scroll">
				<table class="details-table" aria-label=t!("Jobs")>
					<thead>
						<SortHead columns=JOB_COLUMNS.to_vec() sort=sort />
					</thead>
					<tbody>
						<KeyedRows rows=Signal::derive(rows) key=|j: &Job| j.id.clone() row=job_row />
					</tbody>
				</table>
			</div>
			{move || {
				let job = current()?;
				let (start, stop, toggle, script_job) = (job.clone(), job.clone(), job.clone(), job.clone());
				let (at, at_go, props) = (job.clone(), job.clone(), job.clone());
				let picking = steps.with(|s| s.as_ref().is_some_and(|(id, _)| *id == job.id));
				let step_names = steps.with(|s| s.as_ref().map(|(_, l)| l.clone()).unwrap_or_default());
				let no_steps = step_names.is_empty();
				let enabled = job.enabled;
				Some(
					view! {
						<fieldset class="card">
							<legend>{t!("Job \"{0}\"", 0 = job.name)}</legend>
							<div class="toolbar">
								<span class="hint">{job.description.clone()}</span>
								<button class="primary" disabled=job.running on:click=move |_| act(start.clone(), JobAction::Start)>
									{t!("Start Job")}
								</button>
								<button class="ghost job-start-at" disabled=job.running on:click=move |_| pick_step(at.clone())>
									{t!("Start at Step…")}
								</button>
								<button class="ghost" disabled=!job.running on:click=move |_| act(stop.clone(), JobAction::Stop)>
									{t!("Stop Job")}
								</button>
								{can_open
									.then(|| {
										view! {
											<button
												class="ghost"
												on:click=move |_| docs.open_job(connection, Some(props.id.clone()), Some(props.name.clone()))
											>
												{t!("Properties")}
											</button>
										}
									})}
								<button
									class="ghost"
									on:click=move |_| {
										act(toggle.clone(), if enabled { JobAction::Disable } else { JobAction::Enable });
									}
								>
									{if enabled { t!("Disable") } else { t!("Enable") }}
								</button>
								<button
									class="ghost"
									title=t!("The msdb calls in a query window, to run yourself")
									on:click=move |_| {
										crate::workspace::open_script(
											open,
											docs,
											connection,
											Some("msdb".to_owned()),
											job_script(&script_job),
										);
									}
								>
									{t!("Script")}
								</button>
							</div>
							{picking
								.then(|| {
									view! {
										<div class="inline-fields">
											<label>
												{t!("Start at step")}
												<select
													class="job-step-pick"
													on:change=move |ev| {
														step_pick.set(event_target_value(&ev));
													}
												>
													{step_names
														.into_iter()
														.map(|(id, name)| {
															let me = name.clone();
															let label = format!("{id}: {name}");
															view! {
																<option value=name prop:selected=move || step_pick.with(|p| *p == me)>
																	{label}
																</option>
															}
														})
														.collect_view()}
												</select>
											</label>
											<button
												class="primary"
												disabled=no_steps
												on:click=move |_| start_at(at_go.clone(), step_pick.get_untracked())
											>
												{t!("Start")}
											</button>
											{no_steps.then(|| view! { <span class="hint">{t!("No steps yet.")}</span> })}
											<button
												class="ghost"
												on:click=move |_| {
													steps.set(None);
													focus(".job-start-at");
												}
											>
												{t!("Cancel")}
											</button>
										</div>
									}
								})}
							<h3 class="hint">{t!("History")}</h3>
							{move || match history.get() {
								None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
								Some(Err(e)) => {
									view! {
										<p class="auth-error" role="alert">
											{e}
										</p>
									}
										.into_any()
								}
								Some(Ok(runs)) if runs.is_empty() => {
									view! { <p class="empty">{t!("It has not run (or its history was cleaned up).")}</p> }.into_any()
								}
								Some(Ok(mut runs)) => {
									sort_rows(&mut runs, run_sort.get(), run_sort_key);
									view! {
										<div class="table-scroll">
											<table class="details-table job-history" aria-label=t!("Job history")>
												<thead>
													<SortHead columns=RUN_COLUMNS.to_vec() sort=run_sort />
												</thead>
												<tbody>
													{runs
														.into_iter()
														.map(|r| {
															let step = if r.step_id == 0 {
																t!("(Job outcome)").to_owned()
															} else {
																format!("{}: {}", r.step_id, r.step_name)
															};
															view! {
																<tr class:step=r.step_id != 0>
																	<td>{r.run}</td>
																	<td>{step}</td>
																	<td class=outcome_class(&r.outcome)>{r.outcome.clone()}</td>
																	<td class="num">{duration(r.duration_s)}</td>
																	<td class="message">{r.message}</td>
																</tr>
															}
														})
														.collect_view()}
												</tbody>
											</table>
										</div>
									}
										.into_any()
								}
							}}
						</fieldset>
					},
				)
			}}
		</div>
	}
}

fn job_cells(job: &Job) -> impl IntoView + use<> {
	let status = match &job.current_step {
		Some((step, name)) => t!("{0} (step {step}: {name})", 0 = job.status, step = step, name = name),
		None => job.status.clone(),
	};
	let outcome = job.last_outcome.clone().unwrap_or_default();
	view! {
		<td>{job.name.clone()}</td>
		<td>{if job.enabled { t!("Yes") } else { t!("No") }}</td>
		<td>{status}</td>
		<td class=outcome_class(&outcome)>{outcome.clone()}</td>
		<td>{job.last_run.clone()}</td>
		<td class="num">{job.last_duration_s.map(duration)}</td>
		<td>{job.next_run.clone()}</td>
		<td>{job.category.clone()}</td>
		<td>{job.owner.clone()}</td>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn durations_and_outcomes() {
		assert_eq!(duration(12), "12 s");
		assert_eq!(duration(200), "3 min 20 s");
		assert_eq!(duration(3720), "1 h 02 min");
		assert_eq!(outcome_class("Failed"), "failed");
		assert_eq!(outcome_class("Succeeded"), "");
		let job = Job {
			id: "6f9619ff-8b86-d011-b42d-00c04fc964ff".into(),
			name: "Nightly\n-- x".into(),
			enabled: true,
			category: String::new(),
			owner: "sa".into(),
			description: String::new(),
			running: false,
			status: "Idle".into(),
			current_step: None,
			last_outcome: None,
			last_run: None,
			last_duration_s: None,
			next_run: None,
		};
		let script = job_script(&job);
		assert!(
			script.starts_with("-- Job \"Nightly -- x\"\nEXEC msdb.dbo.sp_start_job @job_id = '6f9619ff"),
			"{script}"
		);
		assert!(script.contains("@enabled = 0;"));
	}
}
