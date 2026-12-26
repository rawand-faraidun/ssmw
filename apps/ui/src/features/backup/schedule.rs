//! "Schedule as a SQL Server Agent job" card, shared by the Back Up dialogs: how often, from when, into which
//! folder; Script job / Create job (runs the script in a query window). Express has no Agent, so it only explains.

use leptos::prelude::*;
use ssmw_domain::backup::{BackupPlan, BackupSchedule, Recurrence};
use ssmw_domain::server::Engine;
use ssmw_protocol::ConnectionId;
use ssmw_ui_kit::{known, tr};

use leptos::task::spawn_local;
use ssmw_protocol::{AgentCall, Reply};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

const DAYS: [&str; 7] = [
	n!("Sun"),
	n!("Mon"),
	n!("Tue"),
	n!("Wed"),
	n!("Thu"),
	n!("Fri"),
	n!("Sat"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Every {
	Day,
	Week,
	Hours,
	Minutes,
}

/// The folder of a backup file (`/b/x.bak` → `/b`, `D:\b\x.bak` → `D:\b`); a path without a file stays as is.
pub(crate) fn folder_of(path: &str) -> String {
	let has_file = path.rsplit(['/', '\\']).next().is_some_and(|last| last.contains('.'));
	match path.rfind(['/', '\\']) {
		Some(i) if has_file => path[..i].to_owned(),
		_ => path.to_owned(),
	}
}

#[component]
pub(crate) fn ScheduleCard(
	connection: ConnectionId,
	/// What each run backs up.
	#[prop(into)]
	plans: Signal<Vec<BackupPlan>>,
	/// Where the files go (folder or URL container).
	#[prop(into)]
	folder: Signal<String>,
	#[prop(into)] default_name: String,
) -> impl IntoView {
	let docs = use_documents();
	let open = use_open_servers();
	let (express, engine) = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((false, Engine::SqlServer), |s| {
				(s.info.edition.contains("Express"), s.info.engine)
			})
	});
	// Whether Agent runs, asked when the card is opened (`None`: not known).
	let api = use_link();
	let agent_running = RwSignal::new(None::<bool>);
	let asked = StoredValue::new(false);
	let ask_agent = move || {
		if express || asked.get_value() {
			return;
		}
		asked.set_value(true);
		spawn_local(async move {
			if let Ok(Reply::AgentRunning(running)) = api.call(AgentCall::Status { connection }).await {
				let _ = agent_running.try_set(running);
			}
		});
	};
	let job_name = RwSignal::new(default_name);
	let every = RwSignal::new(Every::Day);
	let days = RwSignal::new(0b000_0001_u8);
	let interval = RwSignal::new(15_u16);
	let start = RwSignal::new("01:00".to_owned());
	// Deleting old files: off, or after so many days.
	let cleanup = RwSignal::new(false);
	let keep_days = RwSignal::new(14_u16);
	let to_cloud = move || folder.with(|f| f.contains("://"));

	let schedule = move || {
		let (h, m) = start
			.get()
			.split_once(':')
			.and_then(|(h, m)| Some((h.parse().ok()?, m.parse().ok()?)))
			.unwrap_or((99, 99));
		let recurrence = match every.get() {
			Every::Day => Recurrence::Daily,
			Every::Week => Recurrence::Weekly { days: days.get() },
			Every::Hours => Recurrence::EveryHours(u8::try_from(interval.get()).unwrap_or(0)),
			Every::Minutes => Recurrence::EveryMinutes(interval.get()),
		};
		BackupSchedule {
			job_name: job_name.get(),
			folder: folder.get(),
			recurrence,
			start: (h, m),
			keep_days: cleanup.get().then(|| keep_days.get()),
		}
	};
	let script = move || ssmw_scripting::job::backup_job_script(&plans.get(), &schedule(), engine);
	let problems = move || match script() {
		Ok(_) => Vec::new(),
		Err(ssmw_scripting::backup::BackupError::Invalid(p)) => p,
		Err(e) => vec![e.to_string()],
	};
	let finish = move |run: bool| {
		let Ok(text) = script() else {
			return;
		};
		let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
		else {
			return;
		};
		let msdb = Some("msdb".to_owned());
		if run {
			docs.open_query_and_run(connection, server, msdb, text);
		} else {
			docs.open_query(connection, server, msdb, Some(text));
		}
	};

	view! {
		<details class="card schedule-card" on:toggle=move |_| ask_agent()>
			<summary>{t!("Schedule as a SQL Server Agent job")}</summary>
			<Show
				when=move || !express
				fallback=|| {
					view! {
						<p class="hint">
							{t!(
								"SQL Server Express has no SQL Server Agent. Script the backup and run it with sqlcmd from the operating system's scheduler instead."
							)}
						</p>
					}
				}
			>
				<Show when=move || agent_running.get() == Some(false)>
					<p class="auth-error" role="alert">
						{t!(
							"SQL Server Agent isn't running on this server: the job can be created, but it runs only once Agent is started (and set to start automatically)."
						)}
					</p>
				</Show>
				<div class="form-grid">
					<label>
						{t!("Job name")}
						<input prop:value=move || job_name.get() on:input=move |ev| job_name.set(event_target_value(&ev)) />
					</label>
					<label>
						{t!("Runs")}
						<select
							aria-label=t!("Runs")
							on:change=move |ev| {
								every
									.set(
										match event_target_value(&ev).as_str() {
											"week" => Every::Week,
											"hours" => Every::Hours,
											"minutes" => Every::Minutes,
											_ => Every::Day,
										},
									);
							}
						>
							<option value="day">{t!("Every day")}</option>
							<option value="week">{t!("Every week on…")}</option>
							<option value="hours">{t!("Every few hours")}</option>
							<option value="minutes">{t!("Every few minutes")}</option>
						</select>
					</label>
					<label>
						{move || if matches!(every.get(), Every::Day | Every::Week) { t!("At") } else { t!("Starting at") }}
						<input
							type="time"
							aria-label=t!("Start time")
							prop:value=move || start.get()
							on:input=move |ev| start.set(event_target_value(&ev))
						/>
					</label>
					<Show when=move || matches!(every.get(), Every::Hours | Every::Minutes)>
						<label>
							{move || if every.get() == Every::Hours { t!("Every (hours)") } else { t!("Every (minutes)") }}
							<input
								type="number"
								min="1"
								aria-label=t!("Interval")
								prop:value=move || interval.get().to_string()
								on:input=move |ev| interval.set(event_target_value(&ev).parse().unwrap_or(0))
							/>
						</label>
					</Show>
				</div>
				<Show when=move || every.get() == Every::Week>
					<div class="options-checks days">
						{DAYS
							.iter()
							.enumerate()
							.map(|(i, d)| {
								let bit = 1_u8 << i;
								view! {
									<label class="check">
										<input
											type="checkbox"
											prop:checked=move || days.get() & bit != 0
											on:change=move |ev| {
												let on = event_target_checked(&ev);
												days.update(|v| if on { *v |= bit } else { *v &= !bit });
											}
										/>
										{tr(d)}
									</label>
								}
							})
							.collect_view()}
					</div>
				</Show>
				<div class="inline-fields">
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || cleanup.get()
							on:change=move |ev| cleanup.set(event_target_checked(&ev))
						/>
						{t!("Delete old backup files, keeping enough to restore to any moment of the last")}
					</label>
					<input
						type="number"
						min="1"
						max="3650"
						class="days-input"
						aria-label=t!("Days to keep")
						disabled=move || !cleanup.get()
						prop:value=move || keep_days.get().to_string()
						on:input=move |ev| keep_days.set(event_target_value(&ev).parse().unwrap_or(0))
					/>
					<span>{t!("days")}</span>
				</div>
				<Show when=move || cleanup.get() && !to_cloud()>
					<p class="hint">
						{t!(
							"Only this job's own files are deleted (its names carry a tag of the job), after a backup that succeeded. What stays: the newest full backup from before then whose files are all still there, and everything after it. It goes by the backup history in msdb; with no such full backup there nothing is deleted. The job must be owned by a sysadmin."
						)}
					</p>
				</Show>
				<p class="hint">
					{move || {
						t!(
							"Each run writes a new <database>_<TYPE>_<job tag>_<date>_<time> file (UTC) in {0}. SQL Server Agent must be running.", 0 = folder.get()
						)
					}}
				</p>
				<ul class="problems">
					{move || problems().into_iter().map(|p| view! { <li class="auth-error">{known(&p)}</li> }).collect_view()}
				</ul>
				<div class="inline-fields">
					<button disabled=move || !problems().is_empty() on:click=move |_| finish(false)>
						{t!("Script job")}
					</button>
					<button disabled=move || !problems().is_empty() on:click=move |_| finish(true)>
						{t!("Create job")}
					</button>
				</div>
			</Show>
		</details>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn folders_of_backup_files() {
		assert_eq!(folder_of("/var/opt/mssql/backup/Shop.bak"), "/var/opt/mssql/backup");
		assert_eq!(folder_of("D:\\Backup\\Shop.bak"), "D:\\Backup");
		assert_eq!(folder_of("/var/opt/mssql/backup"), "/var/opt/mssql/backup");
		assert_eq!(
			folder_of("https://acct.blob.core.windows.net/c/Shop.bak"),
			"https://acct.blob.core.windows.net/c"
		);
	}
}
