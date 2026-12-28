//! A query window: its own connection, the editor, results and messages, like an SSMS query tab.

use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::metadata::DatabaseMetadata;
use ssmw_domain::objects::{NodeState, ObjectKind, ObjectRef};
use ssmw_domain::query::{ExecBatch, ExecSummary, QueryEvent, QueryOptions, ServerMessage};
use ssmw_protocol::{CallId, ConnectionId, DiagnosticsCall, ExplorerCall, QueryCall, QueryId, Reply};
use ssmw_tsql::{OnError, SplitMode, SplitOptions, split_batches};
use ssmw_ui_kit::{Dialog, Question, icon};

use crate::connection::{OnEvent, use_link};
use crate::documents::{RunStep, use_documents};
use crate::features::query::drafts;
use crate::features::query::editor::{EditorApi, QueryEditor};
use crate::features::query::options::{WindowOptions, script};
use crate::features::query::results::{Grid, ResultActions, ResultGrid, results_text, rows_text, thousands};
use crate::features::query::steps::Stepping;
use crate::files::parts_of;
use crate::notices::{self, Kind};
use crate::open_files::{Opened, use_open_files};
use crate::platform::{DiskFile, Saved};
use crate::window_handle::{Action, Output, WindowHandle};
use crate::workspace::use_open_servers;

/// What a query window starts with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Start {
	/// The server's name.
	pub(crate) server: String,
	pub(crate) database: Option<String>,
	/// The script, when it isn't what `file` says.
	pub(crate) text: Option<String>,
	pub(crate) file: Option<Arc<Opened>>,
	/// Run the script once connected.
	pub(crate) run: bool,
	/// Run it in these parts, asking before each one after the first.
	pub(crate) steps: Vec<RunStep>,
	/// The Object Explorer folder reloaded once the first run ends.
	pub(crate) reload: Option<ssmw_domain::objects::ObjectKind>,
}

/// One line on the Messages tab.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
	Info(String),
	/// `line` is the one-based editor line it points at (click to go there).
	Error {
		header: String,
		text: String,
		line: Option<u32>,
	},
}

/// The editor line a message points at, when it is in the batch itself (not inside a procedure).
pub(super) fn editor_line(m: &ServerMessage, start_line: u32) -> Option<u32> {
	m.procedure.is_none().then_some(m.line?).map(|line| start_line + line)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
	Results,
	Messages,
	Plan,
	/// Live Query Statistics: the running plan with its counters so far.
	Live,
	/// `geometry` / `geography` values drawn.
	Spatial,
	/// Include Client Statistics: the last runs' numbers.
	ClientStats,
}

/// Where a window's connection stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Session {
	Opening,
	Open { query: QueryId, spid: i32 },
	Failed(String),
}

/// Waits without blocking the page.
async fn pause(ms: u64) {
	let (tx, rx) = futures_channel::oneshot::channel::<()>();
	set_timeout(
		move || {
			let _ = tx.send(());
		},
		std::time::Duration::from_millis(ms),
	);
	let _ = rx.await;
}

/// The parts of a query window that change when it catches up after a reconnect.
#[derive(Clone, Copy)]
struct WindowSignals {
	lines: RwSignal<Vec<Line>>,
	pane: RwSignal<Pane>,
	detached: RwSignal<bool>,
	busy: RwSignal<bool>,
	current_db: RwSignal<String>,
	open_transactions: RwSignal<std::collections::HashMap<u32, u32>>,
}

/// After a reconnect that kept the window's connection: finds out whether its script is still running (it went
/// on while nobody listened), follows it until it ends, and brings the window's database and open transactions up
/// to date.
async fn catch_up(api: crate::connection::Api, query: QueryId, doc: u32, w: WindowSignals) {
	let mut told = false;
	loop {
		match api.call(QueryCall::State { query }).await {
			Ok(Reply::QueryState(state)) if state.running => {
				if !told {
					told = true;
					let _ = w.lines.try_update(|l| {
						l.push(Line::Info(
							t!("The connection to SSMW was interrupted. The script is still running on the server; what it returned meanwhile was not received. Cancel stops it.").into(),
						));
					});
					let _ = w.pane.try_set(Pane::Messages);
				}
				// `Some` back means the signal is gone: the window closed.
				if w.detached.try_set(true).is_some() || w.busy.try_set(true).is_some() {
					return;
				}
				pause(2_000).await;
			}
			Ok(Reply::QueryState(state)) => {
				let _ = w.detached.try_set(false);
				let _ = w.busy.try_set(false);
				let open = state.open_transactions.unwrap_or(0);
				let _ = w.open_transactions.try_update(|m| {
					m.insert(doc, open);
				});
				if !state.database.is_empty() {
					let _ = w.current_db.try_set(state.database);
				}
				if told {
					let _ = w.lines.try_update(|l| {
						l.push(Line::Info(t!(
							"The script finished on the server. Open transactions: {open}.",
							open = open
						)));
					});
				}
				return;
			}
			// The window's connection didn't survive after all; its next run says so.
			Ok(_) | Err(_) => {
				let _ = w.detached.try_set(false);
				let _ = w.busy.try_set(false);
				return;
			}
		}
	}
}

pub(super) fn plural_rows(n: u64) -> String {
	format!("({n} row{} affected)", if n == 1 { "" } else { "s" })
}

/// `Msg 8134, Level 16, State 1, Line 5` with the line mapped to the editor.
pub(super) fn error_header(m: &ServerMessage, start_line: u32) -> String {
	let mut header = format!("Msg {}, Level {}, State {}", m.number, m.class, m.state);
	if let Some(p) = &m.procedure {
		let _ = write!(header, ", Procedure {p}");
	}
	if let Some(line) = m.line {
		let line = if m.procedure.is_some() { line } else { start_line + line };
		let _ = write!(header, ", Line {line}");
	}
	header
}

/// `00:01:07.214`.
fn clock(ms: u64) -> String {
	let seconds = ms / 1000;
	format!(
		"{:02}:{:02}:{:02}.{:03}",
		seconds / 3600,
		seconds / 60 % 60,
		seconds % 60,
		ms % 1000
	)
}

/// `4 s`, `2 min 5 s`: how long a run has been going.
fn so_far(seconds: u64) -> String {
	if seconds < 60 {
		t!("{seconds} s", seconds = seconds)
	} else {
		t!("{0} min {1} s", 0 = seconds / 60, 1 = seconds % 60)
	}
}

/// SSMS's Alt+F1 query shortcut: `sp_help` on the selected name, quoted as a string so `schema.name` works too.
fn sp_help(selected: &str) -> String {
	let name = selected.trim();
	if name.is_empty() {
		"EXEC sp_help;".to_owned()
	} else {
		format!("EXEC sp_help N'{}';", name.replace('\'', "''"))
	}
}

#[component]
pub(crate) fn QueryWindow(doc: u32, connection: ConnectionId, start: Start) -> impl IntoView {
	let Start {
		server,
		database,
		text,
		file: start_file,
		run: autorun,
		steps,
		reload,
	} = start;
	let reload_after = StoredValue::new(reload);
	let explorer = use_context::<crate::features::explorer::tree::ExplorerReload>();
	// A script run a step at a time (a restore, "ask before each backup set"): how far it got.
	let stepping = Stepping::new(steps);
	let api = use_link();
	let docs = use_documents();
	let start_script = start_file.as_ref().filter(|f| !f.is_plan());
	let on_disk = start_script.map(|f| f.text.clone());
	let initial = text.or_else(|| on_disk.clone()).unwrap_or_default();
	if on_disk.as_ref().is_some_and(|t| *t != initial) {
		docs.set_unsaved(doc, true);
	}
	// The text as last saved (or opened): a window that differs from it is marked on its tab.
	let saved_text = StoredValue::new(on_disk.unwrap_or_else(|| initial.clone()));
	// The file it is saved to again, and how that is written.
	let place = RwSignal::new(start_script.and_then(|f| f.place.clone()));
	let form = StoredValue::new(start_script.map(|f| f.form).unwrap_or_default());
	// Another program changed the file: which change, and the one the user knows of.
	let newer = RwSignal::new(start_script.filter(|f| f.newer).map(|_| String::new()));
	let known_change = StoredValue::new(None::<String>);
	let open_servers_for_drafts = use_open_servers();
	let session = RwSignal::new(Session::Opening);
	let current_db = RwSignal::new(database.clone().unwrap_or_default());
	let grids = RwSignal::new(Vec::<Grid>::new());
	let lines = RwSignal::new(Vec::<Line>::new());
	let pane = RwSignal::new(Pane::Results);
	// A result set with a geometry / geography column adds the Spatial results tab.
	let has_spatial = Memo::new(move |_| {
		grids.with(|g| {
			g.iter().any(|g| {
				g.columns
					.iter()
					.any(|c| c.type_name.eq_ignore_ascii_case("geometry") || c.type_name.eq_ignore_ascii_case("geography"))
			})
		})
	});
	let running = RwSignal::new(None::<CallId>);
	let busy = RwSignal::new(false);
	let result_editing = crate::features::query::result_edit::ResultEditing {
		connection,
		server: StoredValue::new(server.clone()),
		busy: busy.into(),
		changes: RwSignal::new(std::collections::BTreeMap::new()),
		handed: RwSignal::new(false),
	};
	// Readers' results stay as read: a double-click shows the value.
	if use_context::<ssmw_domain::identity::Role>().is_some_and(ssmw_domain::identity::Role::can_write) {
		provide_context(result_editing);
	}
	let summary = RwSignal::new(None::<ExecSummary>);
	// When the run started and how many seconds it has been going.
	let started_at = StoredValue::new(0.0_f64);
	let elapsed = RwSignal::new(0_u64);
	// Rows the run inserted, updated or deleted so far.
	let changed = StoredValue::new(0_u64);
	let execute = Trigger::new();
	// The next run is a Parse (syntax check only).
	let parse_next = StoredValue::new(false);
	// Execution plans: the next run only estimates one (Ctrl+L); actual plans come with every run while on (Ctrl+M).
	let estimate_next = StoredValue::new(false);
	let actual_plan = RwSignal::new(false);
	// Include Client Statistics (Shift+Alt+S) and the runs measured so far.
	let client_stats = RwSignal::new(false);
	let trials = RwSignal::new(Vec::<crate::features::query::client_stats::Trial>::new());
	let plans = RwSignal::new(Vec::<ssmw_domain::plan::Plan>::new());
	// Live Query Statistics: while a run is going, its plan with the counters so far, polled from Object Explorer's
	// connection (the window's own session is busy running it).
	let live_stats = RwSignal::new(false);
	let live = RwSignal::new(Vec::<ssmw_domain::plan::Plan>::new());
	let plan_server = StoredValue::new(server.clone());
	let sqlcmd = RwSignal::new(false);
	let sqlcmd_server = StoredValue::new(server.clone());
	let last_was_parse = RwSignal::new(false);
	let lint = Callback::new(|text: String| ssmw_tsql::diagnostics::lexical(&text));
	let go_to = RwSignal::new(None::<u32>);
	// Autosave: the script is kept in this browser a second after typing stops, and dropped when the window closes.
	let draft_key = drafts::key_for(doc);
	let editor = EditorApi::new();
	// Select Top N Rows: run the generated script as soon as the connection and the editor are there.
	Effect::new(move |done: Option<bool>| {
		if done == Some(true) || !autorun || stepping.is_on() {
			return true;
		}
		if matches!(session.get(), Session::Open { .. }) && editor.mounted().get() {
			execute.notify();
			return true;
		}
		false
	});
	let edits = StoredValue::new(0_u32);
	let on_change = {
		let draft_key = draft_key.clone();
		let server = server.clone();
		Callback::new(move |text: String| {
			docs.set_unsaved(doc, saved_text.with_value(|s| *s != text));
			let generation = edits.get_value().wrapping_add(1);
			edits.set_value(generation);
			let (key, server_name) = (draft_key.clone(), server.clone());
			set_timeout(
				move || {
					if edits.try_get_value() != Some(generation) {
						return;
					}
					let registration = open_servers_for_drafts
						.with_untracked(|o| {
							o.iter()
								.find(|s| s.connection == connection)
								.map(|s| s.server.to_string())
						})
						.unwrap_or_default();
					let title = docs
						.docs
						.with_untracked(|d| d.iter().find(|x| x.id == doc).map(|x| x.title.clone()))
						.unwrap_or_default();
					let about = drafts::About {
						server: &registration,
						server_name: &server_name,
						title: &title,
						file: &place.with_untracked(|p| p.as_ref().map(DiskFile::place).unwrap_or_default()),
						base: &saved_text.with_value(|s| drafts::mark(s)),
					};
					drafts::save(&key, &about, &text);
				},
				std::time::Duration::from_secs(1),
			);
		})
	};
	on_cleanup(move || {
		drafts::remove(&draft_key);
		docs.windows.update(|w| {
			w.remove(&doc);
		});
		docs.held_rows.update(|h| {
			h.remove(&doc);
		});
	});
	// New windows start with the user's default options (Query Options → Make default).
	let defaults = use_context::<crate::settings::Settings>().map(|s| s.query);
	// Hold writes on production servers, when the user asked for that in Settings.
	let hold_by_default = use_context::<crate::settings::Settings>().is_some_and(|s| s.hold_writes.get_untracked())
		&& open_servers_for_drafts.with_untracked(|o| {
			o.iter().any(|s| {
				s.connection == connection && s.environment.kind == ssmw_domain::connection::EnvironmentKind::Production
			})
		});
	let options = RwSignal::new(WindowOptions {
		set: QueryOptions::default(),
		max_rows: defaults.map_or(WindowOptions::default().max_rows, |d| d.with_untracked(|d| d.max_rows)),
	});
	let show_options = RwSignal::new(false);
	// Specify Values for Template Parameters (Ctrl+Shift+M).
	let template_values = RwSignal::new(false);
	// Window › Split: two panes on the script.
	let split = RwSignal::new(false);
	Effect::new(move |before: Option<bool>| {
		let on = split.get();
		if before.is_some() {
			editor.set_split(on);
		}
		on
	});
	Effect::new(move |before: Option<bool>| {
		let on = sqlcmd.get();
		if before.is_some() {
			editor.set_sqlcmd(on);
		}
		on
	});
	// Save to Scripts…: the dialog lives in the Scripts chunk.
	let save_to_scripts = RwSignal::new(false);
	// Change Connection (Ctrl+Alt+C): the other open servers this window's script can move to.
	let change_connection = RwSignal::new(false);
	let other_servers = move || {
		open_servers_for_drafts.with(|o| {
			o.iter()
				.filter(|s| s.connection != connection)
				.map(|s| (s.connection, s.name.clone()))
				.collect::<Vec<_>>()
		})
	};
	// The user's snippets (their Snippets folder), fresh for each new window.
	spawn_local(async move {
		if let Ok(Reply::Snippets(list)) = api.call(QueryCall::Snippets).await {
			crate::features::query::editor::user_snippets(&list);
		}
	});
	// File name used by Save (SSMS names new windows SQLQueryN.sql).
	let file_name = RwSignal::new(start_script.map_or_else(
		|| {
			let title = docs
				.docs
				.with_untracked(|d| d.iter().find(|x| x.id == doc).map(|x| x.title.clone()))
				.unwrap_or_else(|| "query".to_owned());
			format!("{}.sql", title.split(" · ").next().unwrap_or(&title))
		},
		|file| file.name.clone(),
	));
	let output = RwSignal::new(Output::Grid);
	// Ctrl+R hides the results pane (the editor takes the window); a run shows it again.
	let results_hidden = RwSignal::new(false);

	spawn_local(async move {
		match api
			.call(QueryCall::Open {
				connection,
				database,
				quiet: false,
			})
			.await
		{
			Ok(Reply::QueryOpened { query, database, spid }) => {
				// The window was closed meanwhile: nobody else knows of this connection.
				if session.try_get_untracked().is_none() {
					let _ = api.call(QueryCall::Close { query }).await;
					return;
				}
				current_db.set(database);
				// The connection starts with SQL Server's defaults: the user's own go on before anything runs.
				let wanted = defaults.map(|d| {
					let mut set = d.with_untracked(|d| d.set.clone());
					set.implicit_transactions |= hold_by_default;
					set
				});
				if let Some(set) = wanted.filter(|s| *s != QueryOptions::default()) {
					match api
						.call(QueryCall::SetOptions {
							query,
							options: set.clone(),
						})
						.await
					{
						Ok(_) => options.update(|o| o.set = set),
						Err(e) => lines.update(|l| {
							l.push(Line::Error {
								header: t!("Your default query options weren't applied").into(),
								text: e.message,
								line: None,
							});
						}),
					}
				}
				if session.try_set(Session::Open { query, spid }).is_some() {
					let _ = api.call(QueryCall::Close { query }).await;
				}
			}
			Ok(_) => session.set(Session::Failed(t!("unexpected reply").into())),
			Err(e) => session.set(Session::Failed(e.message)),
		}
	});
	// A script the page lost track of while it was disconnected is still running on the server.
	let detached = RwSignal::new(false);
	// A reconnect found this tab's connections gone: this window's connection with them.
	let lost = api.lost();
	Effect::new(move |seen: Option<u32>| {
		let now = lost.get();
		if seen.is_some_and(|before| before != now) && matches!(session.get_untracked(), Session::Open { .. }) {
			running.set(None);
			busy.set(false);
			detached.set(false);
			stepping.finished(false);
			session.set(Session::Failed(
				t!("the connection to SSMW was lost for too long and this window's connection was closed; open a new query")
					.into(),
			));
		}
		now
	});
	// A reconnect got them back: the connection, its temp tables and open transactions are as they were. What the
	// window can have missed is a script that was running — it went on without anyone listening.
	let resumed = api.resumed();
	Effect::new(move |seen: Option<u32>| {
		let now = resumed.get();
		if let (true, Session::Open { query, .. }) = (seen.is_some_and(|before| before != now), session.get_untracked()) {
			spawn_local(catch_up(
				api,
				query,
				doc,
				WindowSignals {
					lines,
					pane,
					detached,
					busy,
					current_db,
					open_transactions: docs.open_transactions,
				},
			));
		}
		now
	});
	on_cleanup(move || {
		if let Some(id) = running.get_untracked() {
			api.cancel(id);
		}
		if let Session::Open { query, .. } = session.get_untracked() {
			spawn_local(async move {
				let _ = api.call(QueryCall::Close { query }).await;
			});
		}
	});

	// Completion: the current database's objects, fetched when it changes and after scripts that change the schema.
	let metadata = StoredValue::new(None::<Arc<DatabaseMetadata>>);
	// The user asked for completion while the objects were still on their way: the list opens when they arrive.
	let completion_waits = StoredValue::new(false);
	let load_metadata = move |database: String| {
		spawn_local(async move {
			let call = ExplorerCall::Metadata {
				connection,
				database: database.clone(),
			};
			if let Ok(Reply::Metadata(m)) = api.call(call).await {
				// The window may have closed meanwhile, or switched to another database.
				if current_db.try_get_untracked().as_deref() != Some(database.as_str()) {
					return;
				}
				let _ = metadata.try_update_value(|slot| *slot = Some(Arc::new(m)));
				if completion_waits.try_update_value(std::mem::take) == Some(true) {
					editor.suggest();
				}
			}
		});
	};
	Effect::new(move |previous: Option<String>| {
		let open = matches!(session.get(), Session::Open { .. });
		let database = current_db.get();
		if open && !database.is_empty() && previous.as_deref() != Some(database.as_str()) {
			// Never the previous database's objects while the new ones load.
			metadata.set_value(None);
			load_metadata(database.clone());
			return database;
		}
		previous.unwrap_or_default()
	});
	// Changes made elsewhere (another window, another tool): when the window comes back into use, at most every 20 s,
	// a cheap version check reloads the completion metadata if the database's objects changed.
	let last_check = StoredValue::new(js_sys::Date::now());
	let check_metadata = move || {
		let now = js_sys::Date::now();
		if now - last_check.get_value() < 20_000.0 || busy.get_untracked() {
			return;
		}
		let Some(known) = metadata.with_value(|m| m.as_ref().map(|m| m.version.clone())) else {
			return;
		};
		last_check.set_value(now);
		let database = current_db.get_untracked();
		spawn_local(async move {
			let call = ExplorerCall::MetadataVersion {
				connection,
				database: database.clone(),
			};
			if let Ok(Reply::MetadataVersion(version)) = api.call(call).await
				&& version != known
				&& current_db.try_get_untracked().as_deref() == Some(database.as_str())
			{
				load_metadata(database);
			}
		});
	};
	Effect::new(move |_| {
		if docs.active.get() == doc {
			check_metadata();
		}
	});
	// Other databases a statement names (`Db.schema.object`): loaded when completion first needs them, one at a time,
	// and kept for the window (the last few); Ctrl+Shift+R forgets them.
	let others = StoredValue::new(Vec::<Arc<DatabaseMetadata>>::new());
	let others_loading = StoredValue::new(false);
	let others_failed = StoredValue::new(Vec::<String>::new());
	let load_other = move |database: String| {
		if others_loading.get_value() || others_failed.with_value(|f| f.contains(&database)) {
			return;
		}
		others_loading.set_value(true);
		spawn_local(async move {
			let call = ExplorerCall::Metadata {
				connection,
				database: database.clone(),
			};
			let reply = api.call(call).await;
			if others_loading.try_set_value(false).is_some() {
				return; // the window closed
			}
			if let Ok(Reply::Metadata(m)) = reply {
				others.update_value(|list| {
					list.retain(|o| !o.database.eq_ignore_ascii_case(&database));
					if list.len() >= 8 {
						list.remove(0);
					}
					list.push(Arc::new(m));
				});
				editor.suggest();
			} else {
				others_failed.update_value(|f| f.push(database));
			}
		});
	};
	let complete = Callback::new(move |(text, cursor): (String, usize)| {
		let completion = others.with_value(|loaded| {
			let loaded: Vec<&DatabaseMetadata> = loaded.iter().map(|m| &**m).collect();
			metadata.with_value(|m| {
				if let Some(m) = m {
					ssmw_tsql::complete::complete_in(&text, cursor, m, &loaded)
				} else {
					// Keywords and functions for now; the list comes back with the objects once they are loaded.
					completion_waits.set_value(true);
					ssmw_tsql::complete::complete(&text, cursor, &DatabaseMetadata::default())
				}
			})
		});
		if let Some(database) = completion.missing.clone() {
			load_other(database);
		}
		completion
	});

	let signature = Callback::new(move |(text, at): (String, usize)| {
		metadata.with_value(|m| match m {
			Some(m) => ssmw_tsql::complete::signature_help(&text, at, m),
			None => ssmw_tsql::complete::signature_help(&text, at, &DatabaseMetadata::default()),
		})
	});
	let hover = Callback::new(move |(text, at): (String, usize)| {
		metadata.with_value(|m| match m {
			Some(m) => ssmw_tsql::complete::hover(&text, at, m),
			None => ssmw_tsql::complete::hover(&text, at, &DatabaseMetadata::default()),
		})
	});

	// Asked for while the window still connects: the script, and whether it is only parsed or estimated.
	let early = StoredValue::new(None::<((String, u32), bool, bool)>);
	let run_now = move |(sql, offset): (String, u32)| {
		let changes_schema = ["CREATE ", "ALTER ", "DROP ", "SP_RENAME"]
			.iter()
			.any(|k| sql.to_ascii_uppercase().contains(k));
		let query = match session.get_untracked() {
			Session::Open { query, .. } if !busy.get_untracked() => query,
			state => {
				let (parse, estimate) = (parse_next.get_value(), estimate_next.get_value());
				parse_next.set_value(false);
				estimate_next.set_value(false);
				if matches!(state, Session::Opening) {
					early.set_value(Some(((sql, offset), parse, estimate)));
				}
				return;
			}
		};
		grids.set(Vec::new());
		result_editing.changes.set(std::collections::BTreeMap::new());
		result_editing.handed.set(false);
		plans.set(Vec::new());
		summary.set(None);
		results_hidden.set(false);
		// SQLCMD mode: :setvar, :on error, $(var) — with SSMS's predefined variables.
		let split = if sqlcmd.get_untracked() {
			SplitOptions {
				mode: SplitMode::Sqlcmd,
				variables: vec![
					("SQLCMDSERVER".to_owned(), sqlcmd_server.get_value()),
					("SQLCMDDBNAME".to_owned(), current_db.get_untracked()),
				],
				..SplitOptions::default()
			}
		} else {
			SplitOptions::default()
		};
		let batches: Vec<ExecBatch> = match split_batches(&sql, &split) {
			Ok(batches) => batches
				.into_iter()
				.map(|b| ExecBatch {
					text: b.text,
					start_line: offset + u32::try_from(b.start_line).unwrap_or(u32::MAX),
					repeat: b.repeat,
					stop_on_error: b.on_error == OnError::Exit,
					always: false,
				})
				.collect(),
			Err(e) => {
				lines.set(vec![Line::Error {
					header: t!("A fatal scripting error occurred.").into(),
					text: e.to_string(),
					line: u32::try_from(e.line()).ok().map(|l| offset + l + 1),
				}]);
				pane.set(Pane::Messages);
				stepping.finished(false);
				return;
			}
		};
		// Parse (Ctrl+F5 in SSMS): the same batches between SET PARSEONLY ON / OFF, so nothing runs.
		let parsing = parse_next.get_value();
		parse_next.set_value(false);
		last_was_parse.set(parsing);
		// The closing SET … OFF is `always`: the server runs it even when the script stops early.
		let wrap = move |text: String, always: bool| ExecBatch {
			text,
			start_line: offset,
			repeat: 1,
			stop_on_error: false,
			always,
		};
		let batches = if parsing {
			std::iter::once(wrap("SET PARSEONLY ON;".to_owned(), false))
				.chain(batches)
				.chain(std::iter::once(wrap("SET PARSEONLY OFF;".to_owned(), true)))
				.collect()
		} else {
			batches
		};
		// Plans: the batches between SET SHOWPLAN_XML (estimated, nothing runs) or SET STATISTICS XML (actual).
		let estimating = estimate_next.get_value();
		estimate_next.set_value(false);
		let plan_option = if parsing {
			None
		} else if estimating {
			Some("SHOWPLAN_XML")
		} else if actual_plan.get_untracked() || live_stats.get_untracked() {
			// Live statistics need the profiling infrastructure before SQL Server 2019 (lightweight profiling).
			Some("STATISTICS XML")
		} else {
			None
		};
		if !parsing && !estimating {
			stepping.run_starts();
		}
		let batches = match plan_option {
			Some(option) => {
				// TEXTSIZE cuts plan XML too: lift it for the run, then put the window's value back.
				let textsize = options.with_untracked(|o| o.set.textsize);
				[
					wrap("SET TEXTSIZE 2147483647;".to_owned(), false),
					wrap(format!("SET {option} ON;"), false),
				]
				.into_iter()
				.chain(batches)
				.chain([
					wrap(format!("SET {option} OFF;"), true),
					wrap(format!("SET TEXTSIZE {textsize};"), true),
				])
				.collect()
			}
			None => batches,
		};
		lines.set(Vec::new());
		live.set(Vec::new());
		pane.set(Pane::Results);
		busy.set(true);
		let starts: Rc<Vec<u32>> = Rc::new(batches.iter().map(|b| b.start_line).collect());
		// A batch describes its result in the database the run started in, until a USE may have changed it.
		let ran_in = current_db.get_untracked();
		let texts: Rc<Vec<Option<String>>> = Rc::new(
			batches
				.iter()
				.scan(false, |used, b| {
					*used |= crate::features::query::result_edit::changes_context(&b.text);
					Some((!*used).then(|| b.text.clone()))
				})
				.collect(),
		);
		let current = Rc::new(std::cell::Cell::new(0_u32));
		// The batch whose first result is still to come (its text describes that result).
		let describes = Rc::new(std::cell::RefCell::new(None::<String>));
		let handle = move |event: QueryEvent| match event {
			QueryEvent::BatchStarted { batch, iteration } => {
				current.set(starts.get(batch as usize).copied().unwrap_or(0));
				*describes.borrow_mut() = (iteration == 0)
					.then(|| texts.get(batch as usize).cloned())
					.flatten()
					.flatten();
			}
			QueryEvent::ResultSet { columns } => {
				let statement = describes.borrow_mut().take();
				grids.update(|g| {
					let mut grid = Grid::new(columns);
					grid.statement = statement.map(|s| (ran_in.clone(), s));
					g.push(grid);
				});
			}
			QueryEvent::Rows(batch) => grids.update(|g| {
				if let Some(last) = g.last_mut() {
					last.push(batch);
				}
			}),
			QueryEvent::ResultEnd {
				rows,
				truncated,
				counted,
			} => {
				grids.update(|g| {
					if let Some(last) = g.last_mut() {
						last.total = rows;
						last.truncated = truncated;
					}
				});
				if counted {
					lines.update(|l| l.push(Line::Info(plural_rows(rows))));
				}
			}
			QueryEvent::RowsAffected(n) => {
				changed.update_value(|c| *c += n);
				lines.update(|l| l.push(Line::Info(plural_rows(n))));
			}
			QueryEvent::Message(m) if m.is_error() => lines.update(|l| {
				l.push(Line::Error {
					header: error_header(&m, current.get()),
					line: editor_line(&m, current.get()),
					text: m.text,
				});
			}),
			QueryEvent::Message(m) => lines.update(|l| l.push(Line::Info(m.text))),
			QueryEvent::BatchFinished { .. } => {}
			QueryEvent::Plan(plan) => plans.update(|p| p.push(*plan)),
		};
		let started = js_sys::Date::now();
		started_at.set_value(started);
		elapsed.set(0);
		changed.set_value(0);
		let tally = Rc::new(std::cell::RefCell::new(
			crate::features::query::client_stats::Trial::default(),
		));
		let counting = Rc::clone(&tally);
		// Results to File: result sets go into the file as they arrive, not into grids.
		let to_file = output.get_untracked() == Output::File;
		let file = Rc::new(std::cell::RefCell::new(
			to_file.then(crate::features::query::results_file::ResultsFile::new),
		));
		let writing = Rc::clone(&file);
		let on_event: OnEvent = Rc::new(move |event| {
			counting.borrow_mut().see(&event, js_sys::Date::now() - started);
			if let Some(out) = writing.borrow_mut().as_mut() {
				match &event {
					QueryEvent::ResultSet { columns } => return out.columns(columns),
					QueryEvent::Rows(batch) => return out.rows(batch),
					QueryEvent::ResultEnd {
						rows,
						truncated,
						counted,
					} => {
						if *counted {
							lines.update(|l| l.push(Line::Info(plural_rows(*rows))));
						}
						if *truncated {
							lines.update(|l| {
								l.push(Line::Info(
									t!("This result set stops at the rows this SSMW keeps at most (SSMW_MAX_ROWS).").into(),
								));
							});
						}
						return;
					}
					_ => {}
				}
			}
			handle(event);
		});
		spawn_local(async move {
			let call = QueryCall::Execute {
				query,
				batches,
				// A file isn't held by the page: only the server's limit applies.
				max_rows: if to_file {
					u64::MAX
				} else {
					options.with_untracked(|o| o.max_rows)
				},
			};
			let result = api.stream(call, on_event, move |id| running.set(Some(id))).await;
			let title = docs
				.docs
				.with_untracked(|d| d.iter().find(|x| x.id == doc).map(|x| x.title.clone()))
				.unwrap_or_default();
			let (kind, body) = match &result {
				Ok(Reply::Executed(s)) if s.errors > 0 => (Kind::Bad, t!("Completed with errors ({0}).", 0 = s.errors)),
				Ok(_) => (Kind::Ok, t!("Completed successfully.").to_owned()),
				Err(e) => (Kind::Bad, e.message.clone()),
			};
			crate::notify::finished(
				&t!("{title} finished", title = title),
				&body,
				kind,
				js_sys::Date::now() - started,
			);
			running.set(None);
			busy.set(false);
			stepping.finished(matches!(&result, Ok(Reply::Executed(s)) if s.errors == 0 && !s.cancelled));
			live.set(Vec::new());
			if pane.get_untracked() == Pane::Live {
				pane.set(if plans.with_untracked(Vec::is_empty) {
					Pane::Results
				} else {
					Pane::Plan
				});
			}
			match result {
				Ok(Reply::Executed(s)) => {
					if let Some(folder) = reload_after.try_update_value(Option::take).flatten()
						&& let Some(explorer) = explorer
					{
						explorer.folder(connection, folder);
					}
					if changes_schema {
						load_metadata(s.database.clone());
					}
					current_db.set(s.database.clone());
					let written = file.borrow_mut().take().filter(|f| f.result_sets > 0);
					if lines.with_untracked(Vec::is_empty) && grids.with_untracked(Vec::is_empty) && written.is_none() {
						lines.update(|l| l.push(Line::Info(t!("Commands completed successfully.").into())));
					}
					let to_file = written.is_some();
					if let Some(out) = written {
						let name = format!("{}.csv", file_name.get_untracked().trim_end_matches(".sql"));
						let (sets, rows) = (out.result_sets, out.rows);
						let saved = crate::platform::save(&name, &out.finish()).await;
						let (rows, sets) = (rows_text(rows), tn!(sets, "{n} result set", "{n} result sets"));
						let line = match saved {
							Ok(Saved::Downloads) => Line::Info(t!(
								"{rows} of {sets} saved to {name} (your downloads).",
								rows = rows,
								sets = sets,
								name = name
							)),
							Ok(Saved::At(file)) => Line::Info(t!(
								"{rows} of {sets} saved to {name}.",
								rows = rows,
								sets = sets,
								name = file.place()
							)),
							Ok(Saved::Not) => Line::Info(t!("The results were not saved.").to_owned()),
							Err(why) => Line::Error {
								header: t!("The results were not saved").to_owned(),
								text: why,
								line: None,
							},
						};
						lines.update(|l| l.push(line));
					}
					if s.errors > 0 || to_file {
						pane.set(Pane::Messages);
					} else if grids.with_untracked(Vec::is_empty) {
						pane.set(if plans.with_untracked(Vec::is_empty) {
							Pane::Messages
						} else {
							Pane::Plan
						});
					}
					let open = s.open_transactions.unwrap_or(0);
					docs.open_transactions.update(|m| {
						m.insert(doc, open);
					});
					docs.held_rows.update(|h| {
						if open == 0 {
							h.remove(&doc);
						} else {
							*h.entry(doc).or_default() += changed.get_value();
						}
					});
					// Squiggles on the lines SQL Server complained about.
					let errors: Vec<(u32, String)> = lines.with_untracked(|l| {
						l.iter()
							.filter_map(|x| match x {
								Line::Error {
									line: Some(n), text, ..
								} => Some((*n, text.clone())),
								_ => None,
							})
							.collect()
					});
					editor.set_server_errors(&errors);
					if client_stats.get_untracked() {
						let mut trial = tally.take();
						trial.errors = u64::from(s.errors);
						#[allow(clippy::cast_precision_loss, reason = "milliseconds far below 2^52")]
						let server_ms = s.elapsed_ms as f64;
						trial.server_ms = server_ms;
						trial.total_ms = js_sys::Date::now() - started;
						let now = js_sys::Date::new_0();
						trial.at = format!(
							"{:02}:{:02}:{:02}",
							now.get_hours(),
							now.get_minutes(),
							now.get_seconds()
						);
						trials.update(|t| {
							t.push(trial);
							let extra = t.len().saturating_sub(crate::features::query::client_stats::MAX_TRIALS);
							t.drain(..extra);
						});
					}
					summary.set(Some(s));
				}
				Ok(_) => {}
				Err(e) => {
					lines.update(|l| {
						l.push(Line::Error {
							header: "SSMW".into(),
							text: e.message,
							line: None,
						});
					});
					pane.set(Pane::Messages);
				}
			}
		});
	};
	// Running again replaces the results: changed values not applied yet are asked about first.
	let confirm = ssmw_ui_kit::use_confirm();
	let run = move |(sql, offset): (String, u32)| {
		let pending = !busy.get_untracked()
			&& result_editing.changes.with_untracked(|m| !m.is_empty())
			&& !result_editing.handed.get_untracked();
		if pending {
			let question = ssmw_ui_kit::Question::new(
				t!("Discard the changed values that were not applied?"),
				t!("Discard changes"),
			)
			.danger();
			confirm.ask(question, move || run_now((sql, offset)));
		} else {
			run_now((sql, offset));
		}
	};
	Effect::new(move |_| {
		if matches!(session.get(), Session::Open { .. })
			&& let Some((script, parse, estimate)) = early.try_update_value(Option::take).flatten()
		{
			parse_next.set_value(parse);
			estimate_next.set_value(estimate);
			run(script);
		}
	});
	let run_step = move || {
		if matches!(session.get_untracked(), Session::Open { .. })
			&& !busy.get_untracked()
			&& let Some(part) = stepping.start()
		{
			run(part);
		}
	};
	Effect::new(move |done: Option<bool>| {
		let first = done != Some(true) && autorun && stepping.is_on();
		if first && matches!(session.get(), Session::Open { .. }) {
			run_step();
			return true;
		}
		!first
	});

	// Commit and Roll back of the transaction bar: beside the results, which stay as they are.
	let settle = move |sql: &'static str, done: &'static str| {
		let Session::Open { query, .. } = session.get_untracked() else {
			return;
		};
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		spawn_local(async move {
			let on_event: OnEvent = Rc::new(move |event| {
				if let QueryEvent::Message(m) = event {
					let line = if m.is_error() {
						Line::Error {
							header: error_header(&m, 0),
							line: None,
							text: m.text,
						}
					} else {
						Line::Info(m.text)
					};
					lines.update(|l| l.push(line));
				}
			});
			let call = QueryCall::Execute {
				query,
				batches: vec![ExecBatch {
					text: sql.to_owned(),
					start_line: 0,
					repeat: 1,
					stop_on_error: false,
					always: false,
				}],
				max_rows: 1,
			};
			let result = api.stream(call, on_event, move |id| running.set(Some(id))).await;
			running.set(None);
			busy.set(false);
			match result {
				Ok(Reply::Executed(s)) => {
					let open = s.open_transactions.unwrap_or(0);
					docs.open_transactions.update(|m| {
						m.insert(doc, open);
					});
					if open == 0 {
						docs.held_rows.update(|h| {
							h.remove(&doc);
						});
					}
					if s.errors == 0 {
						lines.update(|l| l.push(Line::Info(done.to_owned())));
					} else {
						pane.set(Pane::Messages);
					}
					summary.set(Some(s));
				}
				Ok(_) => {}
				Err(e) => {
					lines.update(|l| {
						l.push(Line::Error {
							header: "SSMW".into(),
							text: e.message,
							line: None,
						});
					});
					pane.set(Pane::Messages);
				}
			}
		});
	};
	// Hold writes: IMPLICIT_TRANSACTIONS, so nothing is final before Commit.
	let hold_writes = move |on: bool| {
		let Session::Open { query, .. } = session.get_untracked() else {
			return;
		};
		let mut set = options.with_untracked(|o| o.set.clone());
		set.implicit_transactions = on;
		spawn_local(async move {
			let call = QueryCall::SetOptions {
				query,
				options: set.clone(),
			};
			match api.call(call).await {
				Ok(_) => options.update(|o| o.set = set),
				Err(e) => {
					// Puts the switch back.
					options.update(|_| {});
					lines.update(|l| {
						l.push(Line::Error {
							header: t!("Hold writes wasn't changed").into(),
							text: e.message,
							line: None,
						});
					});
					pane.set(Pane::Messages);
				}
			}
		});
	};

	let server_name = StoredValue::new(server.clone());
	let open_servers = use_open_servers();
	let here = Memo::new(move |_| open_servers.with(|o| o.iter().find(|s| s.connection == connection).cloned()));
	let on_production = move || {
		here.with(|s| {
			s.as_ref()
				.is_some_and(|s| s.environment.kind == ssmw_domain::connection::EnvironmentKind::Production)
		})
	};
	let open_tran = move || docs.open_transactions.with(|m| m.get(&doc).copied().unwrap_or(0));

	// Database dropdown: filled from Object Explorer's lists the first time it is opened.
	let databases = RwSignal::new(Vec::<String>::new());
	let load_databases = move || {
		if !databases.with_untracked(Vec::is_empty) {
			return;
		}
		spawn_local(async move {
			let mut names = Vec::new();
			for kind in [ObjectKind::SystemDatabasesFolder, ObjectKind::DatabasesFolder] {
				let node = ObjectRef::server().with_kind(kind);
				if let Ok(Reply::Children(nodes)) = api.call(ExplorerCall::Children { connection, node }).await {
					names.extend(
						nodes
							.into_iter()
							.filter(|n| n.reference.kind == ObjectKind::Database)
							.filter(|n| !matches!(n.state, NodeState::Offline | NodeState::Restoring))
							.filter_map(|n| n.reference.database),
					);
				}
			}
			databases.set(names);
		});
	};
	let change_database = move |database: String| {
		let Session::Open { query, .. } = session.get_untracked() else {
			return;
		};
		spawn_local(async move {
			match api.call(QueryCall::UseDatabase { query, database }).await {
				Ok(Reply::DatabaseChanged { database }) => current_db.set(database),
				Ok(_) => {}
				Err(e) => {
					// Put the dropdown back and say why.
					current_db.update(|_| {});
					lines.update(|l| {
						l.push(Line::Error {
							header: t!("Couldn't change the database").into(),
							text: e.message,
							line: None,
						});
					});
					pane.set(Pane::Messages);
				}
			}
		});
	};

	// SSMS's Alt+Break (Alt+Pause) cancels the running query.
	// Cancel: the call that runs the script, or — for a script the page lost track of — the window itself.
	let stop_script = move || {
		if let Some(id) = running.get_untracked() {
			api.cancel(id);
		} else if let (true, Session::Open { query, .. }) = (detached.get_untracked(), session.get_untracked()) {
			spawn_local(async move {
				let _ = api.call(QueryCall::Stop { query }).await;
			});
		}
	};
	let cancel_keys = window_event_listener(leptos::ev::keydown, move |ev| {
		// A Mac's keyboard has no Break: Cmd+.
		let stop = match ev.key().as_str() {
			"Pause" | "Cancel" => ev.alt_key(),
			"." => ev.meta_key(),
			_ => false,
		};
		if stop && (running.get_untracked().is_some() || detached.get_untracked()) {
			ev.prevent_default();
			stop_script();
		}
	});
	on_cleanup(move || cancel_keys.remove());
	// SSMS's Ctrl+L (estimated plan) and Ctrl+M (include actual plan), for the window in front.
	// The rest of SSMS's query keys, for the window in front (docs/ui.md lists them with the browser-safe stand-ins).
	// Set further down, where the actions are.
	let files = StoredValue::new(None::<Callback<Action>>);
	let plan_keys = window_event_listener(leptos::ev::keydown, move |ev| {
		if docs.active.get_untracked() != doc {
			return;
		}
		let ctrl = ev.ctrl_key() || ev.meta_key();
		// Alt+F1: sp_help on the selected name (on every object when nothing is selected).
		if ev.alt_key() && !ctrl && ev.key() == "F1" {
			ev.prevent_default();
			run((sp_help(&editor.selected_text()), 0));
			return;
		}
		// Shift+Alt+S: Include Client Statistics (by code: Option+S types a character on a Mac).
		if ev.alt_key() && ev.shift_key() && !ctrl && ev.code() == "KeyS" {
			ev.prevent_default();
			client_stats.update(|on| *on = !*on);
			return;
		}
		if !ctrl {
			return;
		}
		// Ctrl+Alt+C: Change Connection; Ctrl+Alt+T: results to text (Ctrl+T is the browser's). By code: Option+letter
		// types a character on a Mac.
		if ev.alt_key() {
			match ev.code().as_str() {
				"KeyC" if !busy.get_untracked() => {
					ev.prevent_default();
					change_connection.set(true);
				}
				"KeyT" => {
					ev.prevent_default();
					output.set(Output::Text);
				}
				_ => {}
			}
			return;
		}
		match ev.key().as_str() {
			// Ctrl+F5: Parse.
			"F5" if !busy.get_untracked() => {
				ev.prevent_default();
				parse_next.set_value(true);
				execute.notify();
			}
			// Ctrl+R: show / hide the results pane.
			"r" | "R" if !ev.shift_key() => {
				ev.prevent_default();
				results_hidden.update(|h| *h = !*h);
			}
			// Ctrl+Shift+R: refresh the IntelliSense cache (the database's objects).
			"r" | "R" => {
				ev.prevent_default();
				let database = current_db.get_untracked();
				if !database.is_empty() {
					metadata.set_value(None);
					others.set_value(Vec::new());
					others_failed.set_value(Vec::new());
					load_metadata(database);
				}
			}
			// Ctrl+S, Ctrl+Shift+S: save to the script's file, or to another one.
			"s" | "S" => {
				ev.prevent_default();
				if let Some(act) = files.get_value() {
					act.run(if ev.shift_key() { Action::SaveAs } else { Action::Save });
				}
			}
			// Ctrl+D: results to grid.
			"d" | "D" => {
				ev.prevent_default();
				output.set(Output::Grid);
			}
			// Not when the editor took it: the second key of Ctrl+K Ctrl+L (clear bookmarks).
			"l" | "L" if !busy.get_untracked() && !ev.default_prevented() => {
				ev.prevent_default();
				estimate_next.set_value(true);
				execute.notify();
			}
			// Ctrl+Shift+M: Specify Values for Template Parameters.
			"m" | "M" if ev.shift_key() => {
				ev.prevent_default();
				template_values.set(true);
			}
			// Cmd+M makes a window small where the system has the menu bar.
			"m" | "M" if !(ev.meta_key() && crate::platform::menu_of_the_system()) => {
				ev.prevent_default();
				actual_plan.update(|on| *on = !*on);
			}
			// Ctrl+Shift+F: results to file.
			"f" | "F" if ev.shift_key() => {
				ev.prevent_default();
				output.set(Output::File);
			}
			_ => {}
		}
	});
	on_cleanup(move || plan_keys.remove());

	// Live Query Statistics: once a second while a run is going.
	let polling = StoredValue::new(false);
	if let Ok(handle) = set_interval_with_handle(
		move || {
			if busy.get_untracked() {
				#[allow(
					clippy::cast_possible_truncation,
					clippy::cast_sign_loss,
					reason = "seconds since the run started"
				)]
				elapsed.set(((js_sys::Date::now() - started_at.get_value()) / 1000.0).max(0.0) as u64);
			}
			let Session::Open { spid, .. } = session.get_untracked() else {
				return;
			};
			if !live_stats.get_untracked() || running.get_untracked().is_none() || polling.get_value() {
				return;
			}
			polling.set_value(true);
			spawn_local(async move {
				let reply = api
					.call(DiagnosticsCall::LivePlan {
						connection,
						session_id: spid,
					})
					.await;
				polling.set_value(false);
				if let (Ok(Reply::LivePlan(Some(plan))), Some(_)) = (reply, running.get_untracked()) {
					let first = live.with_untracked(Vec::is_empty);
					let _ = live.try_set(vec![*plan]);
					if first && grids.with_untracked(Vec::is_empty) {
						let _ = pane.try_set(Pane::Live);
					}
				}
			});
		},
		std::time::Duration::from_secs(1),
	) {
		on_cleanup(move || handle.clear());
	}

	// Without its editor there is nothing to run yet.
	let ready =
		Signal::derive(move || !busy.get() && editor.mounted().get() && matches!(session.get(), Session::Open { .. }));
	let is_running = Signal::derive(move || running.get().is_some() || detached.get());
	// Copy in the results bar, for the only result set.
	let copy_results = Trigger::new();
	let mark_saved = move |text: String| {
		docs.set_unsaved(doc, editor.text() != text);
		saved_text.set_value(text);
	};
	let open_files = use_open_files();
	let show_plan = move |file: Arc<Opened>| {
		docs.rename(doc, file.name.clone());
		spawn_local(async move {
			let xml = file.text.clone();
			match api.call(QueryCall::ParsePlan { xml }).await {
				Ok(Reply::Plan(plan)) => {
					plans.set(vec![*plan]);
					pane.set(Pane::Plan);
				}
				Ok(_) => {}
				Err(e) => {
					lines.set(vec![Line::Info(format!("{}: {}", file.name, e.message))]);
					pane.set(Pane::Messages);
				}
			}
		});
	};
	if let Some(plan) = start_file.filter(|f| f.is_plan()) {
		show_plan(plan);
	}
	// The text of a script file that was read goes into the editor.
	let show_script = move |file: &Opened| {
		editor.set_text(&file.text);
		form.set_value(file.form);
		mark_saved(file.text.clone());
		newer.set(None);
		known_change.set_value(None);
	};
	let load = Callback::new(move |file: Arc<Opened>| {
		let blank = editor.text().trim().is_empty()
			&& place.with_untracked(Option::is_none)
			&& !busy.get_untracked()
			&& grids.with_untracked(Vec::is_empty)
			&& plans.with_untracked(Vec::is_empty);
		if !blank {
			return false;
		}
		if file.is_plan() {
			show_plan(file);
			return true;
		}
		show_script(&file);
		place.set(file.place.clone());
		docs.rename(doc, file.name.clone());
		file_name.set(file.name.clone());
		true
	});
	let write_to = move |file: DiskFile| {
		let text = editor.text();
		let parts = parts_of(&ssmw_tsql::file::write(&text, form.get_value()));
		spawn_local(async move {
			match crate::platform::write(&file, &parts).await {
				Ok(()) => {
					mark_saved(text);
					newer.set(None);
					known_change.set_value(None);
					open_files.look_up_recent();
				}
				Err(why) => crate::platform::not_saved(&file.name, &why),
			}
		});
	};
	// A tab that got another name: a new file has it too.
	let tab_name = move || {
		docs
			.docs
			.with_untracked(|d| d.iter().find(|x| x.id == doc).map(|x| x.title.clone()))
			.unwrap_or_default()
	};
	let first_name = StoredValue::new(tab_name());
	let named_like_tab = move |file: &str| {
		let tab = tab_name();
		if place.with_untracked(Option::is_some) || first_name.with_value(|n| *n == tab) {
			return file.to_owned();
		}
		let tab = tab.replace(['/', '\\', ':'], "-");
		if tab.contains('.') { tab } else { format!("{tab}.sql") }
	};
	let save_as = move || {
		let text = editor.text();
		let parts = parts_of(&ssmw_tsql::file::write(&text, form.get_value()));
		let name = named_like_tab(&file_name.get_untracked());
		spawn_local(async move {
			match crate::platform::save(&name, &parts).await {
				Ok(Saved::Downloads) => mark_saved(text),
				Ok(Saved::At(file)) => {
					mark_saved(text);
					newer.set(None);
					known_change.set_value(None);
					docs.rename(doc, file.name.clone());
					file_name.set(file.name.clone());
					place.set(Some(file));
					open_files.look_up_recent();
				}
				Ok(Saved::Not) => {}
				Err(why) => crate::platform::not_saved(&name, &why),
			}
		});
	};
	// Whether another program changed the file since the window read or wrote it.
	let look_at_file = move || {
		let Some(file) = place.get_untracked() else {
			return;
		};
		spawn_local(async move {
			let change = crate::platform::changed(&file).await;
			if change.is_some() && known_change.try_get_value().is_some_and(|known| known != change) {
				let _ = newer.try_set(change);
			}
		});
	};
	Effect::new(move |_| {
		if docs.active.get() == doc {
			look_at_file();
		}
	});
	let back = window_event_listener(leptos::ev::focus, move |_| {
		if docs.active.get_untracked() == doc {
			look_at_file();
		}
	});
	on_cleanup(move || back.remove());
	let confirm = use_context::<ssmw_ui_kit::Confirm>().expect("a confirm dialog in the shell");
	let save = move || {
		let Some(file) = place.get_untracked() else {
			save_as();
			return;
		};
		spawn_local(async move {
			let change = crate::platform::changed(&file).await;
			let unknown = change.is_some() && known_change.get_value() != change;
			if unknown || newer.with_untracked(Option::is_some) {
				let question = Question::new(
					&t!(
						"Replace {name}? Another program changed it since it was opened here. Those changes are lost.",
						name = file.name
					),
					t!("Replace"),
				);
				confirm.ask(question.danger(), move || write_to(file));
			} else {
				write_to(file);
			}
		});
	};
	let load_again = move || {
		let Some(file) = place.get_untracked() else {
			return;
		};
		spawn_local(async move {
			match crate::platform::read(&file).await {
				Ok(bytes) => show_script(&Opened::read(file.name.clone(), Some(file), &bytes)),
				Err(why) => notices::tell(Kind::Bad, &t!("{name} was not opened", name = file.name), &why),
			}
		});
	};
	let keep_mine = move || {
		known_change.set_value(newer.get_untracked());
		newer.set(None);
	};
	let parse = move || {
		parse_next.set_value(true);
		execute.notify();
	};
	let estimate = move || {
		estimate_next.set_value(true);
		execute.notify();
	};
	let settings = crate::settings::use_settings();
	let commands = settings.commands;
	let act = Callback::new(move |action: Action| match action {
		Action::Execute => execute.notify(),
		Action::Parse => parse(),
		Action::EstimatedPlan => estimate(),
		Action::Stop => stop_script(),
		Action::Save => save(),
		Action::SaveAs => save_as(),
		Action::SaveToScripts => save_to_scripts.set(true),
		Action::Format => {
			let options = ssmw_tsql::format::FormatOptions::default();
			editor.set_text(&ssmw_tsql::format::format(&editor.text(), &options));
		}
		Action::Options => show_options.set(true),
		Action::ChangeConnection => change_connection.set(true),
		Action::TemplateValues => template_values.set(true),
		Action::Run(sql) => run((sql.to_owned(), 0)),
		Action::Own(at) => {
			let sql = commands.with_untracked(|c| c.queries.get(at).map(|q| q.with_selection(&editor.selected_text())));
			if let Some(sql) = sql.filter(|sql| !sql.is_empty() && ready.get_untracked()) {
				run((sql, 0));
			}
		}
		Action::Duplicate => {
			let database = Some(current_db.get_untracked()).filter(|d| !d.is_empty());
			docs.open_query(connection, plan_server.get_value(), database, Some(editor.text()));
		}
		Action::Editor(name) => editor.command(name),
	});
	files.set_value(Some(act));

	docs.windows.update(|w| {
		w.insert(
			doc,
			WindowHandle {
				ready,
				running: is_running,
				unapplied: Signal::derive(move || {
					if result_editing.handed.get() {
						0
					} else {
						result_editing.changes.with(std::collections::BTreeMap::len)
					}
				}),
				actual_plan,
				live_stats,
				client_stats,
				sqlcmd,
				split,
				results_hidden,
				output,
				act,
				mounted: editor.mounted(),
				file: Callback::new(move |()| {
					let place = place.get_untracked()?;
					Some(Arc::new(Opened {
						name: place.name.clone(),
						place: Some(place),
						text: saved_text.get_value(),
						form: form.get_value(),
						newer: newer.with_untracked(Option::is_some),
					}))
				}),
				load,
			},
		);
	});

	let rows_so_far = move || grids.with(|g| g.iter().map(|g| g.loaded as u64).sum::<u64>());
	// The state on the left of the status bar: its icon and text.
	let state = move || match session.get() {
		Session::Opening => ("loader-circle spin", t!("Connecting…").to_owned()),
		Session::Failed(e) => ("circle-x", t!("Not connected: {e}", e = e)),
		Session::Open { .. } if busy.get() => ("loader-circle spin", t!("Executing query…").to_owned()),
		Session::Open { .. } => match summary.get() {
			None => ("circle-check", t!("Ready").to_owned()),
			Some(s) if s.cancelled => ("ban", t!("Query was cancelled").to_owned()),
			Some(s) if s.errors > 0 && last_was_parse.get() => ("circle-x", t!("Parse found errors").to_owned()),
			Some(_) if last_was_parse.get() => ("circle-check", t!("Parse completed successfully").to_owned()),
			Some(s) if s.errors > 0 => ("circle-x", t!("Query completed with errors").to_owned()),
			Some(_) => ("circle-check", t!("Query executed successfully").to_owned()),
		},
	};
	let status_facts = move || {
		let mut facts = Vec::new();
		let n = open_tran();
		if n > 0 {
			facts.push(tn!(n, "{n} open transaction", "{n} open transactions"));
		}
		here.with(|s| {
			if let Some(s) = s {
				facts.push(format!("{} ({})", s.name, s.info.product_name()));
				if let Session::Open { spid, .. } = session.get() {
					facts.push(format!("{} ({spid})", s.login));
				}
			}
		});
		facts.push(current_db.get());
		if let Some(s) = summary.get().filter(|_| !busy.get()) {
			facts.push(clock(s.elapsed_ms));
			if grids.with(|g| !g.is_empty()) {
				facts.push(rows_text(rows_so_far()));
			}
		}
		facts
	};
	let layout = settings.layout;
	let open_menu = use_context::<crate::features::shell::menubar::OpenMenu>();
	let output_tab = move |which: Pane, label: &'static str, name: &'static str| {
		view! {
			<button
				role="tab"
				aria-selected=move || (pane.get() == which).to_string()
				tabindex=move || if pane.get() == which { "0" } else { "-1" }
				on:click=move |_| pane.set(which)
			>
				{icon(name)}
				{label}
			</button>
		}
	};

	view! {
		<div
			class="query-window"
			class:beside=layout.results_beside
			class:results-hidden=move || results_hidden.get()
			style=("--script", move || format!("minmax(0, {}fr)", layout.script_share.get()))
			style=("--results", move || format!("minmax(0, {}fr)", 100 - layout.script_share.get()))
			on:focusin=move |_| check_metadata()
		>
			<div
				class="query-toolbar"
				role="toolbar"
				aria-label=t!("Query")
				on:contextmenu=move |ev| {
					if let Some(menu) = open_menu {
						menu.at(crate::features::shell::menubar::Top::Toolbar, &ev);
					}
				}
			>
				<button
					class="primary execute"
					title=t!("Execute (F5)")
					disabled=move || !ready.get()
					on:click=move |_| execute.notify()
				>
					{icon("play")}
					{t!("Execute")}
					<kbd aria-hidden="true">"F5"</kbd>
				</button>
				<Show when=move || is_running.get()>
					<button title=t!("Cancel executing query (Alt+Break)") on:click=move |_| stop_script()>
						{icon("square")}
						{t!("Stop")}
					</button>
				</Show>
				<span class="query-db">
					{icon("database")}
					<select
						aria-label=t!("Database")
						title=t!("Available databases")
						disabled=move || !ready.get()
						on:focus=move |_| load_databases()
						on:mousedown=move |_| load_databases()
						on:change=move |ev| change_database(event_target_value(&ev))
					>
						{move || {
							let current = current_db.get();
							let mut names = databases.get();
							if !names.contains(&current) {
								names.insert(0, current.clone());
							}
							names
								.into_iter()
								.map(|name| {
									let selected = name == current;
									view! {
										<option value=name.clone() selected=selected>
											{name.clone()}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</span>
				{move || crate::features::query::toolbar::buttons(doc, commands)}
				<Show when=move || output.get() != Output::Grid>
					<button
						class="flat"
						aria-pressed="true"
						title=t!("Back to results in a grid (Ctrl+D)")
						on:click=move |_| output.set(Output::Grid)
					>
						{icon("file-text")}
						{move || if output.get() == Output::File { t!("Results to file") } else { t!("Results to text") }}
					</button>
				</Show>
				<label
					class="hold-writes"
					title=t!("Changes wait in a transaction until you commit (SET IMPLICIT_TRANSACTIONS ON)")
				>
					{t!("Hold writes")}
					<input
						type="checkbox"
						role="switch"
						class="switch"
						disabled=move || !ready.get()
						prop:checked=move || options.with(|o| o.set.implicit_transactions)
						on:change=move |ev| hold_writes(event_target_checked(&ev))
					/>
				</label>
			</div>
			<QueryEditor
				initial=initial
				on_execute=Callback::new(run)
				execute=execute
				go_to=go_to
				api=editor
				on_change=on_change
				complete=complete
				hover=hover
				signature=signature
				lint=lint
			/>
			// Always a row of the window's grid; empty while nothing is open.
			<div class="tran-row">
				<Show when=move || newer.with(Option::is_some)>
					<div class="tran-bar" role="alert">
						{icon("triangle-alert")}
						<div class="grow">
							<strong>
								{move || {
									let name = place.with(|p| p.as_ref().map(|p| p.name.clone()).unwrap_or_default());
									t!("{name} was changed by another program", name = name)
								}}
							</strong>
							<span class="muted">
								{move || {
									if docs.unsaved.with(|u| u.contains(&doc)) {
										t!("Loading it drops the changes you made here. Undo brings them back.")
									} else {
										t!("This window shows it as it was before.")
									}
								}}
							</span>
						</div>
						<button on:click=move |_| keep_mine()>{t!("Keep this one")}</button>
						<button class="primary" on:click=move |_| load_again()>
							{icon("refresh-cw")}
							{t!("Load it again")}
						</button>
					</div>
				</Show>
				<Show when=move || { open_tran() > 0 }>
					<div class="tran-bar" role="alert">
						{icon("triangle-alert")}
						<div class="grow">
							<strong>
								{move || {
									let rows = docs.held_rows.with(|h| h.get(&doc).copied().unwrap_or(0));
									if rows == 0 {
										t!("A transaction is open").to_owned()
									} else {
										t!("{rows} changed, not committed", rows = rows_text(rows))
									}
								}}
							</strong>
							<span class="muted">
								{move || {
									if on_production() {
										t!("Others on this production server may wait for these locks until you commit or roll back.")
									} else {
										t!("Nobody else sees the changes, and their locks stay, until you commit or roll back.")
									}
								}}
							</span>
						</div>
						<button
							disabled=move || !ready.get()
							on:click=move |_| settle("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;", t!("Rolled back."))
						>
							{icon("undo-2")}
							{t!("Roll back")}
						</button>
						<button
							class="primary"
							disabled=move || !ready.get()
							on:click=move |_| settle("IF @@TRANCOUNT > 0 COMMIT TRANSACTION;", t!("Committed."))
						>
							{icon("check")}
							{t!("Commit")}
						</button>
					</div>
				</Show>
				<Show when=move || {
					stepping.shows()
				}>
					{move || {
						crate::lazy::steps_bar(stepping, Signal::derive(move || ready.get()), Callback::new(move |()| run_step()))
					}}
				</Show>
			</div>
			<section class="query-output">
				<div class="output-bar">
					<div
						class="output-tabs"
						role="tablist"
						aria-label=t!("Output")
						on:keydown=move |ev| ssmw_ui_kit::tab_keys(&ev)
					>
						{output_tab(Pane::Results, t!("Results"), "table-2")}
						{output_tab(Pane::Messages, t!("Messages"), "message-square-text")}
						<Show when=move || !plans.with(Vec::is_empty)>{output_tab(Pane::Plan, t!("Execution plan"), "map")}</Show>
						<Show when=move || {
							!live.with(Vec::is_empty)
						}>{output_tab(Pane::Live, t!("Live statistics"), "activity")}</Show>
						<Show when=move || {
							client_stats.get() && !trials.with(Vec::is_empty)
						}>{output_tab(Pane::ClientStats, t!("Client statistics"), "chart-no-axes-column")}</Show>
						<Show when=move || has_spatial.get()>{output_tab(Pane::Spatial, t!("Spatial results"), "map-pin")}</Show>
					</div>
					<Show when=move || {
						pane.get() == Pane::Results && output.get() == Output::Grid && grids.with(Vec::len) == 1
					}>
						<ResultActions grids=grids index=0 on_copy=Callback::new(move |()| copy_results.notify()) />
					</Show>
				</div>
				<Show when=move || pane.get() == Pane::ClientStats && client_stats.get()>
					<div class="output-body" role="tabpanel" aria-label=t!("Client statistics")>
						{move || crate::lazy::client_stats(trials)}
					</div>
				</Show>
				<Show when=move || pane.get() == Pane::Spatial && has_spatial.get()>
					<div class="output-body spatial-body" role="tabpanel" aria-label=t!("Spatial results")>
						{move || crate::lazy::spatial_view(grids)}
					</div>
				</Show>
				<div
					class="output-body results-body"
					role="tabpanel"
					aria-label=t!("Results")
					hidden=move || pane.get() != Pane::Results
				>
					<Show when=move || busy.get()>
						<div class="running">
							{icon("loader-circle spin")}
							<span class="grow">
								{move || {
									let rows = rows_so_far();
									let time = so_far(elapsed.get());
									if rows == 0 {
										t!("Running for {time}", time = time)
									} else {
										t!("Running for {time}, {0} rows so far", time = time, 0 = thousands(rows))
									}
								}}
							</span> <button disabled=move || !is_running.get() on:click=move |_| stop_script()>
								{icon("square")}
								{t!("Stop")}
							</button>
						</div>
						<Show when=move || grids.with(Vec::is_empty)>
							<div aria-hidden="true">
								{(0..4)
									.map(|_| {
										view! {
											<div class="skeleton">
												<i />
												<i />
												<i />
											</div>
										}
									})
									.collect_view()}
							</div>
						</Show>
					</Show>
					<Show
						when=move || output.get() == Output::Grid
						fallback=move || {
							if output.get() == Output::File {
								view! {
									<div class="blank">
										{icon("download")} <strong>{t!("Results go to a file")}</strong>
										<p>{t!("They are saved to a .csv file when the query completes.")}</p>
									</div>
								}
									.into_any()
							} else {
								view! {
									<pre class="results-text">
										{move || grids.with(|g| g.iter().map(results_text).collect::<Vec<_>>().join("\n"))}
									</pre>
								}
									.into_any()
							}
						}
					>
						<For each=move || 0..grids.with(Vec::len) key=|i| *i let:index>
							<ResultGrid
								grids=grids
								index=index
								fill=Signal::derive(move || grids.with(Vec::len) == 1)
								copy_asked=copy_results
							/>
						</For>
						<Show when=move || { !busy.get() && grids.with(|g| g.len() == 1 && g[0].loaded == 0) }>
							<div class="blank">{icon("table-2")} <strong>{t!("The query worked but found no rows")}</strong></div>
						</Show>
						<Show when=move || !busy.get() && grids.with(Vec::is_empty)>
							<div class="blank">
								{icon("table-2")}
								{move || {
									if summary.with(Option::is_some) {
										view! {
											<strong>{t!("Nothing to show as rows")}</strong>
											<p>{t!("Messages has what SQL Server said.")}</p>
										}
											.into_any()
									} else {
										view! {
											<strong>{t!("Run the query to see rows here")}</strong>
											<p>{t!("F5 runs everything, or only what you select.")}</p>
										}
											.into_any()
									}
								}}
							</div>
						</Show>
					</Show>
				</div>
				<div
					class="output-body plan-body"
					role="tabpanel"
					aria-label=t!("Execution plan")
					hidden=move || pane.get() != Pane::Plan
				>
					// Loaded with the first plan: most windows never show one.
					<Show when=move || {
						!plans.with(Vec::is_empty)
					}>
						{move || {
							crate::lazy::plan_view(
								plans.into(),
								Callback::new(move |text: String| {
									docs.open_query(connection, plan_server.get_value(), Some(current_db.get_untracked()), Some(text));
								}),
							)
						}}
					</Show>
				</div>
				<div
					class="output-body plan-body"
					role="tabpanel"
					aria-label=t!("Live statistics")
					hidden=move || pane.get() != Pane::Live
				>
					<Show when=move || {
						!live.with(Vec::is_empty)
					}>{move || crate::lazy::plan_view(live.into(), Callback::new(|_: String| {}))}</Show>
				</div>
				<div
					class="output-body messages"
					role="tabpanel"
					aria-label=t!("Messages")
					hidden=move || pane.get() != Pane::Messages
				>
					{move || {
						lines
							.get()
							.into_iter()
							.map(|line| match line {
								Line::Info(text) => view! { <p>{text}</p> }.into_any(),
								Line::Error { header, text, line } => {
									view! {
										<div class="message-error">
											{icon("circle-x")} <strong>{text}</strong> <p>{header}</p>
											{line
												.map(|line| {
													view! {
														<button on:click=move |_| {
															go_to.set(Some(line));
														}>{t!("Go to line {line}", line = line)}</button>
													}
												})}
										</div>
									}
										.into_any()
								}
							})
							.collect_view()
					}}
				</div>
			</section>
			<Show when=move || {
				show_options.get()
			}>
				{move || {
					let on_cancel = Callback::new(move |()| show_options.set(false));
					let on_default = defaults.map(|d| Callback::new(move |chosen: WindowOptions| d.set(chosen)));
					let on_script = Callback::new(move |set: QueryOptions| {
						show_options.set(false);
						docs.open_query(connection, server_name.get_value(), Some(current_db.get_untracked()), Some(script(&set)));
					});
					let on_apply = Callback::new(move |chosen: WindowOptions| {
						show_options.set(false);
						let Session::Open { query, .. } = session.get_untracked() else {
							return;
						};
						spawn_local(async move {
							match api
								.call(QueryCall::SetOptions {
									query,
									options: chosen.set.clone(),
								})
								.await
							{
								Ok(_) => options.set(chosen),
								Err(e) => {
									lines
										.update(|l| {
											l.push(Line::Error {
												header: t!("Query options weren't applied").into(),
												text: e.message,
												line: None,
											});
										});
									pane.set(Pane::Messages);
								}
							}
						});
					});
					crate::lazy::options_dialog(options.get_untracked(), on_apply, on_script, on_cancel, on_default)
				}}
			</Show>
			<Show when=move || {
				template_values.get()
			}>
				{move || {
					crate::lazy::template_values_dialog(
						editor.text(),
						Callback::new(move |filled: String| {
							template_values.set(false);
							editor.set_text(&filled);
						}),
						Callback::new(move |()| template_values.set(false)),
					)
				}}
			</Show>
			<Show when=move || {
				save_to_scripts.get()
			}>
				{move || {
					crate::lazy::save_script_dialog(
						doc,
						save_to_scripts,
						Callback::new(move |()| editor.text()),
						Callback::new(move |path: ssmw_domain::scripts::ScriptPath| {
							mark_saved(editor.text());
							docs.rename(doc, path.name().to_owned());
							file_name.set(path.name().to_owned());
						}),
					)
				}}
			</Show>
			<Show when=move || change_connection.get()>
				<Dialog label=t!("Change connection") on_close=Callback::new(move |()| change_connection.set(false))>
					<h2>{t!("Change connection")}</h2>
					<p class="muted">
						{t!(
							"The script moves to a new window on the server you pick, in its default database; this window closes."
						)}
					</p>
					<div class="connection-choices">
						{move || {
							let servers = other_servers();
							if servers.is_empty() {
								return view! {
									<p class="empty">{t!("No other server is connected: connect one from Servers first.")}</p>
								}
									.into_any();
							}
							servers
								.into_iter()
								.map(|(target, name)| {
									let label = name.clone();
									view! {
										<button on:click=move |_| {
											change_connection.set(false);
											docs.repoint(doc, target, name.clone(), editor.text());
										}>{label}</button>
									}
								})
								.collect_view()
								.into_any()
						}}
					</div>
					<div class="modal-actions">
						<button on:click=move |_| change_connection.set(false)>{t!("Cancel")}</button>
					</div>
				</Dialog>
			</Show>
			<Show when=move || !results_hidden.get()>
				<crate::layout::ShareSplitter
					share=layout.script_share
					below=Signal::derive(move || !layout.results_beside.get())
					label=t!("Resize the results")
					fixed=48.0
				/>
			</Show>
			<div
				class="query-status"
				// With two windows side by side, the one that is used tells its state.
				hidden=move || docs.active.get() != doc
				class:failed=move || summary.with(|s| s.as_ref().is_some_and(|s| s.errors > 0)) && !busy.get()
				class:open-tran=move || { open_tran() > 0 }
				class:on-production=on_production
				role="status"
			>
				<span class="status-message">{move || icon(state().0)} {move || state().1}</span>
				{move || status_facts().into_iter().map(|f| view! { <span>{f}</span> }).collect_view()}
			</div>
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::{clock, so_far, sp_help};

	#[test]
	fn times_read_like_a_clock() {
		assert_eq!(clock(214), "00:00:00.214");
		assert_eq!(clock(3_727_009), "01:02:07.009");
		assert_eq!((so_far(4).as_str(), so_far(125).as_str()), ("4 s", "2 min 5 s"));
	}

	#[test]
	fn alt_f1_quotes_the_selected_name() {
		assert_eq!(sp_help("  "), "EXEC sp_help;");
		assert_eq!(sp_help(" sales.Customer\n"), "EXEC sp_help N'sales.Customer';");
		assert_eq!(sp_help("O'Brien"), "EXEC sp_help N'O''Brien';");
	}
}
