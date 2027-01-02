//! Database Properties (SSMS: a database's Properties dialog): its state, size and last backups, its files, and its
//! options, owner, recovery model and compatibility level. Changes become `ALTER DATABASE` statements for only what
//! changed, opened as a script or run in a query window from master (Azure SQL Database: the database itself).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::database::{
	CaptureMode, DatabaseOptions, DatabaseOptionsChange, DatabaseProperties, DelayedDurability, PageVerify,
	QUERY_STORE_INTERVALS, QueryStoreMode, RecoveryModel, RetentionUnit, UserAccess,
};
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::database::{database_options_script, files_script};

use crate::features::admin::database_files::{FileRow, GroupRow, files_change, rows_of};
use ssmw_ui_kit::{Question, icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The page's heading (and tab title).
pub(crate) fn database_title(database: &str) -> String {
	t!("Database Properties · {0}", 0 = database)
}

type ReadOption = fn(&DatabaseOptions) -> bool;
type WriteOption = fn(&mut DatabaseOptions, bool);

/// The on / off options in the order the page lists them, with whether Azure SQL Database lets them change.
fn switches() -> [(&'static str, ReadOption, WriteOption, bool); 18] {
	[
		(t!("Auto close"), |o| o.auto_close, |o, v| o.auto_close = v, false),
		(t!("Auto shrink"), |o| o.auto_shrink, |o, v| o.auto_shrink = v, true),
		(
			t!("Auto create statistics"),
			|o| o.auto_create_stats,
			|o, v| o.auto_create_stats = v,
			true,
		),
		(
			t!("Incremental statistics"),
			|o| o.auto_create_stats_incremental,
			|o, v| o.auto_create_stats_incremental = v,
			true,
		),
		(
			t!("Auto update statistics"),
			|o| o.auto_update_stats,
			|o, v| o.auto_update_stats = v,
			true,
		),
		(
			t!("Update statistics asynchronously"),
			|o| o.auto_update_stats_async,
			|o, v| o.auto_update_stats_async = v,
			true,
		),
		(
			t!("Read committed snapshot"),
			|o| o.read_committed_snapshot,
			|o, v| o.read_committed_snapshot = v,
			true,
		),
		(
			t!("Allow snapshot isolation"),
			|o| o.snapshot_isolation,
			|o, v| o.snapshot_isolation = v,
			true,
		),
		(
			t!("ANSI NULL default"),
			|o| o.ansi_null_default,
			|o, v| o.ansi_null_default = v,
			true,
		),
		(t!("ANSI NULLS"), |o| o.ansi_nulls, |o, v| o.ansi_nulls = v, true),
		(t!("ANSI padding"), |o| o.ansi_padding, |o, v| o.ansi_padding = v, true),
		(
			t!("ANSI warnings"),
			|o| o.ansi_warnings,
			|o, v| o.ansi_warnings = v,
			true,
		),
		(t!("Arithmetic abort"), |o| o.arithabort, |o, v| o.arithabort = v, true),
		(
			t!("Concatenating NULL yields NULL"),
			|o| o.concat_null_yields_null,
			|o, v| o.concat_null_yields_null = v,
			true,
		),
		(
			t!("Numeric round-abort"),
			|o| o.numeric_roundabort,
			|o, v| o.numeric_roundabort = v,
			true,
		),
		(
			t!("Quoted identifiers"),
			|o| o.quoted_identifier,
			|o, v| o.quoted_identifier = v,
			true,
		),
		(
			t!("Recursive triggers"),
			|o| o.recursive_triggers,
			|o, v| o.recursive_triggers = v,
			true,
		),
		(
			t!("Close cursors on commit"),
			|o| o.cursor_close_on_commit,
			|o, v| o.cursor_close_on_commit = v,
			true,
		),
	]
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn DatabaseView(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let (server, engine, major) = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((String::new(), Engine::SqlServer, 16), |s| {
				(s.name.clone(), s.info.engine, s.info.major_version)
			})
	});
	let azure_db = engine == Engine::AzureSqlDatabase;
	// Azure SQL Database and Managed Instance both keep the recovery model, page verify, access, read-only and auto
	// close to themselves.
	let managed = azure_db || engine == Engine::AzureSqlManagedInstance;
	let server = StoredValue::new(server);
	let database = StoredValue::new(database);
	let form = RwSignal::new(None::<Result<DatabaseProperties, String>>);
	let after = RwSignal::new(DatabaseOptions::default());
	let close_connections = RwSignal::new(false);
	// The target recovery time as typed (a half-typed number doesn't jump back).
	let recovery_time = RwSignal::new(String::new());
	// Sent to a query window: Apply waits for a reload or a new edit.
	let applied = RwSignal::new(false);
	// Number fields whose text isn't a whole number (their label).
	let bad_numbers = RwSignal::new(Vec::<&'static str>::new());
	// The Files and Filegroups sections as edited.
	let file_rows = RwSignal::new(Vec::<FileRow>::new());
	let group_rows = RwSignal::new(Vec::<GroupRow>::new());
	let busy = RwSignal::new(false);
	let load = move || {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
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
			if let Ok(p) = &loaded {
				let _ = after.try_set(p.options.clone());
				let (files, groups) = rows_of(p);
				let _ = file_rows.try_set(files);
				let _ = group_rows.try_set(groups);
				let _ = recovery_time.try_set(p.options.target_recovery_seconds.to_string());
				let _ = close_connections.try_set(false);
				let _ = applied.try_set(false);
				let _ = bad_numbers.try_set(Vec::new());
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();

	let change = move || {
		form.with(|f| match f {
			Some(Ok(p)) => Some(DatabaseOptionsChange {
				database: p.name.clone(),
				before: p.options.clone(),
				after: after.get(),
				close_connections: close_connections.get(),
			}),
			_ => None,
		})
	};
	let files = move || {
		form.with(|f| match f {
			Some(Ok(p)) => Some(files_change(
				&p.name,
				&file_rows.get(),
				&group_rows.get(),
				engine == Engine::SqlServer,
				close_connections.get(),
				p.options.access,
			)),
			_ => None,
		})
	};
	let file_problems = move || {
		form.with(|f| match f {
			Some(Ok(p)) => files().map(|c| c.problems(&p.files, &p.filegroups)).unwrap_or_default(),
			_ => Vec::new(),
		})
	};
	let script = move || {
		let change = change()?;
		if !change.problems().is_empty() || !file_problems().is_empty() || !bad_numbers.with(Vec::is_empty) {
			return None;
		}
		let options = database_options_script(&change).ok()?;
		let files = files_script(&files()?).ok()?;
		// One XACT_ABORT for both.
		let both = match (options.is_empty(), files.is_empty()) {
			(true, true) => return None,
			(false, true) => options,
			(true, false) => files,
			// Files first: the options may end by making the database read-only or single-user.
			(false, false) => files + options.trim_start_matches("SET XACT_ABORT ON;\n"),
		};
		Some(both)
	};
	let problems = move || {
		let mut out = change().map(|c| c.problems()).unwrap_or_default();
		out.extend(file_problems());
		out.extend(
			bad_numbers
				.get()
				.into_iter()
				.map(|l| t!("{0}: give a whole number.", 0 = l)),
		);
		// SQL Server keeps change tracking on while a table tracks its changes.
		let tracked = form.with(|f| match f {
			Some(Ok(p)) => p.tracked_tables.unwrap_or_default(),
			_ => 0,
		});
		let turning_off = change().is_some_and(|c| {
			c.before.change_tracking.is_some_and(|b| b.on) && c.after.change_tracking.is_some_and(|a| !a.on)
		});
		if turning_off && tracked > 0 {
			out.push(t!("Turn change tracking off on its {0} tables first.", 0 = tracked));
		}
		out
	};
	// Azure SQL Database runs ALTER DATABASE in the database itself; elsewhere from master.
	let home = move || {
		if azure_db {
			database.get_value()
		} else {
			"master".to_owned()
		}
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some(home()), Some(text));
			return;
		}
		let closing = close_connections.get_untracked();
		let question = if closing {
			t!(
				"Change {0}, rolling back the work of everyone else using it?",
				0 = database.get_value()
			)
		} else {
			t!("Change {0}?", 0 = database.get_value())
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), closing, move || {
			docs.open_query_and_run(connection, server.get_value(), Some(home()), text);
			applied.set(true);
		});
	};
	// A new edit after Apply makes a new change to apply.
	Effect::new(move |_| {
		after.track();
		file_rows.track();
		group_rows.track();
		applied.set(false);
	});

	let switch = move |(label, get, set, on_azure): (&'static str, ReadOption, WriteOption, bool), locked: bool| {
		let azure_keeps = managed && !on_azure;
		// Incremental statistics only mean something while statistics are created automatically.
		let incremental = label == t!("Incremental statistics");
		let disabled = move || locked || azure_keeps || (incremental && !after.with(|o| o.auto_create_stats));
		let title = azure_keeps.then(|| t!("Azure doesn't let this change."));
		view! {
			<label class="check" title=title>
				<input
					type="checkbox"
					disabled=disabled
					prop:checked=move || after.with(get)
					on:change=move |ev| {
						let on = event_target_checked(&ev);
						after.update(|o| set(o, on));
					}
				/>
				{label}
			</label>
		}
	};

	// A whole-number field kept as typed (a half-typed number doesn't jump back); a field that isn't a number counts 0.
	let number = move |label: &'static str,
	                   get: fn(&DatabaseOptions) -> Option<u32>,
	                   put: fn(&mut DatabaseOptions, u32),
	                   disabled: Signal<bool>| {
		let text = RwSignal::new(after.with_untracked(get).map(|n| n.to_string()).unwrap_or_default());
		view! {
			<label>
				{label}
				<input
					class="number"
					inputmode="numeric"
					disabled=disabled
					prop:value=move || text.get()
					on:input=move |ev| {
						let typed = event_target_value(&ev);
						let parsed = typed.trim().parse().ok();
						bad_numbers
							.update(|b| {
								b.retain(|l| *l != label);
								if parsed.is_none() {
									b.push(label);
								}
							});
						text.set(typed);
						after.update(|o| put(o, parsed.unwrap_or(0)));
					}
				/>
			</label>
		}
	};

	let sections = move |p: DatabaseProperties| {
		let online = p.online();
		// master and tempdb keep their options (SQL Server refuses most changes there).
		let locked = !can_change || !online || p.snapshot_of.is_some() || p.database_id <= 2;
		let pinned = p.pinned();
		let before = p.options.clone();
		let mut logins = p.logins.clone();
		if let Some(owner) = &before.owner
			&& !logins.contains(owner)
		{
			logins.insert(0, owner.clone());
		}
		let mut compat = crate::features::admin::new_database::levels(major, engine);
		if !compat.contains(&before.compatibility) {
			compat.push(before.compatibility);
		}
		let space = match (p.size_mb.as_deref(), p.used_mb.as_deref()) {
			(Some(size), Some(used)) => match (size.parse::<f64>(), used.parse::<f64>()) {
				(Ok(s), Ok(u)) => Some(format!("{:.2} MB", (s - u).max(0.0))),
				_ => None,
			},
			_ => None,
		};
		let fact = |label: &'static str, value: Option<String>| {
			value.map(|v| {
				view! {
					<dt>{label}</dt>
					<dd>{v}</dd>
				}
			})
		};
		let never = || t!("Never").to_owned();
		let files = p.files.clone();
		view! {
			{(!online)
				.then(|| {
					view! {
						<p class="hint">{t!("It is {0}: its options can be changed once it is online.", 0 = p.state.clone())}</p>
					}
				})}
			{p
				.snapshot_of
				.clone()
				.map(|source| {
					view! { <p class="hint">{t!("This is a database snapshot of {0}: it can't be changed.", 0 = source)}</p> }
				})}
			{pinned
				.map(|reason| {
					view! {
						<p class="hint">
							{known(reason)} " " {t!("Its recovery model, access and read-only state stay as they are.")}
						</p>
					}
				})}
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<dl class="properties-list">
					<dt>{t!("Status")}</dt>
					<dd>{p.state.clone()}</dd>
					{fact(t!("Created (UTC)"), p.created.clone())}
					{fact(t!("Size"), p.size_mb.clone().map(|s| format!("{s} MB")))}
					{fact(t!("Space available"), space)}
					{fact(t!("Collation"), p.collation.clone())}
					{fact(t!("Other sessions"), p.sessions.map(|n| n.to_string()))}
					{(!managed)
						.then(|| {
							view! {
								<dt>{t!("Last full backup")}</dt>
								<dd>{p.last_full.clone().unwrap_or_else(never)}</dd>
								<dt>{t!("Last differential backup")}</dt>
								<dd>{p.last_diff.clone().unwrap_or_else(never)}</dd>
								<dt>{t!("Last log backup")}</dt>
								<dd>{p.last_log.clone().unwrap_or_else(never)}</dd>
							}
						})}
				</dl>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Options")}</legend>
				<div class="form-grid">
					<label>
						{t!("Owner")}
						<select
							disabled=locked || azure_db
							title=azure_db.then(|| t!("On Azure SQL Database, change the owner from master."))
							on:change=move |ev| {
								let v = event_target_value(&ev);
								after.update(|o| o.owner = Some(v));
							}
						>
							{before
								.owner
								.is_none()
								.then(|| {
									view! {
										<option value="" disabled=true selected=true>
											{t!("(orphaned: its login is gone)")}
										</option>
									}
								})}
							{logins
								.into_iter()
								.map(|l| {
									let value = l.clone();
									let shown = l.clone();
									view! {
										<option value=value selected=move || after.with(|o| o.owner.as_deref() == Some(&l))>
											{shown}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<Show when=move || !managed>
						<label>
							{t!("Recovery model")}
							<select
								disabled=locked || pinned.is_some()
								on:change=move |ev| {
									let v = RecoveryModel::from_keyword(&event_target_value(&ev));
									after.update(|o| o.recovery = v);
								}
							>
								{[
									(RecoveryModel::Full, t!("Full")),
									(RecoveryModel::BulkLogged, t!("Bulk-logged")),
									(RecoveryModel::Simple, t!("Simple")),
								]
									.into_iter()
									.map(|(r, label)| {
										view! {
											<option value=r.keyword() selected=move || after.with(|o| o.recovery == Some(r))>
												{label}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
					</Show>
					<label>
						{t!("Compatibility level")}
						<select
							disabled=locked
							on:change=move |ev| {
								if let Ok(level) = event_target_value(&ev).parse() {
									after.update(|o| o.compatibility = level);
								}
							}
						>
							{compat
								.into_iter()
								.map(|l| {
									view! {
										<option value=l.to_string() selected=move || after.with(|o| o.compatibility == l)>
											{l.to_string()}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<Show when=move || !managed>
						<label>
							{t!("Page verify")}
							<select
								disabled=locked
								on:change=move |ev| {
									let v = PageVerify::from_keyword(&event_target_value(&ev));
									after.update(|o| o.page_verify = v);
								}
							>
								{[PageVerify::Checksum, PageVerify::TornPageDetection, PageVerify::None]
									.into_iter()
									.map(|v| {
										view! {
											<option value=v.keyword() selected=move || after.with(|o| o.page_verify == v)>
												{v.keyword()}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
						<label>
							{t!("Restrict access")}
							<select
								disabled=locked || pinned.is_some()
								on:change=move |ev| {
									let v = UserAccess::from_keyword(&event_target_value(&ev));
									after.update(|o| o.access = v);
								}
							>
								{[UserAccess::Multi, UserAccess::Single, UserAccess::Restricted]
									.into_iter()
									.map(|v| {
										view! {
											<option value=v.keyword() selected=move || after.with(|o| o.access == v)>
												{v.keyword()}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
					</Show>
					<Show when=move || !azure_db>
						<label>
							{t!("Target recovery time (seconds)")}
							<input
								class="number"
								disabled=locked
								inputmode="numeric"
								prop:value=move || recovery_time.get()
								on:input=move |ev| {
									let text = event_target_value(&ev);
									let v = text.trim().parse().unwrap_or(-1);
									recovery_time.set(text);
									after.update(|o| o.target_recovery_seconds = v);
								}
							/>
						</label>
					</Show>
					<label>
						{t!("Delayed durability")}
						<select
							disabled=locked
							on:change=move |ev| {
								let v = DelayedDurability::from_keyword(&event_target_value(&ev));
								after.update(|o| o.delayed_durability = v);
							}
						>
							{[DelayedDurability::Disabled, DelayedDurability::Allowed, DelayedDurability::Forced]
								.into_iter()
								.map(|v| {
									view! {
										<option value=v.keyword() selected=move || after.with(|o| o.delayed_durability == v)>
											{v.keyword()}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
				</div>
				<div class="checks role-checks">
					{switches().into_iter().map(|s| switch(s, locked)).collect_view()}
					{switch(
						(t!("Default cursor is local"), |o| o.cursor_default_local, |o, v| o.cursor_default_local = v, false),
						locked,
					)}
					{switch(
						(t!("Forced parameterization"), |o| o.parameterization_forced, |o, v| o.parameterization_forced = v, true),
						locked,
					)}
					{(!azure_db)
						.then(|| { switch((t!("Contained (partial)"), |o| o.contained, |o, v| o.contained = v, true), locked) })}
					{(!managed)
						.then(|| {
							switch((t!("Read-only"), |o| o.read_only, |o, v| o.read_only = v, false), locked || pinned.is_some())
						})}
				</div>
			</fieldset>
			{p
				.options
				.change_tracking
				.map(|_| {
					let off = Signal::derive(move || { locked || !after.with(|o| o.change_tracking.is_some_and(|c| c.on)) });
					let tracked = p.tracked_tables;
					view! {
						<fieldset class="card">
							<legend>{t!("Change Tracking")}</legend>
							<div class="form-grid">
								<label class="check">
									<input
										type="checkbox"
										disabled=locked
										prop:checked=move || after.with(|o| o.change_tracking.is_some_and(|c| c.on))
										on:change=move |ev| {
											let on = event_target_checked(&ev);
											after
												.update(|o| {
													if let Some(c) = o.change_tracking.as_mut() {
														c.on = on;
													}
												});
										}
									/>
									{t!("Track changes")}
								</label>
								{number(
									t!("Keep changes for"),
									|o| o.change_tracking.map(|c| c.retention),
									|o, n| {
										if let Some(c) = o.change_tracking.as_mut() {
											c.retention = n;
										}
									},
									off,
								)}
								<label>
									{t!("Unit")}
									<select
										disabled=off
										on:change=move |ev| {
											let unit = RetentionUnit::from_keyword(&event_target_value(&ev));
											after
												.update(|o| {
													if let Some(c) = o.change_tracking.as_mut() {
														c.unit = unit;
													}
												});
										}
									>
										{[
											(RetentionUnit::Minutes, t!("Minutes")),
											(RetentionUnit::Hours, t!("Hours")),
											(RetentionUnit::Days, t!("Days")),
										]
											.into_iter()
											.map(|(u, label)| {
												view! {
													<option
														value=u.keyword()
														selected=move || after.with(|o| o.change_tracking.is_some_and(|c| c.unit == u))
													>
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
										disabled=off
										prop:checked=move || after.with(|o| o.change_tracking.is_some_and(|c| c.auto_cleanup))
										on:change=move |ev| {
											let on = event_target_checked(&ev);
											after
												.update(|o| {
													if let Some(c) = o.change_tracking.as_mut() {
														c.auto_cleanup = on;
													}
												});
										}
									/>
									{t!("Clean up automatically")}
								</label>
							</div>
							{tracked
								.filter(|n| *n > 0)
								.map(|n| view! { <p class="hint">{t!("{0} tables track their changes.", 0 = n)}</p> })}
						</fieldset>
					}
				})}
			{p
				.options
				.query_store
				.map(|before_qs| {
					let off = Signal::derive(move || {
						locked || after.with(|o| o.query_store.is_none_or(|q| q.mode == QueryStoreMode::Off))
					});
					let actual = p.query_store_actual.clone();
					let used = p.query_store_used_mb;
					let custom = before_qs.capture == CaptureMode::Custom;
					let other = before_qs.mode == QueryStoreMode::Other;
					let mode_of = |m: QueryStoreMode| match m {
						QueryStoreMode::Off => "off",
						QueryStoreMode::ReadOnly => "read_only",
						QueryStoreMode::ReadWrite => "read_write",
						QueryStoreMode::Other => "other",
					};
					view! {
						<fieldset class="card">
							<legend>{t!("Query Store")}</legend>
							{actual
								.filter(|a| {
									let desired = match before_qs.mode {
										QueryStoreMode::Off => "OFF",
										QueryStoreMode::ReadOnly => "READ_ONLY",
										QueryStoreMode::ReadWrite => "READ_WRITE",
										QueryStoreMode::Other => a.as_str(),
									};
									a != desired
								})
								.map(|a| {
									view! {
										<p class="warning">
											{t!("Query Store is {0} now, not as set (it turns read-only when full).", 0 = a)}
										</p>
									}
								})}
							{used
								.map(|u| {
									view! { <p class="hint">{t!("Uses {0} of {1} MB.", 0 = u, 1 = before_qs.max_size_mb)}</p> }
								})}
							<div class="form-grid">
								<label>
									{t!("Operation mode")}
									<select
										disabled=locked || other
										title=other.then(|| t!("This mode is changed in a query window."))
										on:change=move |ev| {
											let mode = match event_target_value(&ev).as_str() {
												"off" => QueryStoreMode::Off,
												"read_only" => QueryStoreMode::ReadOnly,
												_ => QueryStoreMode::ReadWrite,
											};
											after
												.update(|o| {
													if let Some(q) = o.query_store.as_mut() {
														q.mode = mode;
													}
												});
										}
									>
										{[
											(QueryStoreMode::Off, t!("Off")),
											(QueryStoreMode::ReadOnly, t!("Read only")),
											(QueryStoreMode::ReadWrite, t!("Read write")),
										]
											.into_iter()
											.filter(|(m, _)| !(azure_db && *m == QueryStoreMode::Off))
											.chain(other.then_some((QueryStoreMode::Other, t!("Other (as SQL Server has it)"))))
											.map(|(m, label)| {
												view! {
													<option
														value=mode_of(m)
														selected=move || after.with(|o| o.query_store.is_some_and(|q| q.mode == m))
													>
														{label}
													</option>
												}
											})
											.collect_view()}
									</select>
								</label>
								<label>
									{t!("Capture")}
									<select
										disabled=Signal::derive(move || off.get() || custom)
										title=custom.then(|| t!("A custom capture policy is changed in a query window."))
										on:change=move |ev| {
											let capture = CaptureMode::from_keyword(&event_target_value(&ev));
											after
												.update(|o| {
													if let Some(q) = o.query_store.as_mut() {
														q.capture = capture;
													}
												});
										}
									>
										{[CaptureMode::All, CaptureMode::Auto, CaptureMode::None]
											.into_iter()
											.chain(custom.then_some(CaptureMode::Custom))
											.map(|c| {
												view! {
													<option
														value=c.keyword()
														selected=move || after.with(|o| o.query_store.is_some_and(|q| q.capture == c))
													>
														{c.keyword()}
													</option>
												}
											})
											.collect_view()}
									</select>
								</label>
								{number(
									t!("Maximum size (MB)"),
									|o| o.query_store.map(|q| q.max_size_mb),
									|o, n| {
										if let Some(q) = o.query_store.as_mut() {
											q.max_size_mb = n;
										}
									},
									off,
								)}
								{number(
									t!("Write to disk every (seconds)"),
									|o| o.query_store.map(|q| q.flush_seconds),
									|o, n| {
										if let Some(q) = o.query_store.as_mut() {
											q.flush_seconds = n;
										}
									},
									off,
								)}
								<label>
									{t!("Statistics interval (minutes)")}
									<select
										disabled=off
										on:change=move |ev| {
											let minutes = event_target_value(&ev).parse().unwrap_or(60);
											after
												.update(|o| {
													if let Some(q) = o.query_store.as_mut() {
														q.interval_minutes = minutes;
													}
												});
										}
									>
										{QUERY_STORE_INTERVALS
											.into_iter()
											.map(|m| {
												view! {
													<option
														value=m.to_string()
														selected=move || after.with(|o| o.query_store.is_some_and(|q| q.interval_minutes == m))
													>
														{m.to_string()}
													</option>
												}
											})
											.collect_view()}
									</select>
								</label>
								{number(
									t!("Keep queries for (days)"),
									|o| o.query_store.map(|q| q.stale_days),
									|o, n| {
										if let Some(q) = o.query_store.as_mut() {
											q.stale_days = n;
										}
									},
									off,
								)}
								{number(
									t!("Plans per query"),
									|o| o.query_store.map(|q| q.max_plans),
									|o, n| {
										if let Some(q) = o.query_store.as_mut() {
											q.max_plans = n;
										}
									},
									off,
								)}
								<label class="check">
									<input
										type="checkbox"
										disabled=off
										prop:checked=move || after.with(|o| o.query_store.is_some_and(|q| q.size_cleanup))
										on:change=move |ev| {
											let on = event_target_checked(&ev);
											after
												.update(|o| {
													if let Some(q) = o.query_store.as_mut() {
														q.size_cleanup = on;
													}
												});
										}
									/>
									{t!("Clean up when nearly full")}
								</label>
								{before_qs
									.wait_stats
									.map(|_| {
										view! {
											<label class="check">
												<input
													type="checkbox"
													disabled=off
													prop:checked=move || {
														after.with(|o| o.query_store.is_some_and(|q| q.wait_stats == Some(true)))
													}
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														after
															.update(|o| {
																if let Some(q) = o.query_store.as_mut() {
																	q.wait_stats = Some(on);
																}
															});
													}
												/>
												{t!("Capture wait statistics")}
											</label>
										}
									})}
							</div>
						</fieldset>
					}
				})}
			{crate::features::admin::database_files::files_cards(
				file_rows,
				group_rows,
				if azure_db {
					Some(t!("Azure SQL Database places and sizes its files itself.").to_owned())
				} else if !online || p.options.read_only {
					Some(t!("Files change only while the database is online and read-write.").to_owned())
				} else if locked {
					Some(t!("Files can't be changed here.").to_owned())
				} else {
					None
				},
				engine,
				&files,
			)}
		}
		.into_any()
	};

	// What the pending change needs said before it runs.
	let warnings = move || {
		let Some(c) = change() else { return Vec::new() };
		let (b, a) = (&c.before, &c.after);
		let mut out = Vec::new();
		if b.recovery == Some(RecoveryModel::Full) && a.recovery.is_some_and(|r| r != RecoveryModel::Full) {
			out.push(t!(
				"Leaving full recovery breaks the log backup chain: point-in-time restores stop here."
			));
		}
		if b.recovery != Some(RecoveryModel::Full) && a.recovery == Some(RecoveryModel::Full) {
			out.push(t!("Take a full backup after this: log backups start from one."));
		}
		// A filegroup made read-only or read-write, or grown all together, needs it too.
		let filegroups = files().is_some_and(|f| {
			f.filegroups
				.iter()
				.any(|g| !g.add && (g.read_only.is_some() || g.autogrow_all.is_some()))
		});
		let exclusive = (a.read_committed_snapshot != b.read_committed_snapshot)
			|| (a.read_only != b.read_only)
			|| (a.access != b.access)
			|| (a.contained != b.contained)
			|| filegroups;
		if exclusive && !c.close_connections {
			out.push(t!(
				"This change needs the database to itself: it fails while others use it, unless existing connections are closed."
			));
		}
		if a.compatibility != b.compatibility {
			out.push(t!(
				"A new compatibility level clears the database's cached plans; queries may plan differently."
			));
		}
		out
	};

	view! {
		<div
			class="page-form login-page database-page"
			role="form"
			aria-label=move || database.with_value(|d| database_title(d))
		>
			<header class="page-head">
				<h2>{move || database.with_value(|d| database_title(d))}</h2>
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
				Some(Ok(p)) => sections(p),
			}}
			<footer class="page-actions">
				<button
					class="flat"
					aria-busy=move || busy.get().then_some("true")
					on:click=move |_| {
						let reload = move || {
							form.set(None);
							load();
						};
						if script().is_some() && !applied.get_untracked() {
							confirm.ask(Question::new(t!("Discard the changes not applied yet?"), t!("Refresh")), reload);
						} else {
							reload();
						}
					}
				>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing a database needs an operator.")}</p> }.into_any());
						}
						let problems = problems();
						if !problems.is_empty() {
							return Some(
								view! {
									<div role="alert">
										<ul class="problems">
											{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
										</ul>
									</div>
								}
									.into_any(),
							);
						}
						if applied.get() {
							return Some(
								view! { <p class="hint">{t!("Running in a query window: Refresh to see the result.")}</p> }.into_any(),
							);
						}
						let warnings = warnings();
						(!warnings.is_empty())
							.then(|| warnings.into_iter().map(|w| view! { <p class="warning">{w}</p> }).collect_view().into_any())
					}}
				</div>
				<Show when=move || can_change>
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || close_connections.get()
							on:change=move |ev| close_connections.set(event_target_checked(&ev))
						/>
						{t!("Close existing connections")}
					</label>
					<button
						class="primary"
						disabled=move || script().is_none() || applied.get()
						on:click=move |_| to_window(true)
					>
						{t!("Apply")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
