//! One script on several servers: on each its own connection, at most a few at a time. Results with the same columns
//! become one grid whose first column names the server; every message says which server it is from.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::RegistrationId;
use ssmw_domain::connection::{EnvironmentKind, ServerRegistration};
use ssmw_domain::query::{Column, ExecBatch, ExecSummary, QueryEvent, RowBatch, Value};
use ssmw_protocol::{CallId, CatalogCall, ConnectionId, QueryCall, QueryId, Reply};
use ssmw_tsql::readonly::read_only;
use ssmw_tsql::{OnError, SplitOptions, split_batches};
use ssmw_ui_kit::{Question, icon};

use crate::connection::{Api, use_link};
use crate::documents::use_documents;
use crate::features::query::editor::{EditorApi, QueryEditor};
use crate::features::query::options::WindowOptions;
use crate::features::query::results::{Grid, ResultActions, ResultGrid, rows_text, thousands};
use crate::workspace::{OpenServers, custom_color, environment_badge, environment_class, use_open_servers};

/// Servers that work at the same time.
const AT_ONCE: usize = 8;

/// Where a server stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
	Waiting,
	Connecting,
	Running(u64),
	Done { rows: u64, errors: u32, ms: u64 },
	Stopped,
	Failed(String),
}

/// A server's connection and the session its scripts run in.
#[derive(Debug, Clone)]
struct Held {
	connection: ConnectionId,
	/// Opened for this window: closed with it.
	ours: bool,
	query: QueryId,
	database: String,
	open_transactions: u32,
}

/// One result set of one server, as it came.
#[derive(Debug, Default)]
struct Came {
	columns: Vec<Column>,
	batches: Vec<RowBatch>,
	rows: u64,
	truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
	server: String,
	text: String,
	/// `Msg 208, Level 16, …`, and the line of the editor.
	error: Option<(String, Option<u32>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
	Results,
	Messages,
}

/// The rows with the server's name in front.
fn named(batch: RowBatch, server: &str) -> RowBatch {
	let mut name = RowBatch::new(1);
	for _ in 0..batch.len() {
		name.push(&[Value::Text(server.to_owned())]);
	}
	let mut columns = name.columns;
	columns.extend(batch.columns);
	RowBatch {
		rows: batch.rows,
		columns,
	}
}

/// All servers' results: the first one's of each go together when their columns have the same names, and so on.
#[derive(Debug, Default)]
struct Together {
	/// Which result of a server each grid holds.
	places: Vec<usize>,
}

impl Together {
	fn add(&mut self, grids: &mut Vec<Grid>, server: &str, results: Vec<Came>) {
		for (place, came) in results.into_iter().enumerate() {
			let names = |c: &[Column]| c.iter().map(|c| c.name.to_lowercase()).collect::<Vec<_>>();
			let wanted = names(&came.columns);
			let fits = |(at, g): (usize, &Grid)| self.places[at] == place && names(&g.columns[1..]) == wanted;
			let at = grids.iter().enumerate().position(fits).unwrap_or_else(|| {
				let mut columns = vec![Column {
					name: t!("Server").to_owned(),
					nullable: false,
					type_name: "nvarchar(128)".to_owned(),
				}];
				columns.extend(came.columns);
				// In the order of the results, the later columns of a place behind the first ones.
				let at = self.places.partition_point(|p| *p <= place);
				self.places.insert(at, place);
				grids.insert(at, Grid::new(columns));
				at
			});
			let grid = &mut grids[at];
			for batch in came.batches {
				grid.push(named(batch, server));
			}
			grid.total += came.rows;
			grid.truncated |= came.truncated;
		}
	}
}

/// What the window's parts share.
#[derive(Clone, Copy)]
struct Shared {
	api: Api,
	open: OpenServers,
	stages: RwSignal<HashMap<RegistrationId, Stage>>,
	held: StoredValue<HashMap<RegistrationId, Held>>,
	calls: StoredValue<HashMap<RegistrationId, CallId>>,
	stopping: StoredValue<bool>,
	lines: RwSignal<Vec<Line>>,
	grids: RwSignal<Vec<Grid>>,
	together: StoredValue<Together>,
}

/// Closes a session, and its connection when it was made for it.
async fn let_go(api: Api, held: Held) {
	let _ = api.call(QueryCall::Close { query: held.query }).await;
	if held.ours {
		let _ = api
			.call(CatalogCall::Disconnect {
				connection: held.connection,
			})
			.await;
	}
}

fn unexpected() -> String {
	t!("unexpected reply").to_owned()
}

impl Shared {
	/// `false`: the window is gone.
	fn stage(self, server: RegistrationId, stage: Stage) -> bool {
		let set = |s: &mut HashMap<RegistrationId, Stage>| s.insert(server, stage);
		self.stages.try_update(set).is_some()
	}

	fn is_stopping(self) -> bool {
		self.stopping.try_get_value().unwrap_or(true)
	}

	/// The server's session, in `database` (empty: wherever the login starts, or the last script left it).
	async fn session(self, server: &ServerRegistration, database: &str) -> Result<Held, String> {
		let there = self.held.try_with_value(|h| h.get(&server.id).cloned()).flatten();
		if let Some(mut held) = there {
			if !database.is_empty() && held.database != database {
				let call = QueryCall::UseDatabase {
					query: held.query,
					database: database.to_owned(),
				};
				match self.api.call(call).await {
					Ok(Reply::DatabaseChanged { database }) => held.database = database,
					Ok(_) => return Err(unexpected()),
					Err(e) => return Err(e.message),
				}
			}
			return Ok(held);
		}
		let is_open = self
			.open
			.with_untracked(|o| o.iter().find(|s| s.server == server.id).map(|s| s.connection));
		let connection = if let Some(connection) = is_open {
			connection
		} else {
			let call = CatalogCall::Connect {
				server: server.id,
				login: None,
				secret: None,
			};
			match self.api.call(call).await {
				Ok(Reply::Connected { connection, .. }) => connection,
				Ok(_) => return Err(unexpected()),
				Err(e) if e.message == "password required" || crate::features::servers::needs_entra(&e.message) => {
					return Err(t!("It asks who you are: open it on the Servers page, then run this again.").to_owned());
				}
				Err(e) => return Err(e.message),
			}
		};
		let ours = is_open.is_none();
		let call = QueryCall::Open {
			connection,
			database: (!database.is_empty()).then(|| database.to_owned()),
			quiet: false,
		};
		let opened = match self.api.call(call).await {
			Ok(Reply::QueryOpened { query, database, .. }) => Ok(Held {
				connection,
				ours,
				query,
				database,
				open_transactions: 0,
			}),
			Ok(_) => Err(unexpected()),
			Err(e) => Err(e.message),
		};
		if opened.is_err() && ours {
			let _ = self.api.call(CatalogCall::Disconnect { connection }).await;
		}
		let held = opened?;
		// The window was closed meanwhile.
		let kept = self.held.try_update_value(|h| h.insert(server.id, held.clone()));
		if kept.is_none() {
			let_go(self.api, held).await;
			return Err(String::new());
		}
		Ok(held)
	}

	/// Runs the script on one server.
	async fn run(self, server: ServerRegistration, database: String, batches: Rc<Vec<ExecBatch>>, max_rows: u64) {
		let id = server.id;
		let name = server.name.to_string();
		if !self.stage(id, Stage::Connecting) {
			return;
		}
		let held = match self.session(&server, &database).await {
			Ok(held) => held,
			Err(why) => {
				self.say(&name, why.clone(), Some((t!("Not connected").to_owned(), None)));
				self.stage(id, Stage::Failed(why));
				return;
			}
		};
		if self.is_stopping() {
			self.stage(id, Stage::Stopped);
			return;
		}
		self.stage(id, Stage::Running(0));
		let came = Rc::new(RefCell::new(Vec::<Came>::new()));
		let on_event = {
			let (came, batches, name) = (came.clone(), batches.clone(), name.clone());
			let start = std::cell::Cell::new(0_u32);
			let seen = std::cell::Cell::new(0_u64);
			move |event: QueryEvent| match event {
				QueryEvent::BatchStarted { batch, .. } => {
					start.set(batches.get(batch as usize).map_or(0, |b| b.start_line));
				}
				QueryEvent::ResultSet { columns } => came.borrow_mut().push(Came {
					columns,
					..Came::default()
				}),
				QueryEvent::Rows(batch) => {
					seen.set(seen.get() + batch.len() as u64);
					self.stage(id, Stage::Running(seen.get()));
					if let Some(last) = came.borrow_mut().last_mut() {
						last.batches.push(batch);
					}
				}
				QueryEvent::ResultEnd {
					rows,
					truncated,
					counted,
				} => {
					if let Some(last) = came.borrow_mut().last_mut() {
						last.rows = rows;
						last.truncated = truncated;
					}
					if counted {
						self.say(&name, super::window::plural_rows(rows), None);
					}
				}
				QueryEvent::RowsAffected(n) => self.say(&name, super::window::plural_rows(n), None),
				QueryEvent::Message(m) if m.is_error() => {
					let header = super::window::error_header(&m, start.get());
					let line = super::window::editor_line(&m, start.get());
					self.say(&name, m.text, Some((header, line)));
				}
				QueryEvent::Message(m) => self.say(&name, m.text, None),
				QueryEvent::BatchFinished { .. } | QueryEvent::Plan(_) => {}
			}
		};
		let call = QueryCall::Execute {
			query: held.query,
			batches: batches.to_vec(),
			max_rows,
		};
		let started = move |call| {
			let _ = self.calls.try_update_value(|c| c.insert(id, call));
		};
		let result = self.api.stream(call, Rc::new(on_event), started).await;
		let _ = self.calls.try_update_value(|c| c.remove(&id));
		let rows = came.borrow().iter().map(|c| c.rows).sum();
		let results = came.take();
		let _ = self.together.try_update_value(|t| {
			self.grids.try_update(|g| t.add(g, &name, results));
		});
		match result {
			Ok(Reply::Executed(ExecSummary {
				database,
				open_transactions,
				elapsed_ms,
				errors,
				cancelled,
			})) => {
				let _ = self.held.try_update_value(|h| {
					if let Some(held) = h.get_mut(&id) {
						held.database = database;
						held.open_transactions = open_transactions.unwrap_or(0);
					}
				});
				self.stage(
					id,
					if cancelled {
						Stage::Stopped
					} else {
						Stage::Done {
							rows,
							errors,
							ms: elapsed_ms,
						}
					},
				);
			}
			Ok(_) => {
				self.stage(id, Stage::Failed(unexpected()));
			}
			Err(e) => {
				// The next run makes a new session.
				let gone = self.held.try_update_value(|h| h.remove(&id)).flatten();
				if let Some(held) = gone {
					let_go(self.api, held).await;
				}
				self.say(&name, e.message.clone(), Some(("SSMW".to_owned(), None)));
				self.stage(id, Stage::Failed(e.message));
			}
		}
	}

	fn say(self, server: &str, text: String, error: Option<(String, Option<u32>)>) {
		let line = Line {
			server: server.to_owned(),
			text,
			error,
		};
		let _ = self.lines.try_update(|l| l.push(line));
	}
}

/// The batches of a script; `Err`: what is wrong with it, and in which line.
fn batches_of(sql: &str, offset: u32) -> Result<Vec<ExecBatch>, (String, Option<u32>)> {
	let split = split_batches(sql, &SplitOptions::default())
		.map_err(|e| (e.to_string(), u32::try_from(e.line()).ok().map(|l| offset + l + 1)))?;
	let batches = split.into_iter().map(|b| ExecBatch {
		text: b.text,
		start_line: offset + u32::try_from(b.start_line).unwrap_or(u32::MAX),
		repeat: b.repeat,
		stop_on_error: b.on_error == OnError::Exit,
		always: false,
	});
	Ok(batches.collect())
}

#[component]
#[allow(clippy::too_many_lines, reason = "one window, its parts in order")]
pub(crate) fn ManyServers(doc: u32, chosen: Vec<RegistrationId>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let confirm = ssmw_ui_kit::use_confirm();
	let shared = Shared {
		api,
		open: use_open_servers(),
		stages: RwSignal::new(HashMap::new()),
		held: StoredValue::new(HashMap::new()),
		calls: StoredValue::new(HashMap::new()),
		stopping: StoredValue::new(false),
		lines: RwSignal::new(Vec::new()),
		grids: RwSignal::new(Vec::new()),
		together: StoredValue::new(Together::default()),
	};
	let (grids, lines, stages) = (shared.grids, shared.lines, shared.stages);
	let servers = RwSignal::new(None::<Result<Vec<ServerRegistration>, String>>);
	let ticked = RwSignal::new(chosen.iter().copied().collect::<HashSet<_>>());
	let filter = RwSignal::new(String::new());
	let database = RwSignal::new(String::new());
	let busy = RwSignal::new(false);
	let pane = RwSignal::new(Pane::Results);
	let execute = Trigger::new();
	let go_to = RwSignal::new(None::<u32>);
	let copy_results = Trigger::new();
	let max_rows = use_context::<crate::settings::Settings>().map_or(WindowOptions::default().max_rows, |s| {
		s.query.with_untracked(|d| d.max_rows)
	});

	Effect::new(move |_| {
		docs.catalog_version.track();
		let first = chosen.clone();
		spawn_local(async move {
			let read = match api.call(CatalogCall::Home).await {
				Ok(Reply::Home {
					mut servers, shared, ..
				}) => {
					servers.extend(shared.into_iter().map(|s| s.server));
					Ok(servers)
				}
				Ok(_) => Err(unexpected()),
				Err(e) => Err(e.message),
			};
			let read = read.map(|mut list| {
				// Those it was opened for come first.
				list.sort_by_key(|s| (!first.contains(&s.id), s.name.as_str().to_lowercase()));
				list
			});
			let _ = servers.try_set(Some(read));
		});
	});
	// A reconnect found the connections gone: the next run makes new ones.
	let lost = api.lost();
	Effect::new(move |seen: Option<u32>| {
		let now = lost.get();
		if seen.is_some_and(|before| before != now) {
			shared.held.update_value(HashMap::clear);
			docs.open_transactions.update(|m| {
				m.remove(&doc);
			});
		}
		now
	});
	on_cleanup(move || {
		let _ = shared
			.calls
			.try_with_value(|c| c.values().for_each(|id| api.cancel(*id)));
		let held = shared.held.try_update_value(std::mem::take).unwrap_or_default();
		spawn_local(async move {
			for held in held.into_values() {
				let_go(api, held).await;
			}
		});
	});

	let start = move |to: Vec<ServerRegistration>, batches: Vec<ExecBatch>| {
		busy.set(true);
		shared.stopping.set_value(false);
		lines.set(Vec::new());
		grids.set(Vec::new());
		shared.together.set_value(Together::default());
		stages.set(to.iter().map(|s| (s.id, Stage::Waiting)).collect());
		pane.set(Pane::Results);
		let batches = Rc::new(batches);
		let database = database.get_untracked().trim().to_owned();
		let workers = to.len().min(AT_ONCE);
		let queue = Rc::new(RefCell::new(VecDeque::from(to)));
		let left = Rc::new(std::cell::Cell::new(workers));
		for _ in 0..workers {
			let (queue, batches, database, left) = (queue.clone(), batches.clone(), database.clone(), left.clone());
			spawn_local(async move {
				loop {
					let next = queue.borrow_mut().pop_front();
					let Some(server) = next else { break };
					if shared.is_stopping() {
						shared.stage(server.id, Stage::Stopped);
						continue;
					}
					shared.run(server, database.clone(), batches.clone(), max_rows).await;
				}
				left.set(left.get() - 1);
				if left.get() > 0 || busy.try_set(false).is_some() {
					return;
				}
				let open = shared
					.held
					.with_value(|h| h.values().map(|h| h.open_transactions).sum());
				docs.open_transactions.update(|m| {
					m.insert(doc, open);
				});
				if grids.with_untracked(Vec::is_empty) || lines.with_untracked(|l| l.iter().any(|l| l.error.is_some())) {
					pane.set(Pane::Messages);
				}
			});
		}
	};
	let run = move |(sql, offset): (String, u32)| {
		if busy.get_untracked() {
			return;
		}
		let to: Vec<ServerRegistration> = servers.with_untracked(|s| {
			let all = s.iter().flatten().flatten();
			all
				.filter(|s| ticked.with_untracked(|t| t.contains(&s.id)))
				.cloned()
				.collect()
		});
		if to.is_empty() {
			return;
		}
		let batches = match batches_of(&sql, offset) {
			Ok(batches) => batches,
			Err((text, line)) => {
				lines.set(vec![Line {
					server: String::new(),
					text,
					error: Some((t!("A fatal scripting error occurred.").to_owned(), line)),
				}]);
				pane.set(Pane::Messages);
				return;
			}
		};
		let production: Vec<String> = to
			.iter()
			.filter(|s| s.environment.kind == EnvironmentKind::Production)
			.map(|s| s.name.to_string())
			.collect();
		if production.is_empty() || batches.iter().all(|b| read_only(&b.text).is_ok()) {
			start(to, batches);
			return;
		}
		let mut question = Question::new(
			&t!(
				"This script can change data. Run it on {0}, production servers among them?",
				0 = tn!(to.len(), "{n} server", "{n} servers")
			),
			t!("Run"),
		)
		.danger();
		question.detail = t!("Production: {0}", 0 = production.join(", "));
		confirm.ask(question, move || start(to, batches));
	};
	let stop = move |_| {
		shared.stopping.set_value(true);
		shared.calls.with_value(|c| c.values().for_each(|id| api.cancel(*id)));
	};

	let shown = move || {
		let needle = filter.with(|f| f.trim().to_lowercase());
		servers.with(|s| {
			let all = s.iter().flatten().flatten();
			all
				.filter(|s| s.name.as_str().to_lowercase().contains(&needle))
				.cloned()
				.collect::<Vec<_>>()
		})
	};
	let list = move || {
		if let Some(Err(e)) = servers.get() {
			return view! {
				<p class="auth-error" role="alert">
					{e}
				</p>
			}
			.into_any();
		}
		let rows = shown().into_iter().map(|s| {
			let id = s.id;
			let color = custom_color(s.environment);
			let badge = environment_badge(s.environment);
			view! {
				<li>
					<label class="check">
						<input
							type="checkbox"
							disabled=move || busy.get()
							prop:checked=move || ticked.with(|t| t.contains(&id))
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								ticked
									.update(|t| {
										if on {
											t.insert(id);
										} else {
											t.remove(&id);
										}
									});
							}
						/>
						<bdi class="grow">{s.name.to_string()}</bdi>
						{(!badge.is_empty())
							.then(|| {
								view! {
									<span
										class=format!("env-badge {}", environment_class(s.environment))
										style:--env=color.unwrap_or_default()
									>
										{badge}
									</span>
								}
							})}
					</label>
					{move || stages.with(|s| s.get(&id).cloned()).map(stage_view)}
				</li>
			}
		});
		view! { <ul>{rows.collect_view()}</ul> }.into_any()
	};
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
	let count = move || {
		servers.with(|s| {
			let all = s.iter().flatten().flatten();
			ticked.with(|t| all.filter(|s| t.contains(&s.id)).count())
		})
	};
	let status = move || {
		let (done, bad, all) = stages.with(|s| {
			let ended = |s: &&Stage| matches!(s, Stage::Done { .. } | Stage::Stopped | Stage::Failed(_));
			let bad = |s: &&Stage| matches!(s, Stage::Failed(_)) || matches!(s, Stage::Done { errors, .. } if *errors > 0);
			(
				s.values().filter(ended).count(),
				s.values().filter(bad).count(),
				s.len(),
			)
		});
		if busy.get() {
			(
				"loader-circle spin",
				t!("{0} of {1} servers finished", 0 = done, 1 = all),
			)
		} else if all == 0 {
			("circle-check", t!("Ready").to_owned())
		} else if bad > 0 {
			("circle-x", t!("Errors on {0} of {1} servers", 0 = bad, 1 = all))
		} else {
			("circle-check", t!("Finished on {0} servers", 0 = all))
		}
	};

	view! {
		<div class="many-servers">
			<aside class="many-list" aria-label=t!("Servers")>
				<input
					type="search"
					autocomplete="off"
					aria-label=t!("Filter by name")
					placeholder=t!("Filter")
					prop:value=move || filter.get()
					on:input=move |ev| filter.set(event_target_value(&ev))
				/>
				<label class="check">
					<input
						type="checkbox"
						disabled=move || busy.get()
						prop:checked=move || {
							let shown = shown();
							!shown.is_empty() && ticked.with(|t| shown.iter().all(|s| t.contains(&s.id)))
						}
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							let these = untrack(shown);
							ticked
								.update(|t| {
									for s in these {
										if on {
											t.insert(s.id);
										} else {
											t.remove(&s.id);
										}
									}
								});
						}
					/>
					{t!("All that match")}
				</label>
				{list}
			</aside>
			<div class="query-window">
				<div class="query-toolbar" role="toolbar" aria-label=t!("Query")>
					<button
						class="primary execute"
						title=t!("Execute (F5)")
						disabled=move || busy.get() || count() == 0
						on:click=move |_| execute.notify()
					>
						{icon("play")}
						{t!("Execute")}
						<kbd aria-hidden="true">"F5"</kbd>
					</button>
					<Show when=move || busy.get()>
						<button on:click=stop>{icon("square")} {t!("Stop")}</button>
					</Show>
					<label class="query-db" title=t!("Empty: where each login starts")>
						{icon("database")}
						<input
							type="text"
							maxlength="128"
							autocomplete="off"
							aria-label=t!("Database on every server")
							placeholder=t!("Default database")
							disabled=move || busy.get()
							bind:value=database
						/>
					</label>
					<span class="hint">{move || tn!(count(), "{n} server ticked", "{n} servers ticked")}</span>
				</div>
				<QueryEditor
					initial=""
					on_execute=Callback::new(run)
					execute=execute
					go_to=go_to
					api=EditorApi::new()
					lint=Callback::new(|text: String| ssmw_tsql::diagnostics::lexical(&text))
				/>
				<div class="tran-row" />
				<section class="query-output" aria-label=t!("Output")>
					<div class="output-bar">
						<div
							class="output-tabs"
							role="tablist"
							aria-label=t!("Output")
							on:keydown=move |ev| ssmw_ui_kit::tab_keys(&ev)
						>
							{output_tab(Pane::Results, t!("Results"), "table-2")}
							{output_tab(Pane::Messages, t!("Messages"), "message-square-text")}
						</div>
						<Show when=move || pane.get() == Pane::Results && grids.with(Vec::len) == 1>
							<ResultActions grids=grids index=0 on_copy=Callback::new(move |()| copy_results.notify()) />
						</Show>
					</div>
					<div
						class="output-body results-body"
						role="tabpanel"
						aria-label=t!("Results")
						hidden=move || pane.get() != Pane::Results
					>
						<For each=move || 0..grids.with(Vec::len) key=|i| *i let:index>
							<ResultGrid
								grids=grids
								index=index
								fill=Signal::derive(move || grids.with(Vec::len) == 1)
								copy_asked=copy_results
							/>
						</For>
						<Show when=move || !busy.get() && grids.with(Vec::is_empty)>
							<div class="blank">
								{icon("table-2")} <strong>{t!("Run the query to see rows here")}</strong>
								<p>{t!("It runs on every ticked server, and the first column says where a row is from.")}</p>
							</div>
						</Show>
					</div>
					<div
						class="output-body messages"
						role="tabpanel"
						aria-label=t!("Messages")
						hidden=move || pane.get() != Pane::Messages
					>
						{move || lines.get().into_iter().map(|l| line_view(l, go_to)).collect_view()}
					</div>
				</section>
				<footer class="query-status" role="status">
					<span class="status-message">{move || icon(status().0)} {move || status().1}</span>
					{move || {
						let rows = grids.with(|g| g.iter().map(|g| g.total).sum::<u64>());
						(rows > 0).then(|| view! { <span>{rows_text(rows)}</span> })
					}}
				</footer>
			</div>
		</div>
	}
}

fn stage_view(stage: Stage) -> impl IntoView {
	let (name, text, class) = match stage {
		Stage::Waiting => ("timer", t!("Waiting").to_owned(), "hint"),
		Stage::Connecting => ("loader-circle spin", t!("Connecting…").to_owned(), "hint"),
		Stage::Running(0) => ("loader-circle spin", t!("Running").to_owned(), "hint"),
		Stage::Running(rows) => ("loader-circle spin", rows_text(rows), "hint"),
		Stage::Done { rows, errors: 0, ms } => (
			"circle-check",
			format!("{} · {} ms", rows_text(rows), thousands(ms)),
			"hint",
		),
		Stage::Done { errors, .. } => ("circle-x", tn!(errors, "{n} error", "{n} errors"), "many-bad"),
		Stage::Stopped => ("ban", t!("Stopped").to_owned(), "hint"),
		Stage::Failed(why) => ("circle-x", why, "many-bad"),
	};
	view! { <div class=class>{icon(name)} <span>{text}</span></div> }
}

fn line_view(line: Line, go_to: RwSignal<Option<u32>>) -> AnyView {
	let server = (!line.server.is_empty()).then(|| view! { <bdi class="many-from">{line.server}</bdi> });
	let Some((header, at)) = line.error else {
		return view! { <p>{server} " " {line.text}</p> }.into_any();
	};
	view! {
		<div class="message-error">
			{icon("circle-x")} <strong>{server} " " {line.text}</strong> <p>{header}</p>
			{at
				.map(|at| {
					view! { <button on:click=move |_| go_to.set(Some(at))>{t!("Go to line {line}", line = at)}</button> }
				})}
		</div>
	}
	.into_any()
}

#[cfg(test)]
mod tests {
	use ssmw_domain::query::Cell;

	use super::*;

	fn came(names: &[&str], rows: &[i64]) -> Came {
		let mut batch = RowBatch::new(names.len());
		for n in rows {
			batch.push(&[Value::Int(*n)]);
		}
		Came {
			columns: names.iter().map(|n| Column::untyped(*n, true)).collect(),
			batches: vec![batch],
			rows: rows.len() as u64,
			truncated: false,
		}
	}

	#[test]
	fn the_same_columns_become_one_grid() {
		let mut grids = Vec::new();
		let mut together = Together::default();
		together.add(&mut grids, "a", vec![came(&["Id"], &[1, 2]), came(&["N", "M"], &[7])]);
		together.add(&mut grids, "b", vec![came(&["ID"], &[3]), came(&["Other"], &[8])]);
		together.add(&mut grids, "c", vec![came(&["Id"], &[])]);
		let names = |g: &Grid| g.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(" ");
		assert_eq!(
			grids.iter().map(names).collect::<Vec<_>>(),
			["Server Id", "Server N M", "Server Other"]
		);
		assert_eq!((grids[0].loaded, grids[0].total), (3, 3));
		let text = |row: usize| match grids[0].cell(row, 0) {
			Cell::Text(_, s) => s.to_owned(),
			_ => String::new(),
		};
		assert_eq!([text(0), text(1), text(2)], ["a", "a", "b"]);
		assert_eq!(grids[0].cell(2, 1), Cell::Int(3));
	}

	#[test]
	fn batches_know_their_lines() {
		let batches = batches_of("SELECT 1\nGO\nSELECT 2", 4).expect("two");
		assert_eq!(batches.iter().map(|b| b.start_line).collect::<Vec<_>>(), [4, 6]);
	}
}
