//! Backup History tab: when every database was last backed up (with what needs attention), the backup sets of the
//! last days from `msdb`, and deleting old history (SSMS's "Backup and Restore Events" report and History Cleanup).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::backup::{BackupActivity, BackupHealth, BackupOperation, BackupRecord, StopOutcome};
use ssmw_domain::server::Engine;
use ssmw_protocol::{BackupCall, ConnectionId, Reply};
use ssmw_scripting::history::{HistoryCleanup, delete_history_script};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, known, sort_rows};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::backup::file_picker::size_text;
use crate::workspace::use_open_servers;

/// `yyyy-mm-dd`, `days` before today (local time).
fn days_ago(days: u32) -> String {
	let d = js_sys::Date::new_0();
	d.set_time(d.get_time() - f64::from(days) * 86_400_000.0);
	format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
}

fn flags(r: &BackupRecord) -> String {
	[
		(r.copy_only, "copy-only"),
		(r.has_checksums, "checksum"),
		(r.encrypted, t!("encrypted backup")),
		(r.compressed_size < r.size, "compressed"),
		(r.damaged, "DAMAGED"),
	]
	.iter()
	.filter(|(on, _)| *on)
	.map(|(_, name)| *name)
	.collect::<Vec<_>>()
	.join(", ")
}

/// `3 min 20 s`.
fn duration_text(seconds: u64) -> String {
	match seconds {
		0..60 => t!("{seconds} s", seconds = seconds),
		60..3600 => t!("{0} min {1} s", 0 = seconds / 60, 1 = seconds % 60),
		_ => t!("{0} h {1} min", 0 = seconds / 3600, 1 = seconds % 3600 / 60),
	}
}

/// Backups and restores running on the server now (from any window, job or tool), refreshed while the tab is in
/// front; each can be stopped.
/// "Last backups" columns, in order.
const HEALTH_COLUMNS: [HeadColumn; 6] = [
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("Recovery")),
	HeadColumn::text(n!("Last full")),
	HeadColumn::text(n!("Last differential")),
	HeadColumn::text(n!("Last log")),
	HeadColumn::plain(n!("Status")),
];

/// Times are `yyyy-mm-dd hh:mm:ss` text, which sorts as time; a database never backed up sorts last.
fn health_sort_key(h: &ssmw_domain::backup::BackupHealth, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&h.database),
		1 => SortKey::text(&h.recovery_model),
		2 => SortKey::text(h.last_full.as_deref().unwrap_or_default()),
		3 => SortKey::text(h.last_differential.as_deref().unwrap_or_default()),
		_ => SortKey::text(h.last_log.as_deref().unwrap_or_default()),
	}
}

/// "Backup sets" columns, in order (the last one holds the row's buttons).
const RECORD_COLUMNS: [HeadColumn; 9] = [
	HeadColumn::text(n!("Finished")),
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("Type")),
	HeadColumn::text(n!("Name")),
	HeadColumn::number(n!("Size")),
	HeadColumn::text(n!("By")),
	HeadColumn::plain(n!("Flags")),
	HeadColumn::plain(n!("Files")),
	HeadColumn::plain(""),
];

fn record_sort_key(r: &ssmw_domain::backup::BackupRecord, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&r.finished),
		1 => SortKey::text(&r.database),
		2 => SortKey::text(&r.kind),
		3 => SortKey::text(&r.name),
		4 => SortKey::wide(i64::try_from(r.compressed_size.min(r.size)).unwrap_or(i64::MAX)),
		_ => SortKey::text(&r.user),
	}
}

#[component]
fn RunningOperations(doc: u32, connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let open = crate::workspace::use_open_servers();
	let confirm = ssmw_ui_kit::use_confirm();
	let docs = use_documents();
	let activity = RwSignal::new(None::<BackupActivity>);
	let error = RwSignal::new(None::<String>);
	let poll = move || {
		if docs.active.get_untracked() != doc {
			return;
		}
		spawn_local(async move {
			match api.call(BackupCall::Operations { connection }).await {
				Ok(Reply::BackupOperations(now)) => {
					let _ = activity.try_set(Some(now));
					let _ = error.try_set(None);
				}
				Ok(_) => {}
				Err(e) => {
					let _ = error.try_set(Some(e.message));
				}
			}
		});
	};
	Effect::new(move |_| {
		docs.active.track();
		poll();
	});
	if let Ok(handle) = set_interval_with_handle(poll, std::time::Duration::from_secs(3)) {
		on_cleanup(move || handle.clear());
	}
	let stop = move |op: BackupOperation| {
		let what = if op.command == "RESTORE HEADERONLY" {
			t!("Stop reading or verifying this backup?")
		} else if op.command.starts_with("RESTORE") {
			t!(
				"Stop this restore? The database stays restoring until it is restored again — and after a restore WITH REPLACE the database it replaced is already gone. The whole session that runs it is ended."
			)
		} else {
			t!(
				"Stop this backup? A backup WITH INIT or FORMAT has already emptied its file, so the backups that were in it are lost too. The whole session that runs it is ended (its open transactions roll back)."
			)
		};
		let action = if op.command == "RESTORE HEADERONLY" {
			t!("Stop reading")
		} else if op.command.starts_with("RESTORE") {
			t!("Stop restore")
		} else {
			t!("Stop backup")
		};
		let mut question = ssmw_ui_kit::Question::new(what, action).danger();
		question.place = crate::workspace::place(open, connection);
		confirm.ask(question, move || {
			spawn_local(async move {
				let call = BackupCall::StopOperation {
					connection,
					session_id: op.session_id,
					started: op.started.clone(),
				};
				match api.call(call).await {
					Ok(Reply::Stopped(StopOutcome::Gone)) => {
						let _ = error.try_set(Some(t!("It had already finished.").to_owned()));
					}
					Ok(Reply::Stopped(StopOutcome::NoPermission)) => {
						let _ = error.try_set(Some(
							t!("Stopping needs the ALTER ANY CONNECTION permission.").to_owned(),
						));
					}
					Ok(_) => {}
					Err(e) => {
						let _ = error.try_set(Some(e.message));
					}
				}
			});
		});
	};
	view! {
		<fieldset class="card">
			<legend>{t!("Running now")}</legend>
			<Show when=move || error.get().is_some()>
				<p class="auth-error" role="alert">
					{move || error.get()}
				</p>
			</Show>
			{move || {
				let Some(now) = activity.get() else {
					return view! { <p class="empty">{t!("Loading…")}</p> }.into_any();
				};
				let limited = (!now.can_view_all)
					.then(|| {
						view! {
							<p class="hint">
								{t!("Without the VIEW SERVER STATE permission other sessions' backups and restores can't be seen.")}
							</p>
						}
					});
				if now.operations.is_empty() {
					return view! {
						{limited}
						<p class="empty">{t!("No backup or restore is running.")}</p>
					}
						.into_any();
				}
				let can_stop = now.can_stop;
				let rows = now
					.operations
					.into_iter()
					.map(|op| {
						let percent = f64::from(op.permille) / 10.0;
						let eta = op.eta_seconds.map(|s| t!(", about {0} left", 0 = duration_text(s))).unwrap_or_default();
						let phase = op.phase().map(|p| format!(" — {}", known(p))).unwrap_or_default();
						let who = t!("{0} on {1} ({2}), session {3}", 0 = op.login, 1 = op.host, 2 = op.program, 3 = op.session_id);
						let stoppable = can_stop && op.user_process;
						let target = op.clone();
						view! {
							<div class="operation">
								<div class="inline-fields">
									<strong class="grow">{known(&op.label())}</strong>
									<span>{format!("{percent:.1} %{eta}{phase}")}</span>
									{stoppable
										.then(|| {
											view! {
												<button class="ghost" on:click=move |_| stop(target.clone())>
													{t!("Stop")}
												</button>
											}
										})}
								</div>
								<progress max="1000" value=op.permille.to_string() />
								<p class="hint">{who}</p>
							</div>
						}
					})
					.collect_view();
				view! {
					{limited}
					{rows}
				}
					.into_any()
			}}
		</fieldset>
	}
}

#[component]
pub(crate) fn BackupHistoryView(doc: u32, connection: ConnectionId, database: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let health_sort = RwSignal::new(None::<Sort>);
	let record_sort = RwSignal::new(None::<Sort>);
	let engine = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or(Engine::SqlServer, |s| s.info.engine)
	});
	let selected = RwSignal::new(database);
	let days = RwSignal::new(30_u32);
	let report = RwSignal::new(None::<Result<Vec<BackupHealth>, String>>);
	let records = RwSignal::new(None::<Result<Vec<BackupRecord>, String>>);
	let older_than = RwSignal::new(days_ago(90));
	let refresh = RwSignal::new(0_u32);

	Effect::new(move |_| {
		refresh.track();
		report.set(None);
		spawn_local(async move {
			let result = match api.call(BackupCall::Report { connection }).await {
				Ok(Reply::BackupReport(list)) => Ok(list),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = report.try_set(Some(result));
		});
	});
	Effect::new(move |_| {
		refresh.track();
		let (database, days) = (selected.get(), days.get());
		records.set(None);
		spawn_local(async move {
			let call = BackupCall::Records {
				connection,
				database,
				days,
			};
			let result = match api.call(call).await {
				Ok(Reply::BackupRecords(list)) => Ok(list),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = records.try_set(Some(result));
		});
	});

	// Cleanup runs in a query window from master, like the other dialogs that change the server.
	let cleanup = move |what: HistoryCleanup, run: bool| {
		let Some(text) = delete_history_script(&what) else {
			return;
		};
		let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
		else {
			return;
		};
		let master = Some("master".to_owned());
		if run {
			docs.open_query_and_run(connection, server, master, text);
		} else {
			docs.open_query(connection, server, master, Some(text));
		}
	};

	view! {
		<div class="page-form backup-history" role="region" aria-label=t!("Backup History")>
			<header class="page-head">
				<h2>{t!("Backup History")}</h2>
				<p class="hint">{t!("From msdb on the server. Times are the server's.")}</p>
			</header>

			<RunningOperations doc=doc connection=connection />

			<fieldset class="card">
				<legend>{t!("Databases")}</legend>
				{move || match report.get() {
					None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
					Some(Err(e)) => {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any()
					}
					Some(Ok(mut list)) => {
						sort_rows(&mut list, health_sort.get(), health_sort_key);
						view! {
							<div class="table-scroll">
								<table class="details-table" aria-label=t!("Last backups")>
									<thead>
										<SortHead columns=HEALTH_COLUMNS.to_vec() sort=health_sort />
									</thead>
									<tbody>
										{list
											.into_iter()
											.map(|h| {
												let warnings = h.warnings(engine);
												let note = h.note(engine);
												let name = h.database.clone();
												let pick = name.clone();
												let is_selected = move || selected.get().as_deref() == Some(name.as_str());
												view! {
													<tr
														tabindex="0"
														class:selected=is_selected
														on:click=move |_| selected.set(Some(pick.clone()))
													>
														<td>{h.database.clone()}</td>
														<td>{h.recovery_model.clone()}</td>
														<td>{h.last_full.clone().unwrap_or_else(|| "—".into())}</td>
														<td>{h.last_differential.clone().unwrap_or_else(|| "—".into())}</td>
														<td>{h.last_log.clone().unwrap_or_else(|| "—".into())}</td>
														{match (note, warnings.is_empty()) {
															(Some(n), _) => view! { <td class="hint status-cell">{known(&n)}</td> }.into_any(),
															(None, true) => view! { <td class="success">{t!("OK")}</td> }.into_any(),
															(None, false) => {
																view! {
																	<td class="warning status-cell">
																		{warnings.iter().map(|w| known(w)).collect::<Vec<_>>().join(" ")}
																	</td>
																}
																	.into_any()
															}
														}}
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

			<fieldset class="card">
				<legend>{t!("Backup sets")}</legend>
				<div class="inline-fields">
					<span class="grow">
						{move || { selected.get().map_or_else(|| t!("All databases").to_owned(), |d| t!("Database {d}", d = d)) }}
					</span>
					<Show when=move || selected.with(Option::is_some)>
						<button class="ghost" on:click=move |_| selected.set(None)>
							{t!("All databases")}
						</button>
					</Show>
					<label>
						{t!("Started in the last")} " "
						<select aria-label=t!("Period") on:change=move |ev| days.set(event_target_value(&ev).parse().unwrap_or(30))>
							<option value="7">{t!("7 days")}</option>
							<option value="30" selected>
								{t!("30 days")}
							</option>
							<option value="90">{t!("90 days")}</option>
							<option value="365">{t!("year")}</option>
						</select>
					</label>
					<button class="ghost" on:click=move |_| refresh.update(|n| *n += 1)>
						{icon("refresh-cw")}
						{t!("Refresh")}
					</button>
				</div>
				{move || match records.get() {
					None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
					Some(Err(e)) => {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any()
					}
					Some(Ok(list)) if list.is_empty() => {
						view! { <p class="empty">{t!("No backups in this period.")}</p> }.into_any()
					}
					Some(Ok(mut list)) => {
						sort_rows(&mut list, record_sort.get(), record_sort_key);
						let total = list.len();
						view! {
							<div class="table-scroll">
								<table class="details-table" aria-label=t!("Backup sets")>
									<thead>
										<SortHead columns=RECORD_COLUMNS.to_vec() sort=record_sort />
									</thead>
									<tbody>
										{list
											.into_iter()
											.map(|r| {
												let size = if r.compressed_size < r.size {
													format!("{} ({})", size_text(r.compressed_size), size_text(r.size))
												} else {
													size_text(r.size)
												};
												let restore_db = r.database.clone();
												view! {
													<tr>
														<td title=t!("Started {0}", 0 = r.started)>{r.finished.clone()}</td>
														<td>{r.database.clone()}</td>
														<td>{r.kind.clone()}</td>
														<td title=r.description.clone()>{r.name.clone()}</td>
														<td class="num">{size}</td>
														<td>{r.user.clone()}</td>
														<td class:warning=r.damaged>{flags(&r)}</td>
														<td class="path-cell" title=r.files.join("\n")>
															{r.files.join(", ")}
														</td>
														<td>
															<button
																class="ghost small"
																title=t!("Restore this database from its backup history")
																on:click=move |_| docs.open_restore(connection, Some(restore_db.clone()))
															>
																{t!("Restore…")}
															</button>
														</td>
													</tr>
												}
											})
											.collect_view()}
									</tbody>
								</table>
							</div>
							{(total >= 2000).then(|| view! { <p class="hint">{t!("Only the newest 2,000 sets are shown.")}</p> })}
						}
							.into_any()
					}
				}}
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Delete history")}</legend>
				<p class="hint">
					{t!("Removes backup and restore records from msdb (needs sysadmin). The backup files stay where they are.")}
				</p>
				<div class="inline-fields">
					<label>
						{t!("Older than")} " "
						<input
							type="date"
							aria-label=t!("Delete history older than")
							prop:value=move || older_than.get()
							on:input=move |ev| older_than.set(event_target_value(&ev))
						/>
					</label>
					<button on:click=move |_| cleanup(
						HistoryCleanup::OlderThan(older_than.get_untracked()),
						false,
					)>{t!("Script")}</button>
					<button on:click=move |_| cleanup(
						HistoryCleanup::OlderThan(older_than.get_untracked()),
						true,
					)>{t!("Delete")}</button>
				</div>
				<Show when=move || selected.with(Option::is_some)>
					<div class="inline-fields">
						<span class="grow">{move || t!("All history of {0}", 0 = selected.get().unwrap_or_default())}</span>
						<button on:click=move |_| {
							if let Some(d) = selected.get_untracked() {
								cleanup(HistoryCleanup::Database(d), false);
							}
						}>{t!("Script")}</button>
						<button on:click=move |_| {
							if let Some(d) = selected.get_untracked() {
								cleanup(HistoryCleanup::Database(d), true);
							}
						}>{t!("Delete")}</button>
					</div>
				</Show>
			</fieldset>
		</div>
	}
}
