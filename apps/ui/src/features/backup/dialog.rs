//! Back Up Database dialog (a document tab): every option of SSMS's dialog, checked live, then Script or Run (the
//! script runs in a query window, so progress arrives on its Messages tab).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::backup::{
	BackupEncryptor, BackupFile, BackupPlan, BackupScope, BackupType, Compression, DatabaseFiles, Destination,
	Encryption, EncryptionAlgorithm, Encryptor, Expiry, FileKind, MediaWrite,
};
use ssmw_domain::server::{Engine, ServerPaths};
use ssmw_protocol::{BackupCall, ConnectionId, Reply, ServerCall};

use ssmw_ui_kit::{icon, known};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::backup::file_picker::PickMode;
use crate::features::backup::schedule::{ScheduleCard, folder_of};
use crate::features::backup::secrets::{CertificateBackupForm, UrlCredentials};
use crate::lazy::FilePicker;
use crate::workspace::use_open_servers;

/// `yyyyMMdd_HHmmss` in local time, for default file names.
fn stamp() -> String {
	let d = js_sys::Date::new_0();
	format!(
		"{:04}{:02}{:02}_{:02}{:02}{:02}",
		d.get_full_year(),
		d.get_month() + 1,
		d.get_date(),
		d.get_hours(),
		d.get_minutes(),
		d.get_seconds()
	)
}

const fn kind_label(kind: BackupType) -> &'static str {
	match kind {
		BackupType::Full => "FULL",
		BackupType::Differential => "DIFF",
		BackupType::Log => "LOG",
	}
}

/// `Shop_FULL_20261107_101500.bak` (`.trn` for logs) in the server's backup folder.
fn default_file(paths: &ServerPaths, database: &str, kind: BackupType) -> String {
	file_in(paths, &paths.backup_folder(), database, kind)
}

/// `Shop_FULL_20261107_101500.bak` (`.trn` for logs) in `folder`.
pub(crate) fn file_in(paths: &ServerPaths, folder: &str, database: &str, kind: BackupType) -> String {
	let ext = if kind == BackupType::Log { "trn" } else { "bak" };
	paths.join(folder, &format!("{database}_{}_{}.{ext}", kind_label(kind), stamp()))
}

pub(crate) fn default_name(database: &str, kind: BackupType) -> String {
	match kind {
		BackupType::Full => format!("{database}-Full Database Backup"),
		BackupType::Differential => format!("{database}-Differential Database Backup"),
		BackupType::Log => format!("{database}-Transaction Log Backup"),
	}
}

fn parse_opt(v: &str) -> Option<u32> {
	let v = v.trim();
	if v.is_empty() { None } else { v.parse().ok() }
}

#[component]
pub(crate) fn BackupDialog(doc: u32, connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let paths = RwSignal::new(ServerPaths::default());
	let (engine, edition) = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((Engine::SqlServer, String::new()), |s| {
				(s.info.engine, s.info.edition.clone())
			})
	});
	let major_version = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or(16, |s| s.info.major_version)
	});
	let edition = StoredValue::new(edition);
	let schedule_name = t!("Back up {database}", database = database);
	let plan = RwSignal::new(BackupPlan {
		// Managed Instance takes copy-only backups only.
		copy_only: engine == Engine::AzureSqlManagedInstance,
		..BackupPlan::full(&database, "")
	});
	// Certificates / keys in master that can encrypt (empty without permission: then the name is typed).
	let encryptors = RwSignal::new(Vec::<BackupEncryptor>::new());
	spawn_local(async move {
		if let Ok(Reply::BackupEncryptors(list)) = api.call(BackupCall::Encryptors { connection }).await {
			let _ = encryptors.try_set(list);
		}
	});
	// The database's files and filegroups, for a backup of some of them.
	let database_files = RwSignal::new(None::<Result<DatabaseFiles, String>>);
	{
		let database = database.clone();
		spawn_local(async move {
			let files = match api.call(BackupCall::DatabaseFiles { connection, database }).await {
				Ok(Reply::DatabaseFiles(files)) => Ok(files),
				Ok(_) => Ok(DatabaseFiles::default()),
				Err(e) => Err(e.message),
			};
			let _ = database_files.try_set(Some(files));
		});
	}
	// File names the dialog generated (so changing the type updates them unless the user typed their own).
	let generated = RwSignal::new(Vec::<String>::new());

	{
		let database = database.clone();
		spawn_local(async move {
			if let Ok(Reply::ServerPaths(p)) = api.call(ServerCall::Paths { connection }).await {
				let file = default_file(&p, &database, BackupType::Full);
				let _ = paths.try_set(p);
				let _ = generated.try_set(vec![file.clone()]);
				let _ = plan.try_update(|plan| plan.destination = Destination::Disk(vec![file]));
			}
		});
	}

	let set_kind = {
		let database = database.clone();
		move |kind: BackupType| {
			let paths = paths.get_untracked();
			plan.update(|p| {
				let was = p.kind;
				p.kind = kind;
				if p.name == default_name(&database, was) {
					p.name = default_name(&database, kind);
				}
				if kind == BackupType::Log {
					p.scope = BackupScope::Database;
				} else {
					p.tail_log = false;
					p.no_truncate = false;
				}
				if kind == BackupType::Differential {
					p.copy_only = false;
				}
				if let Destination::Disk(files) = &mut p.destination
					&& *files == generated.get_untracked()
				{
					*files = vec![default_file(&paths, &database, kind)];
					generated.set(files.clone());
				}
			});
		}
	};
	let problems = move || {
		plan.with(|p| {
			let mut out = p.problems();
			out.extend(p.engine_problems(engine));
			out.extend(edition.with_value(|e| p.edition_problems(e)));
			out.extend(p.version_problems(engine, major_version));
			database_files.with(|f| {
				if let Some(Ok(files)) = f {
					out.extend(p.file_problems(files));
				}
			});
			out
		})
	};
	let script = move || ssmw_scripting::backup::backup_script(&plan.get_untracked()).ok();
	let server_name =
		move || open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()));
	let finish = move |run: bool| {
		let (Some(text), Some(server)) = (script(), server_name()) else {
			return;
		};
		// A tail-log backup needs the database to itself, so that window starts in master.
		let db = Some(plan.with_untracked(|p| {
			if p.tail_log {
				"master".to_owned()
			} else {
				p.database.clone()
			}
		}));
		if run {
			crate::notify::ask();
			docs.open_query_and_run(connection, server, db, text);
			docs.close(doc);
		} else {
			docs.open_query(connection, server, db, Some(text));
		}
	};

	let targets = move || plan.with(|p| p.destination.targets().to_vec());
	// The file row whose folder is being chosen in the server file browser.
	let picking = RwSignal::new(None::<usize>);
	let is_url = move || plan.with(|p| matches!(p.destination, Destination::Url(_)));
	let update_targets = move |f: &dyn Fn(&mut Vec<String>)| {
		plan.update(|p| match &mut p.destination {
			Destination::Disk(t) | Destination::Url(t) => f(t),
		});
	};
	let check = move |label: &'static str, get: fn(&BackupPlan) -> bool, set: fn(&mut BackupPlan, bool)| {
		view! {
			<label class="check">
				<input
					type="checkbox"
					prop:checked=move || plan.with(get)
					on:change=move |ev| {
						let on = event_target_checked(&ev);
						plan.update(|p| set(p, on));
					}
				/>
				{label}
			</label>
		}
	};
	let number = move |label: &'static str,
	                   hint: &'static str,
	                   get: fn(&BackupPlan) -> Option<u32>,
	                   set: fn(&mut BackupPlan, Option<u32>)| {
		view! {
			<label>
				{label}
				<input
					inputmode="numeric"
					placeholder=t!("default")
					prop:value=move || plan.with(|p| get(p).map(|v| v.to_string()).unwrap_or_default())
					on:change=move |ev| {
						let v = parse_opt(&event_target_value(&ev));
						plan.update(|p| set(p, v));
					}
				/> <span class="hint">{hint}</span>
			</label>
		}
	};

	view! {
		<div class="page-form backup-dialog" role="form" aria-label=t!("Back Up Database")>
			<header class="page-head">
				<h2>{icon("archive")} {t!("Back up {database}", database = database)}</h2>
				<p class="hint">
					{t!("Paths are on the SQL Server machine (its service account must be able to write there).")}
				</p>
			</header>

			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="type-cards" role="radiogroup" aria-label=t!("Backup type")>
					{[
						(BackupType::Full, t!("Full"), t!("Everything in the database")),
						(BackupType::Differential, t!("Differential"), t!("What changed since the last full backup")),
						(BackupType::Log, t!("Transaction log"), t!("The log since the last log backup")),
					]
						.into_iter()
						.map(|(kind, name, what)| {
							let set_kind = set_kind.clone();
							view! {
								<label class="type-card">
									<input
										type="radio"
										name="backup-type"
										prop:checked=move || plan.with(|p| p.kind == kind)
										on:change=move |_| set_kind(kind)
									/>
									<strong>{name}</strong>
									<span>{what}</span>
								</label>
							}
						})
						.collect_view()}
				</div>
				<div class="form-grid">
					<label>
						{t!("Backup set name")}
						<input
							prop:value=move || plan.with(|p| p.name.clone())
							on:input=move |ev| plan.update(|p| p.name = event_target_value(&ev))
						/>
					</label>
					<label>
						{t!("Description")}
						<input
							prop:value=move || plan.with(|p| p.description.clone())
							on:input=move |ev| plan.update(|p| p.description = event_target_value(&ev))
						/>
					</label>
				</div>
				{check(t!("Copy-only backup (doesn't affect the backup chain)"), |p| p.copy_only, |p, v| p.copy_only = v)}
				<Show when=move || { plan.with(|p| p.kind != BackupType::Log) && engine != Engine::AzureSqlManagedInstance }>
					<ScopePicker plan=plan files=database_files />
				</Show>
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Destination")}</legend>
				<div class="segmented" role="radiogroup" aria-label=t!("Back up to")>
					<label class="segment">
						<input
							type="radio"
							name="dest"
							prop:checked=move || !is_url()
							on:change=move |_| plan.update(|p| p.destination = Destination::Disk(p.destination.targets().to_vec()))
						/>
						{t!("Disk")}
					</label>
					<label class="segment">
						<input
							type="radio"
							name="dest"
							prop:checked=is_url
							on:change=move |_| plan.update(|p| p.destination = Destination::Url(p.destination.targets().to_vec()))
						/>
						{t!("URL (Azure Blob / S3)")}
					</label>
				</div>
				<For each=move || 0..targets().len() key=|i| *i let:i>
					<div class="inline-fields">
						<input
							class="grow"
							aria-label=t!("Backup file {0}", 0 = i + 1)
							prop:value=move || targets().get(i).cloned().unwrap_or_default()
							on:input=move |ev| {
								let v = event_target_value(&ev);
								update_targets(
									&|t| {
										if let Some(slot) = t.get_mut(i) {
											slot.clone_from(&v);
										}
									},
								);
							}
						/>
						<button
							class="ghost"
							title=t!("Choose the folder on the server")
							aria-label=t!("Browse for backup file {0}", 0 = i + 1)
							disabled=is_url
							on:click=move |_| picking.set(Some(i))
						>
							{t!("Browse…")}
						</button>
						<button
							class="ghost"
							aria-label=t!("Remove backup file {0}", 0 = i + 1)
							on:click=move |_| update_targets(
								&|t| {
									if i < t.len() {
										t.remove(i);
									}
								},
							)
						>
							{t!("Remove")}
						</button>
					</div>
				</For>
				<button
					class="ghost"
					on:click={
						let database = database.clone();
						move |_| {
							let next = if is_url() {
								String::new()
							} else {
								let p = paths.get_untracked();
								let n = targets().len() + 1;
								p.join(
									&p.backup_folder(),
									&format!("{database}_{}_{}_{n}.bak", kind_label(plan.with_untracked(|x| x.kind)), stamp()),
								)
							};
							update_targets(&|t| t.push(next.clone()));
						}
					}
				>
					{icon("plus")}
					{t!("Add a file (stripe)")}
				</button>
				<p class="hint">
					{t!(
						"Several files stripe the backup across them; all are needed to restore. URL backups need a matching credential on the server."
					)}
				</p>
				<Show when=is_url>
					<UrlCredentials connection=connection urls=Signal::derive(targets) />
				</Show>
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Media")}</legend>
				<div class="options-checks">
					<label class="check">
						<input
							type="radio"
							name="media"
							prop:checked=move || plan.with(|p| p.media == MediaWrite::Append)
							on:change=move |_| plan.update(|p| p.media = MediaWrite::Append)
						/>
						{t!("Append to the existing backup set")}
					</label>
					<label class="check">
						<input
							type="radio"
							name="media"
							prop:checked=move || plan.with(|p| p.media == MediaWrite::Overwrite)
							on:change=move |_| plan.update(|p| p.media = MediaWrite::Overwrite)
						/>
						{t!("Overwrite all existing backup sets")}
					</label>
					<label class="check">
						<input
							type="radio"
							name="media"
							prop:checked=move || plan.with(|p| matches!(p.media, MediaWrite::NewMediaSet { .. }))
							on:change=move |_| {
								plan
									.update(|p| {
										p.media = MediaWrite::NewMediaSet {
											name: String::new(),
											description: String::new(),
										};
									});
							}
						/>
						{t!("Back up to a new media set (erases the files)")}
					</label>
				</div>
				<Show when=move || plan.with(|p| matches!(p.media, MediaWrite::NewMediaSet { .. }))>
					<div class="form-grid">
						<label>
							{t!("Media set name")}
							<input on:input=move |ev| {
								let v = event_target_value(&ev);
								plan
									.update(|p| {
										if let MediaWrite::NewMediaSet { name, .. } = &mut p.media {
											*name = v;
										}
									});
							} />
						</label>
						<label>
							{t!("Media set description")}
							<input on:input=move |ev| {
								let v = event_target_value(&ev);
								plan
									.update(|p| {
										if let MediaWrite::NewMediaSet { description, .. } = &mut p.media {
											*description = v;
										}
									});
							} />
						</label>
					</div>
				</Show>
				<div class="form-grid">
					<label>
						{t!("Backup set expires after (days)")}
						<input
							inputmode="numeric"
							placeholder=t!("never")
							on:change=move |ev| {
								let v = parse_opt(&event_target_value(&ev));
								plan.update(|p| p.expiry = v.map(Expiry::RetainDays));
							}
						/>
					</label>
				</div>
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Reliability")}</legend>
				<div class="options-checks">
					{check(t!("Verify backup when finished"), |p| p.verify, |p, v| p.verify = v)}
					{check(t!("Perform checksum before writing to media"), |p| p.checksum, |p, v| p.checksum = v)}
					{check(t!("Continue on error"), |p| p.continue_after_error, |p, v| p.continue_after_error = v)}
				</div>
			</fieldset>

			<Show when=move || plan.with(|p| p.kind == BackupType::Log)>
				<fieldset class="card">
					<legend>{t!("Transaction log")}</legend>
					<div class="options-checks">
						{check(
							t!("Back up the tail of the log, and leave the database in the restoring state"),
							|p| p.tail_log,
							|p, v| p.tail_log = v,
						)}
						{check(
							t!("Don't truncate (NO_TRUNCATE, for a damaged database)"),
							|p| p.no_truncate,
							|p, v| p.no_truncate = v,
						)}
					</div>
				</fieldset>
			</Show>

			<fieldset class="card">
				<legend>{t!("Compression and encryption")}</legend>
				<div class="form-grid">
					<label>
						{t!("Compression")}
						<select on:change=move |ev| {
							let c = match event_target_value(&ev).as_str() {
								"on" => Compression::On,
								"off" => Compression::Off,
								_ => Compression::ServerDefault,
							};
							plan.update(|p| p.compression = c);
						}>
							<option value="default">{t!("Use the server default")}</option>
							<option value="on">{t!("Compress backup")}</option>
							<option value="off">{t!("Do not compress backup")}</option>
						</select>
					</label>
				</div>
				{check(
					t!("Encrypt backup"),
					|p| p.encryption.is_some(),
					|p, on| {
						p.encryption = on
							.then(|| Encryption {
								algorithm: EncryptionAlgorithm::Aes256,
								encryptor: Encryptor::ServerCertificate(String::new()),
							});
					},
				)}
				<Show when=move || plan.with(|p| p.encryption.is_some())>
					<div class="form-grid">
						<label>
							{t!("Algorithm")}
							<select on:change=move |ev| {
								let a = match event_target_value(&ev).as_str() {
									"aes128" => EncryptionAlgorithm::Aes128,
									"aes192" => EncryptionAlgorithm::Aes192,
									"3des" => EncryptionAlgorithm::TripleDes3Key,
									_ => EncryptionAlgorithm::Aes256,
								};
								plan
									.update(|p| {
										if let Some(e) = &mut p.encryption {
											e.algorithm = a;
										}
									});
							}>
								<option value="aes256">"AES 256"</option>
								<option value="aes192">"AES 192"</option>
								<option value="aes128">"AES 128"</option>
								<option value="3des">{t!("Triple DES")}</option>
							</select>
						</label>
						<label>
							{t!("Certificate or key")}
							<Show
								when=move || !encryptors.with(Vec::is_empty)
								fallback=move || {
									view! {
										<input
											aria-label=t!("Server certificate")
											placeholder=t!("Certificate name in master")
											on:input=move |ev| {
												let v = event_target_value(&ev);
												plan
													.update(|p| {
														if let Some(e) = &mut p.encryption {
															e.encryptor = Encryptor::ServerCertificate(v);
														}
													});
											}
										/>
									}
								}
							>
								<select
									aria-label=t!("Server certificate")
									on:change=move |ev| {
										let i = event_target_value(&ev).parse::<usize>().ok();
										let chosen = i
											.and_then(|i| encryptors.with_untracked(|l| l.get(i).map(BackupEncryptor::encryptor)));
										plan
											.update(|p| {
												if let Some(e) = &mut p.encryption {
													e.encryptor = chosen.unwrap_or_else(|| Encryptor::ServerCertificate(String::new()));
												}
											});
									}
								>
									<option value="">{t!("Choose…")}</option>
									{move || {
										encryptors
											.get()
											.into_iter()
											.enumerate()
											.map(|(i, e)| {
												let text = match (&e.expires, e.asymmetric_key) {
													(_, true) => t!("Asymmetric key {0} (EKM)", 0 = e.name),
													(Some(x), false) => t!("Certificate {0} (expires {1})", 0 = e.name, 1 = &x[..10.min(x.len())]),
													(None, false) => t!("Certificate {0}", 0 = e.name),
												};
												view! { <option value=i.to_string()>{text}</option> }
											})
											.collect_view()
									}}
								</select>
							</Show>
							<span class="hint">
								{t!("In master. Back the certificate up too, or the backup can't be restored elsewhere.")}
							</span>
						</label>
						// Managed Instance has no file system to write certificates to.
						<Show when=move || engine != Engine::AzureSqlManagedInstance>
							<CertificateBackupForm
								connection=connection
								certificate=Signal::derive(move || {
									let name = plan
										.with(|p| match p.encryption.as_ref().map(|e| &e.encryptor) {
											Some(Encryptor::ServerCertificate(n)) if !n.trim().is_empty() => Some(n.clone()),
											_ => None,
										})?;
									Some(
										encryptors
											.with(|l| l.iter().find(|e| !e.asymmetric_key && e.name == name).cloned())
											.unwrap_or(BackupEncryptor {
												name,
												asymmetric_key: false,
												expires: None,
												private_key: ssmw_domain::credential::PrivateKey::MasterKey,
											}),
									)
								})
								folder=Signal::derive(move || paths.with(ServerPaths::backup_folder))
								join=Callback::new(move |(dir, name): (String, String)| paths.with_untracked(|p| p.join(&dir, &name)))
							/>
						</Show>
					</div>
				</Show>
			</fieldset>

			<details class="card">
				<summary>{t!("Advanced")}</summary>
				<div class="form-grid">
					{number(
						t!("Progress messages every (percent)"),
						"STATS",
						|p| p.stats.map(u32::from),
						|p, v| p.stats = v.map(|v| u8::try_from(v).unwrap_or(u8::MAX)),
					)} {number(t!("Block size (bytes)"), "BLOCKSIZE", |p| p.block_size, |p, v| p.block_size = v)}
					{number(t!("Buffer count"), "BUFFERCOUNT", |p| p.buffer_count, |p, v| p.buffer_count = v)}
					{number(
						t!("Max transfer size (bytes)"),
						"MAXTRANSFERSIZE",
						|p| p.max_transfer_size,
						|p, v| p.max_transfer_size = v,
					)}
				</div>
			</details>

			<Show when=move || {
				picking.get().is_some()
			}>
				{move || {
					let i = picking.get().unwrap_or(0);
					let current = targets().get(i).cloned().unwrap_or_default();
					let p = paths.get_untracked();
					let sep = p.separator();
					let (folder, name) = current
						.rfind(['/', '\\'])
						.map_or(
							(p.backup_folder(), current.clone()),
							|cut| (current[..cut].to_owned(), current[cut + 1..].to_owned()),
						);
					let folder = if folder.is_empty() { sep.to_string() } else { folder };
					view! {
						<FilePicker
							connection=connection
							start=folder
							mode=PickMode::Folder
							on_cancel=Callback::new(move |()| picking.set(None))
							on_pick=Callback::new(move |chosen: String| {
								let file = paths.get_untracked().join(&chosen, &name);
								update_targets(
									&|t| {
										if let Some(slot) = t.get_mut(i) {
											slot.clone_from(&file);
										}
									},
								);
								picking.set(None);
							})
						/>
					}
				}}
			</Show>
			<ScheduleCard
				connection=connection
				plans=Signal::derive(move || vec![plan.get()])
				folder=Signal::derive(move || {
					plan.with(|p| p.destination.targets().first().map(|t| folder_of(t)).unwrap_or_default())
				})
				default_name=schedule_name
			/>
			<footer class="page-actions">
				<button class="flat" disabled=move || !problems().is_empty() on:click=move |_| finish(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					<ul class="problems">
						{move || problems().into_iter().map(|p| view! { <li class="auth-error">{known(&p)}</li> }).collect_view()}
					</ul>
				</div>
				<button on:click=move |_| docs.close(doc)>{t!("Cancel")}</button>
				<button class="primary" disabled=move || !problems().is_empty() on:click=move |_| finish(true)>
					{t!("Back up now")}
				</button>
			</footer>
		</div>
	}
}

/// Adds `name` to `list`, or takes it out.
fn toggle(list: &mut Vec<String>, name: &str, on: bool) {
	list.retain(|x| x != name);
	if on {
		list.push(name.to_owned());
	}
}

/// A filegroup, whether all of it is read-only, and its files.
type Group = (String, bool, Vec<String>);

/// The filegroups of `files`, with their data files, in file order (the log belongs to none).
fn groups(files: &[BackupFile]) -> Vec<Group> {
	let mut out: Vec<Group> = Vec::new();
	for f in files
		.iter()
		.filter(|f| f.kind != FileKind::Log && !f.filegroup.is_empty())
	{
		match out.iter_mut().find(|g| g.0 == f.filegroup) {
			Some(g) => {
				g.1 &= f.read_only;
				g.2.push(f.logical_name.clone());
			}
			None => out.push((f.filegroup.clone(), f.read_only, vec![f.logical_name.clone()])),
		}
	}
	out
}

/// The database's files, once loaded (`Err`: why they couldn't be).
type Files = Option<Result<DatabaseFiles, String>>;

/// Backup component: the whole database, some files and filegroups, or a partial backup (SSMS's dialog offers the
/// first two; a partial backup is how the simple recovery model backs up a piece at a time).
#[component]
fn ScopePicker(plan: RwSignal<BackupPlan>, files: RwSignal<Files>) -> impl IntoView {
	let loaded = move |f: &Files| {
		f.as_ref()
			.and_then(|r| r.as_ref().ok())
			.map_or_else(Vec::new, |d| groups(&d.files))
	};
	let groups = Memo::new(move |_| files.with(loaded));
	let mode = move || {
		plan.with(|p| match p.scope {
			BackupScope::Database => 0,
			BackupScope::Files { .. } => 1,
			BackupScope::Partial { .. } => 2,
		})
	};
	let set_mode = move |m: u8| {
		plan.update(|p| {
			p.scope = match m {
				1 => BackupScope::Files {
					files: Vec::new(),
					filegroups: Vec::new(),
				},
				2 => BackupScope::Partial {
					read_only_filegroups: Vec::new(),
				},
				_ => BackupScope::Database,
			};
		});
	};
	let chosen_group = move |group: &str| {
		plan.with(|p| matches!(&p.scope, BackupScope::Files { filegroups, .. } if filegroups.iter().any(|g| g == group)))
	};
	let read_only = Memo::new(move |_| {
		groups.with(|g| {
			g.iter()
				.filter(|g| g.1 && g.0 != "PRIMARY")
				.map(|g| g.0.clone())
				.collect::<Vec<_>>()
		})
	});
	// Loading, why the files couldn't be listed, or that there is nothing to choose.
	let status = move |empty: Memo<bool>, none: &'static str| {
		move || {
			files.with(|f| match f {
				None => t!("Loading the files…").to_owned(),
				Some(Err(e)) => e.clone(),
				Some(Ok(_)) if empty.get() => none.to_owned(),
				Some(Ok(_)) => String::new(),
			})
		}
	};
	let no_groups = Memo::new(move |_| groups.with(Vec::is_empty));
	let no_read_only = Memo::new(move |_| read_only.with(Vec::is_empty));
	let group_row = move |(group, read_only, names): Group| {
		let (check, set) = (group.clone(), group.clone());
		let file_rows = names
			.into_iter()
			.map(|name| {
				let (whole, check, set) = (group.clone(), name.clone(), name.clone());
				let whole = Signal::derive(move || chosen_group(&whole));
				view! {
					<label class="check">
						<input
							type="checkbox"
							disabled=whole
							prop:checked=move || {
								whole.get()
									|| plan.with(|p| { matches!(&p.scope, BackupScope::Files { files, .. } if files.contains(&check)) })
							}
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								plan
									.update(|p| {
										if let BackupScope::Files { files, .. } = &mut p.scope {
											toggle(files, &set, on);
										}
									});
							}
						/>
						{t!("File")}
						" "
						<bdi class="mono">{name}</bdi>
						<Show when=move || whole.get()>
							<span class="hint">{t!(", with the filegroup")}</span>
						</Show>
					</label>
				}
			})
			.collect_view();
		let members = StoredValue::new(files.with_untracked(|f| {
			f.as_ref()
				.and_then(|r| r.as_ref().ok())
				.map(|d| {
					d.files
						.iter()
						.filter(|f| f.filegroup == group)
						.map(|f| f.logical_name.clone())
						.collect::<Vec<_>>()
				})
				.unwrap_or_default()
		}));
		let partner = files.with_untracked(|f| {
			let fx = f.as_ref()?.as_ref().ok()?.memory_optimized.clone()?;
			if group == "PRIMARY" {
				Some(fx)
			} else if group == fx {
				Some("PRIMARY".to_owned())
			} else {
				None
			}
		});
		let label = format!(
			"{} {group}{}",
			t!("Filegroup"),
			if read_only { t!(", read-only") } else { "" }
		);
		view! {
			<li role="group" aria-label=label>
				<label class="check">
					<input
						type="checkbox"
						prop:checked=move || chosen_group(&check)
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							plan
								.update(|p| {
									if let BackupScope::Files { files, filegroups } = &mut p.scope {
										toggle(filegroups, &set, on);
										members.with_value(|m| files.retain(|f| !m.contains(f)));
										if let Some(other) = partner.as_deref() {
											toggle(filegroups, other, on);
										}
									}
								});
						}
					/>
					<strong>{t!("Filegroup")} " " <bdi class="mono">{group}</bdi></strong>
					{read_only.then(|| t!(", read-only"))}
				</label>
				<div class="scope-files">{file_rows}</div>
			</li>
		}
	};
	let read_only_row = move |group: String| {
		let (check, set) = (group.clone(), group.clone());
		view! {
			<label class="check">
				<input
					type="checkbox"
					prop:checked=move || {
						plan
							.with(|p| {
								matches!(
									&p.scope,
									BackupScope::Partial { read_only_filegroups }
									if read_only_filegroups.contains(&check)
								)
							})
					}
					on:change=move |ev| {
						let on = event_target_checked(&ev);
						plan
							.update(|p| {
								if let BackupScope::Partial { read_only_filegroups } = &mut p.scope {
									toggle(read_only_filegroups, &set, on);
								}
							});
					}
				/>
				{t!("Also the read-only filegroup")}
				" "
				<bdi class="mono">{group}</bdi>
			</label>
		}
	};
	view! {
		<div class="segmented" role="radiogroup" aria-label=t!("Backup component")>
			{[(0, t!("Database")), (1, t!("Files and filegroups")), (2, t!("Read-write filegroups (partial)"))]
				.into_iter()
				.map(|(m, name)| {
					view! {
						<label class="segment">
							<input type="radio" name="backup-scope" prop:checked=move || mode() == m on:change=move |_| set_mode(m) />
							{name}
						</label>
					}
				})
				.collect_view()}
		</div>
		<Show when=move || mode() == 1>
			<p class="hint" role="status">
				{status(no_groups, t!("This database has no filegroups to choose from."))}
			</p>
			<ul class="scope-groups" role="list" aria-label=t!("Files and filegroups")>
				{move || groups.get().into_iter().map(group_row).collect_view()}
			</ul>
			<Show when=move || !plan.with(|p| p.copy_only)>
				<p class="hint">
					{t!("Later differential backups of the whole database will need this backup too, unless it is copy-only.")}
				</p>
			</Show>
		</Show>
		<Show when=move || mode() == 2>
			<p class="hint">
				{t!("The primary filegroup and every read-write filegroup, and the read-only ones you choose.")}
			</p>
			<p class="hint" role="status">
				{status(no_read_only, t!("No read-only filegroups to add."))}
			</p>
			<div class="options-checks">{move || read_only.get().into_iter().map(read_only_row).collect_view()}</div>
		</Show>
	}
}
