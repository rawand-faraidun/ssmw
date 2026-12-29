//! A database's tasks (SSMS: Rename, Delete, and Tasks → Take Offline / Bring Online, Shrink, Detach), and Attach on
//! the Databases folder. Each page shows what the task touches (state, sessions, files, last backup), builds the
//! statement, and opens it as a script or runs it in a query window; deleting, detaching and taking offline always
//! ask first.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::database::{AttachDatabase, DatabaseProperties, DatabaseTask, ShrinkFile, TaskKind, UserAccess};
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::objects::ObjectKind;
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::database::{TaskContext, attach_database_script, database_task_script};
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::backup::file_picker::PickMode;
use crate::lazy::FilePicker;
use crate::workspace::use_open_servers;

/// A task page's heading (and tab title).
pub(crate) fn task_title(kind: TaskKind, database: &str) -> String {
	match kind {
		TaskKind::OfflineOnline => t!("Take Offline / Bring Online · {0}", 0 = database),
		TaskKind::Rename => t!("Rename Database · {0}", 0 = database),
		TaskKind::Delete => t!("Delete Database · {0}", 0 = database),
		TaskKind::Shrink => t!("Shrink · {0}", 0 = database),
		TaskKind::Detach => t!("Detach Database · {0}", 0 = database),
	}
}

/// The server's name and engine.
fn server_of(connection: ConnectionId) -> (String, Engine) {
	use_open_servers().with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((String::new(), Engine::SqlServer), |s| (s.name.clone(), s.info.engine))
	})
}

/// The footer's status line: a reason the user can't act, the problems, or that a statement went to a query window.
fn status(can_change: bool, sent: bool, problems: Vec<String>) -> Option<AnyView> {
	if !can_change {
		return Some(view! { <p class="hint">{t!("Changing a database needs an operator.")}</p> }.into_any());
	}
	if sent {
		return Some(
			view! {
				<p class="hint">
					{t!(
						"Running in a query window: its messages say how it went. Refresh here and in Object Explorer to see the result."
					)}
				</p>
			}
			.into_any(),
		);
	}
	(!problems.is_empty()).then(|| {
		view! { <ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul> }.into_any()
	})
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page per task, its fields in order")]
pub(crate) fn DatabaseTaskView(connection: ConnectionId, database: String, kind: TaskKind) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let (server, engine) = server_of(connection);
	let azure = matches!(engine, Engine::AzureSqlDatabase | Engine::AzureSqlManagedInstance);
	let server = StoredValue::new(server);
	let database = StoredValue::new(database);
	let form = RwSignal::new(None::<Result<DatabaseProperties, String>>);
	let close_connections = RwSignal::new(false);
	let new_name = RwSignal::new(database.get_value());
	let typed_name = RwSignal::new(String::new());
	let delete_history = RwSignal::new(engine == Engine::SqlServer);
	let update_statistics = RwSignal::new(false);
	// Shrink: the whole database (`None`) or one file; how.
	let shrink_file = RwSignal::new(None::<String>);
	let reorganize = RwSignal::new(false);
	let free_percent = RwSignal::new("10".to_owned());
	let file_how = RwSignal::new("release".to_owned());
	let target_mb = RwSignal::new(String::new());
	// Sent to a query window: the button waits for a new edit or a refresh.
	let sent = RwSignal::new(false);
	let load = move || {
		sent.set(false);
		typed_name.set(String::new());
		form.set(None);
		spawn_local(async move {
			let call = ServerCall::DatabaseProperties {
				connection,
				database: database.get_value(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::DatabaseProperties(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(p)) => Ok(p),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = form.try_set(Some(loaded));
		});
	};
	load();
	let props = move || form.with(|f| f.as_ref().and_then(|r| r.as_ref().ok()).cloned());
	// A file's ways to shrink differ (only a data file empties): start again at the default for each.
	Effect::new(move |_| {
		shrink_file.track();
		file_how.set("release".to_owned());
	});
	let task = move || -> Option<DatabaseTask> {
		let p = props()?;
		Some(match kind {
			TaskKind::OfflineOnline if p.online() => DatabaseTask::TakeOffline {
				close_connections: close_connections.get(),
			},
			TaskKind::OfflineOnline if p.state == "OFFLINE" => DatabaseTask::BringOnline,
			TaskKind::OfflineOnline => return None,
			TaskKind::Rename => DatabaseTask::Rename {
				to: new_name.get(),
				close_connections: close_connections.get(),
			},
			TaskKind::Delete => DatabaseTask::Delete {
				close_connections: close_connections.get(),
				delete_history: delete_history.get(),
			},
			TaskKind::Shrink => match shrink_file.get() {
				None => DatabaseTask::ShrinkDatabase {
					reorganize: reorganize
						.get()
						.then(|| free_percent.get().trim().parse().unwrap_or(100)),
				},
				Some(file) => DatabaseTask::ShrinkFile {
					file,
					how: match file_how.get().as_str() {
						"target" => ShrinkFile::Target(target_mb.get().trim().parse().unwrap_or(0)),
						"empty" => ShrinkFile::Empty,
						_ => ShrinkFile::Release,
					},
				},
			},
			TaskKind::Detach => DatabaseTask::Detach {
				close_connections: close_connections.get(),
				update_statistics: update_statistics.get(),
			},
		})
	};
	// A new edit after Run makes a new statement to run.
	Effect::new(move |_| {
		let _ = task();
		sent.set(false);
	});
	let blocked = move || props().and_then(|p| p.blocked(kind));
	let problems = move || {
		let Some(p) = props() else { return Vec::new() };
		if let Some(reason) = p.blocked(kind) {
			return vec![known(reason)];
		}
		if azure && matches!(kind, TaskKind::OfflineOnline | TaskKind::Detach) {
			return vec![t!("Azure has no offline or detach: it keeps the files itself.").to_owned()];
		}
		let mut out: Vec<String> = task()
			.map(|t| t.problems())
			.unwrap_or_default()
			.iter()
			.map(|p| known(p))
			.collect();
		if kind == TaskKind::Rename && new_name.with(|n| n.trim() == p.name) {
			out.push(t!("Give a different name.").to_owned());
		}
		out
	};
	// Deleting runs only once the name is typed (the script can be looked at before).
	let unconfirmed = move || {
		kind == TaskKind::Delete
			&& form.with(|f| match f {
				Some(Ok(p)) => typed_name.with(|t| t.trim() != p.name),
				_ => true,
			})
	};
	let script = move || -> Option<(String, Option<String>)> {
		let p = props()?;
		if !problems().is_empty() {
			return None;
		}
		let task = task()?;
		let ctx = TaskContext {
			engine,
			online: p.online(),
			async_stats: p.options.auto_update_stats_async,
			access: p.options.access,
			snapshot: p.snapshot_of.is_some(),
			// Every database has a filegroup: none was read where this login can't go.
			enters: !p.filegroups.is_empty(),
		};
		database_task_script(&p.name, &task, &ctx).ok()
	};
	let to_window = move |run: bool| {
		let Some((text, run_in)) = script() else { return };
		// Shrinking runs in the database; the rest from master (also on Azure SQL Database, where DROP and renames go).
		let home = Some(run_in.unwrap_or_else(|| "master".to_owned()));
		if !run {
			docs.open_query(connection, server.get_value(), home, Some(text));
			return;
		}
		let name = database.get_value();
		let closing = close_connections.get_untracked();
		let rollback = |text: String| {
			if closing {
				t!("{0} The work of everyone else using it is rolled back.", 0 = text)
			} else {
				text
			}
		};
		let (question, action, always) = match (kind, task()) {
			(TaskKind::Delete, _) => (
				rollback(t!("Delete the database {0}? This can't be undone.", 0 = name)),
				t!("Delete"),
				true,
			),
			(TaskKind::Detach, _) => (
				rollback(t!("Detach {0} from the server?", 0 = name)),
				t!("Detach"),
				true,
			),
			(TaskKind::OfflineOnline, Some(DatabaseTask::BringOnline)) => {
				(t!("Bring {0} online?", 0 = name), t!("Bring online"), false)
			}
			// Offline cuts everyone off, production or not.
			(TaskKind::OfflineOnline, _) => (rollback(t!("Take {0} offline?", 0 = name)), t!("Take offline"), true),
			(TaskKind::Rename, _) => (rollback(t!("Rename {0}?", 0 = name)), t!("Rename"), closing),
			(TaskKind::Shrink, _) => (t!("Shrink {0}?", 0 = name), t!("Shrink"), false),
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, action, always, move || {
			docs.open_query_and_run_then(connection, server.get_value(), home, text, ObjectKind::DatabasesFolder);
			sent.set(true);
		});
	};
	let check = move |signal: RwSignal<bool>, label: &'static str| {
		view! {
			<label class="check">
				<input
					type="checkbox"
					prop:checked=move || signal.get()
					on:change=move |ev| signal.set(event_target_checked(&ev))
				/>
				{label}
			</label>
		}
	};
	let closer = move |p: &DatabaseProperties| {
		// Single-user isn't for snapshots, and a single-user database already is.
		(p.online() && !azure && p.snapshot_of.is_none() && p.options.access != UserAccess::Single).then(|| {
			view! {
				{check(close_connections, t!("Close existing connections (their work is rolled back)"))}
				<Show when=move || close_connections.get()>
					<p class="hint">
						{t!(
							"If it is stopped half-way, the database may stay single-user: ALTER DATABASE … SET MULTI_USER puts it back."
						)}
					</p>
				</Show>
				{p
					.sessions
					.filter(|n| *n > 0)
					.map(|n| view! { <p class="hint">{t!("{0} other sessions use it now.", 0 = n)}</p> })}
			}
		})
	};

	let body = move |p: DatabaseProperties| {
		let facts = view! {
			<dl class="properties-list">
				<dt>{t!("Status")}</dt>
				<dd>{p.state.clone()}</dd>
				{p
					.size_mb
					.clone()
					.map(|s| {
						view! {
							<dt>{t!("Size")}</dt>
							<dd>{format!("{s} MB")}</dd>
						}
					})}
				{(engine == Engine::SqlServer)
					.then(|| {
						view! {
							<dt>{t!("Last full backup")}</dt>
							<dd>{p.last_full.clone().unwrap_or_else(|| t!("Never").to_owned())}</dd>
						}
					})}
			</dl>
		};
		let fields = match kind {
			TaskKind::OfflineOnline => {
				let online = p.online();
				view! {
					{if online {
						view! { <p>{t!("Taking it offline closes it: nobody can use it until it is brought online.")}</p> }
							.into_any()
					} else if p.state == "OFFLINE" {
						view! { <p>{t!("Bringing it online opens it again.")}</p> }.into_any()
					} else {
						view! {
							<p class="hint">{t!("It is {0}: it can be taken offline only while online.", 0 = p.state.clone())}</p>
						}
							.into_any()
					}}
					{online
						.then(|| {
							view! {
								{check(close_connections, t!("Close existing connections (their work is rolled back)"))}
								<p class="hint">{t!("Without closing them, it fails at once while others use it.")}</p>
							}
						})}
				}
				.into_any()
			}
			TaskKind::Rename => view! {
				<label>
					{t!("New name")}
					<input prop:value=move || new_name.get() on:input=move |ev| new_name.set(event_target_value(&ev)) />
				</label>
				{closer(&p)}
				<p class="hint">
					{t!(
						"File names and logical file names stay as they are; logins whose default database it is need theirs changed."
					)}
				</p>
			}
			.into_any(),
			TaskKind::Delete => {
				let offline = !p.online();
				let name = p.name.clone();
				view! {
					{offline
						.then(|| {
							view! {
								<p class="warning">
									{t!("It isn't online: SQL Server leaves its files on disk. Delete them yourself afterwards.")}
								</p>
							}
						})}
					{(engine == Engine::SqlServer && p.last_full.is_none() && p.snapshot_of.is_none())
						.then(|| view! { <p class="warning">{t!("It has never been backed up.")}</p> })}
					{closer(&p)}
					{(engine == Engine::SqlServer)
						.then(|| check(delete_history, t!("Delete its backup and restore history in msdb too")))}
					<label>
						{t!("Type {0} to delete it", 0 = name)}
						<input
							autocomplete="off"
							prop:value=move || typed_name.get()
							on:input=move |ev| typed_name.set(event_target_value(&ev))
						/>
					</label>
				}
				.into_any()
			}
			TaskKind::Shrink => {
				let data_files: Vec<(String, String)> = p
					.files
					.iter()
					.filter(|f| f.kind == "ROWS" || f.kind == "LOG")
					.map(|f| (f.name.clone(), f.kind.clone()))
					.collect();
				let files = data_files.clone();
				let free = match (p.size_mb.as_deref(), p.used_mb.as_deref()) {
					(Some(s), Some(u)) => match (s.parse::<f64>(), u.parse::<f64>()) {
						(Ok(s), Ok(u)) => Some(format!("{:.2} MB", (s - u).max(0.0))),
						_ => None,
					},
					_ => None,
				};
				let all = p.files.clone();
				let empties = move || {
					shrink_file.with(|f| {
						f.as_ref()
							.and_then(|f| all.iter().find(|x| &x.name == f))
							.is_some_and(|x| x.can_empty(&all))
					})
				};
				view! {
					{free.map(|f| view! { <p>{t!("Space available: {0}", 0 = f)}</p> })}
					<label>
						{t!("Shrink")}
						<select on:change=move |ev| {
							let v = event_target_value(&ev);
							shrink_file.set((!v.is_empty()).then_some(v));
						}>
							<option value="">{t!("The whole database")}</option>
							{files
								.into_iter()
								.map(|(name, kind)| {
									let label = format!("{name} ({kind})");
									view! { <option value=name>{label}</option> }
								})
								.collect_view()}
						</select>
					</label>
					<Show
						when=move || shrink_file.with(Option::is_some)
						fallback=move || {
							view! {
								{check(reorganize, t!("Move pages to free more space (slow, fragments indexes)"))}
								<Show when=move || reorganize.get()>
									<label>
										{t!("Leave free (percent)")}
										<input
											inputmode="numeric"
											prop:value=move || free_percent.get()
											on:input=move |ev| free_percent.set(event_target_value(&ev))
										/>
									</label>
								</Show>
							}
						}
					>
						<label>
							{t!("How")}
							<select prop:value=move || file_how.get() on:change=move |ev| file_how.set(event_target_value(&ev))>
								<option value="release" selected=move || file_how.with(|h| h == "release")>
									{t!("Release unused space at the end")}
								</option>
								<option value="target" selected=move || file_how.with(|h| h == "target")>
									{t!("Move pages to reach a size")}
								</option>
								{
									let empties = empties.clone();
									move || {
										empties()
											.then(|| {
												view! {
													<option value="empty" selected=move || file_how.with(|h| h == "empty")>
														{t!("Empty it into the filegroup's other files")}
													</option>
												}
											})
									}
								}
							</select>
						</label>
						<Show when=move || file_how.with(|h| h == "target")>
							<label>
								{t!("Size to reach (MB)")}
								<input
									inputmode="numeric"
									prop:value=move || target_mb.get()
									on:input=move |ev| target_mb.set(event_target_value(&ev))
								/>
							</label>
						</Show>
					</Show>
					<p class="hint">
						{t!(
							"Shrinking moves pages around and fragments indexes; a database that grows back soon gains nothing. A log file shrinks only as far as its active part allows."
						)}
					</p>
				}
					.into_any()
			}
			TaskKind::Detach => {
				let paths: Vec<String> = p.files.iter().map(|f| f.path.clone()).collect();
				view! {
					<p>{t!("Its files stay on the server; note them to attach it again:")}</p>
					<ul class="paths">
						{paths
							.into_iter()
							.map(|path| {
								view! {
									<li class="mono">
										<bdi dir="ltr">{path}</bdi>
									</li>
								}
							})
							.collect_view()}
					</ul>
					{closer(&p)}
					{check(update_statistics, t!("Update statistics first"))}
					{p
						.options
						.auto_update_stats_async
						.then(|| {
							view! {
								<p class="hint">
									{t!(
										"Closing connections turns its asynchronous statistics updates off: turn them on again after attaching it."
									)}
								</p>
							}
						})}
				}
				.into_any()
			}
		};
		let reason = p.blocked(kind);
		view! {
			{reason.map(|r| view! { <p class="warning">{known(r)}</p> })}
			<fieldset class="card" disabled=!can_change || reason.is_some()>
				<legend>{t!("Database")}</legend>
				{facts}
				<div class="form-stack">{fields}</div>
			</fieldset>
		}
		.into_any()
	};

	let heading = move || database.with_value(|d| task_title(kind, d));
	let action = move || match (kind, task()) {
		(TaskKind::OfflineOnline, Some(DatabaseTask::BringOnline)) => t!("Bring online"),
		(TaskKind::OfflineOnline, _) => t!("Take offline"),
		(TaskKind::Rename, _) => t!("Rename"),
		(TaskKind::Delete, _) => t!("Delete"),
		(TaskKind::Shrink, _) => t!("Shrink"),
		(TaskKind::Detach, _) => t!("Detach"),
	};
	view! {
		<div class="page-form login-page database-task" role="form" aria-label=heading>
			<header class="page-head">
				<h2>{heading}</h2>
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
				Some(Ok(p)) => body(p),
			}}
			<footer class="page-actions">
				<button class="flat" on:click=move |_| load()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						let mut problems = if blocked().is_some() { Vec::new() } else { problems() };
						if problems.is_empty() && unconfirmed() {
							problems.push(t!("Type the database's name to delete it.").to_owned());
						}
						status(can_change, sent.get(), problems)
					}}
				</div>
				<Show when=move || can_change>
					<button
						class=move || if matches!(kind, TaskKind::Delete | TaskKind::Detach) { "danger" } else { "primary" }
						disabled=move || script().is_none() || unconfirmed() || sent.get()
						on:click=move |_| to_window(true)
					>
						{action}
					</button>
				</Show>
			</footer>
		</div>
	}
}

/// The file name without its folder and extension (`/d/Shop.mdf` → `Shop`).
fn stem(path: &str) -> String {
	let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
	file.rsplit_once('.').map_or(file, |(s, _)| s).to_owned()
}

/// Attach Database (SSMS: Databases → Attach…): the primary data file, the other files, a name and an owner.
#[component]
#[allow(clippy::too_many_lines, reason = "one page, its fields in order")]
pub(crate) fn AttachView(connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let (server, _) = server_of(connection);
	let server = StoredValue::new(server);
	let name = RwSignal::new(String::new());
	let named = RwSignal::new(false);
	let files = RwSignal::new(Vec::<String>::new());
	let rebuild_log = RwSignal::new(false);
	let owner = RwSignal::new(String::new());
	let sent = RwSignal::new(false);
	// Where the picker starts: the server's default data folder.
	let data_folder = RwSignal::new(None::<String>);
	spawn_local(async move {
		if let Ok(Reply::ServerPaths(p)) = api.call(ServerCall::Paths { connection }).await {
			let _ = data_folder.try_set(p.data);
		}
	});
	// The file picker's start folder while it shows.
	let picking = RwSignal::new(None::<String>);
	let add_button = NodeRef::<leptos::html::Button>::new();
	let attach = move || AttachDatabase {
		name: name.get(),
		files: files.get(),
		rebuild_log: rebuild_log.get(),
		owner: Some(owner.get()).filter(|o| !o.trim().is_empty()),
	};
	Effect::new(move |_| {
		let _ = attach();
		sent.set(false);
	});
	let script = move || {
		let db = attach();
		if !db.problems().is_empty() {
			return None;
		}
		attach_database_script(&db).ok()
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some("master".into()), Some(text));
			return;
		}
		let question = t!("Attach {0}?", 0 = name.get_untracked().trim());
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Attach"), false, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("master".into()),
				text,
				ObjectKind::DatabasesFolder,
			);
			sent.set(true);
		});
	};
	let start = move || {
		files
			.with_untracked(|f| f.first().cloned())
			.and_then(|f| f.rsplit_once(['/', '\\']).map(|(d, _)| d.to_owned()))
			.or_else(|| data_folder.get_untracked())
			.unwrap_or_default()
	};

	view! {
		<div class="page-form login-page database-task" role="form" aria-label=t!("Attach Database")>
			<header class="page-head">
				<h2>{t!("Attach Database")}</h2>
			</header>
			<fieldset class="card" disabled=!can_change>
				<legend>{t!("Files")}</legend>
				<p class="hint">
					{t!(
						"Pick the primary data file (.mdf) first, then its other data files and log files. The service account has to be able to read and write them."
					)}
				</p>
				<ul class="paths">
					<For each=move || files.get().into_iter().enumerate() key=|(i, f)| (*i, f.clone()) let((i, f))>
						<li>
							<bdi class="mono" dir="ltr">
								{f.clone()}
							</bdi>
							<button
								class="ghost"
								aria-label=t!("Remove {0}", 0 = f)
								on:click=move |_| {
									files
										.update(|v| {
											v.remove(i);
										});
									if let Some(b) = add_button.get() {
										let _ = b.focus();
									}
								}
							>
								{t!("Remove")}
							</button>
						</li>
					</For>
				</ul>
				<button class="flat" node_ref=add_button on:click=move |_| picking.set(Some(start()))>
					{icon("folder-open")}
					{move || if files.with(Vec::is_empty) { t!("Pick the .mdf file…") } else { t!("Add a file…") }}
				</button>
				{move || {
					picking
						.get()
						.map(|folder| {
							view! {
								<FilePicker
									connection=connection
									start=folder
									mode=PickMode::DatabaseFile
									on_cancel=Callback::new(move |()| picking.set(None))
									on_pick=Callback::new(move |chosen: String| {
										if !named.get_untracked() && files.with_untracked(Vec::is_empty) {
											name.set(stem(&chosen));
										}
										files.update(|v| v.push(chosen));
										picking.set(None);
									})
								/>
							}
						})
				}}
				<label class="check">
					<input
						type="checkbox"
						prop:checked=move || rebuild_log.get()
						on:change=move |ev| rebuild_log.set(event_target_checked(&ev))
					/>
					{t!("The log file is lost: make a new one (only for a database that was shut down cleanly)")}
				</label>
				<div class="form-grid">
					<label>
						{t!("Attach as")}
						<input
							prop:value=move || name.get()
							on:input=move |ev| {
								name.set(event_target_value(&ev));
								named.set(true);
							}
						/>
					</label>
					<label>
						{t!("Owner (login; empty: you)")}
						<input prop:value=move || owner.get() on:input=move |ev| owner.set(event_target_value(&ev)) />
					</label>
				</div>
				<p class="hint">
					{t!(
						"An attached database comes back with TRUSTWORTHY, Service Broker and cross-database chaining off. Files from an untrusted source can hold harmful code: run DBCC CHECKDB before using it."
					)}
				</p>
			</fieldset>
			<footer class="page-actions">
				<button class="flat" disabled=move || script().is_none() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || status(can_change, sent.get(), attach().problems().iter().map(|p| known(p)).collect())}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=move || script().is_none() || sent.get() on:click=move |_| to_window(true)>
						{t!("Attach")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
