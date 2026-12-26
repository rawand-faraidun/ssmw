//! Back Up Databases tab (from the Databases folder): one backup type and folder for several databases, one
//! `BACKUP` per database in a single script (each in its own batch, so one failure doesn't stop the others).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::backup::{BackupHealth, BackupPlan, BackupType, Compression, Destination, backup_skip_reason};
use ssmw_domain::server::ServerPaths;
use ssmw_protocol::{BackupCall, ConnectionId, Reply, ServerCall};

use ssmw_ui_kit::{icon, known};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::backup::dialog::{default_name, file_in};
use crate::features::backup::file_picker::PickMode;
use crate::features::backup::schedule::ScheduleCard;
use crate::lazy::FilePicker;
use crate::workspace::use_open_servers;

const SYSTEM: [&str; 3] = ["master", "model", "msdb"];

/// Options shared by every database's backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per checkbox")]
struct Options {
	kind: BackupType,
	copy_only: bool,
	checksum: bool,
	verify: bool,
	compression: Compression,
}

#[component]
pub(crate) fn MultiBackupDialog(doc: u32, connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let databases = RwSignal::new(None::<Result<Vec<BackupHealth>, String>>);
	let chosen = RwSignal::new(Vec::<String>::new());
	let paths = RwSignal::new(ServerPaths::default());
	let folder = RwSignal::new(String::new());
	let picking = RwSignal::new(false);
	let options = RwSignal::new(Options {
		kind: BackupType::Full,
		copy_only: false,
		checksum: true,
		verify: false,
		compression: Compression::ServerDefault,
	});

	spawn_local(async move {
		if let Ok(Reply::ServerPaths(p)) = api.call(ServerCall::Paths { connection }).await {
			let _ = folder.try_set(p.backup_folder());
			let _ = paths.try_set(p);
		}
	});
	spawn_local(async move {
		let result = match api.call(BackupCall::Report { connection }).await {
			Ok(Reply::BackupReport(list)) => Ok(list),
			Ok(_) => Err(t!("unexpected reply").to_owned()),
			Err(e) => Err(e.message),
		};
		let _ = databases.try_set(Some(result));
	});

	let all = move || databases.with(|d| d.as_ref().and_then(|r| r.as_ref().ok()).cloned().unwrap_or_default());
	// The databases this backup applies to (chosen, and not skipped for this type).
	let targets = move || {
		let kind = options.with(|o| o.kind);
		let chosen = chosen.get();
		all()
			.into_iter()
			.filter(|h| chosen.contains(&h.database) && backup_skip_reason(h, kind).is_none())
			.map(|h| h.database)
			.collect::<Vec<_>>()
	};
	// One plan per database (the file name is only used by the immediate backup; a job names files at run time).
	let plans = move || -> Vec<BackupPlan> {
		let o = options.get();
		let (p, dir) = (paths.get(), folder.get());
		targets()
			.into_iter()
			.map(|db| BackupPlan {
				kind: o.kind,
				copy_only: o.copy_only && o.kind != BackupType::Differential,
				checksum: o.checksum,
				verify: o.verify,
				compression: o.compression,
				name: default_name(&db, o.kind),
				destination: Destination::Disk(vec![file_in(&p, &dir, &db, o.kind)]),
				..BackupPlan::full(&db, "")
			})
			.collect()
	};
	let script = move || -> Option<String> {
		let mut out = String::new();
		for plan in plans() {
			out.push_str(&ssmw_scripting::backup::backup_script(&plan).ok()?);
		}
		(!out.is_empty()).then_some(out)
	};
	let finish = move |run: bool| {
		let Some(text) = script() else {
			return;
		};
		let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
		else {
			return;
		};
		let master = Some("master".to_owned());
		if run {
			crate::notify::ask();
			docs.open_query_and_run(connection, server, master, text);
			docs.close(doc);
		} else {
			docs.open_query(connection, server, master, Some(text));
		}
	};
	let select = move |which: fn(&str) -> bool| {
		chosen.set(all().into_iter().map(|h| h.database).filter(|d| which(d)).collect());
	};
	let flag = move |label: &'static str, get: fn(&Options) -> bool, set: fn(&mut Options, bool)| {
		view! {
			<label class="check">
				<input
					type="checkbox"
					prop:checked=move || options.with(get)
					on:change=move |ev| {
						let on = event_target_checked(&ev);
						options.update(|o| set(o, on));
					}
				/>
				{label}
			</label>
		}
	};

	view! {
		<div class="page-form" role="form" aria-label=t!("Back Up Databases")>
			<header class="page-head">
				<h2>{t!("Back Up Databases")}</h2>
				<p class="hint">{t!("One backup of each chosen database, into one folder on the SQL Server machine.")}</p>
			</header>

			<fieldset class="card">
				<legend>{t!("Databases")}</legend>
				<div class="inline-fields">
					<button class="ghost" on:click=move |_| select(|d| !SYSTEM.contains(&d))>
						{t!("All user databases")}
					</button>
					<button class="ghost" on:click=move |_| select(|d| SYSTEM.contains(&d))>
						{t!("System databases")}
					</button>
					<button class="ghost" on:click=move |_| chosen.set(Vec::new())>
						{t!("None")}
					</button>
				</div>
				{move || match databases.get() {
					None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
					Some(Err(e)) => {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any()
					}
					Some(Ok(list)) => {
						view! {
							<div class="options-checks">
								{list
									.into_iter()
									.map(|h| {
										let name = h.database.clone();
										let (check, toggle) = (name.clone(), name.clone());
										let skip = move || backup_skip_reason(&h, options.with(|o| o.kind));
										view! {
											<label class="check">
												<input
													type="checkbox"
													aria-label=t!("Back up {name}", name = name)
													prop:checked=move || chosen.with(|c| c.contains(&check))
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														chosen
															.update(|c| {
																c.retain(|d| *d != toggle);
																if on {
																	c.push(toggle.clone());
																}
															});
													}
												/>
												{name.clone()}
												{move || {
													skip()
														.map(|why| {
															view! { <span class="hint">{t!(" — skipped: {why}", why = known(why))}</span> }
														})
												}}
											</label>
										}
									})
									.collect_view()}
							</div>
						}
							.into_any()
					}
				}}
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Backup")}</legend>
				<div class="form-grid">
					<label>
						{t!("Backup type")}
						<select on:change=move |ev| {
							let kind = match event_target_value(&ev).as_str() {
								"diff" => BackupType::Differential,
								"log" => BackupType::Log,
								_ => BackupType::Full,
							};
							options.update(|o| o.kind = kind);
						}>
							<option value="full">{t!("Full")}</option>
							<option value="diff">{t!("Differential")}</option>
							<option value="log">{t!("Transaction Log")}</option>
						</select>
					</label>
					<label>
						{t!("Compression")}
						<select on:change=move |ev| {
							let c = match event_target_value(&ev).as_str() {
								"on" => Compression::On,
								"off" => Compression::Off,
								_ => Compression::ServerDefault,
							};
							options.update(|o| o.compression = c);
						}>
							<option value="default">{t!("Use the server default")}</option>
							<option value="on">{t!("Compress backup")}</option>
							<option value="off">{t!("Do not compress backup")}</option>
						</select>
					</label>
				</div>
				<label>
					{t!("Folder")} <div class="inline-fields">
						<input
							class="grow"
							aria-label=t!("Backup folder")
							prop:value=move || folder.get()
							on:input=move |ev| folder.set(event_target_value(&ev))
						/>
						<button class="ghost" on:click=move |_| picking.set(true)>
							{t!("Browse…")}
						</button>
					</div> <span class="hint">{t!("Files are named <database>_<TYPE>_<date>_<time>.bak (.trn for logs).")}</span>
				</label>
				<div class="options-checks">
					{flag(t!("Copy-only backup"), |o| o.copy_only, |o, v| o.copy_only = v)}
					{flag(t!("Perform checksum before writing to media"), |o| o.checksum, |o, v| o.checksum = v)}
					{flag(t!("Verify each backup when finished"), |o| o.verify, |o, v| o.verify = v)}
				</div>
			</fieldset>

			<Show when=move || picking.get()>
				<FilePicker
					connection=connection
					start=folder.get_untracked()
					mode=PickMode::Folder
					on_cancel=Callback::new(move |()| picking.set(false))
					on_pick=Callback::new(move |f: String| {
						folder.set(f);
						picking.set(false);
					})
				/>
			</Show>
			<ScheduleCard
				connection=connection
				plans=Signal::derive(plans)
				folder=Signal::derive(move || folder.get())
				default_name=t!("Back up databases")
			/>
			<footer class="page-actions">
				<button
					class="flat"
					disabled=move || targets().is_empty() || folder.with(|f| f.trim().is_empty())
					on:click=move |_| finish(false)
				>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						let n = targets().len();
						if folder.with(|f| f.trim().is_empty()) {
							view! { <span class="auth-error">{t!("Choose a folder.")}</span> }.into_any()
						} else if n == 0 {
							view! { <span class="hint">{t!("Choose the databases to back up.")}</span> }.into_any()
						} else {
							view! {
								<span class="hint">
									{tn!(n, "{n} database will be backed up.", "{n} databases will be backed up.")}
								</span>
							}
								.into_any()
						}
					}}
				</div>
				<button on:click=move |_| docs.close(doc)>{t!("Cancel")}</button>
				<button
					class="primary"
					disabled=move || targets().is_empty() || folder.with(|f| f.trim().is_empty())
					on:click=move |_| finish(true)
				>
					{t!("Back up now")}
				</button>
			</footer>
		</div>
	}
}
