//! Activity Monitor: the server's load, who holds up whom, and its user sessions — what they run and wait on, and the
//! locks they hold — refreshed while the tab is in front. A session can be killed, its statement opened in a query
//! window, and the plan it is running looked at live.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::activity::{KillOutcome, Process, Processes};
use ssmw_domain::plan::Plan;
use ssmw_protocol::{ConnectionId, DiagnosticsCall, Reply};
use ssmw_ui_kit::{HeadColumn, KeyedRows, Sort, SortHead, SortKey, icon, sort_rows, tab_keys, tr};
use wasm_bindgen::JsCast as _;

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::monitoring::activity_active::active_table;
use crate::features::monitoring::activity_blocking::blocking_table;
use crate::features::monitoring::activity_locks::{LockList, locks_table};
use crate::features::monitoring::activity_stats::{
	ServerCounters, files_table, overview, queries_table, summary, waits_table,
};
use crate::features::query::plan::PlanView;
use crate::workspace::use_open_servers;

/// Refresh intervals in seconds; 0 = paused.
const INTERVALS: [u32; 5] = [0, 2, 5, 10, 30];
/// A followed live plan is read again this often (seconds).
const LIVE_EVERY: u32 = 2;

/// The Processes table's columns, in order.
const COLUMNS: [HeadColumn; 15] = [
	HeadColumn::number(n!("Session")),
	HeadColumn::text(n!("Login")),
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("State")),
	HeadColumn::text(n!("Command")),
	HeadColumn::text(n!("Wait type")),
	HeadColumn::number(n!("Wait ms")),
	HeadColumn::text(n!("Blocked by")),
	HeadColumn::number(n!("CPU ms")),
	HeadColumn::number(n!("Reads")),
	HeadColumn::number(n!("Writes")),
	HeadColumn::number(n!("Open tran")),
	HeadColumn::number(n!("% done")),
	HeadColumn::text(n!("Program")),
	HeadColumn::text(n!("Host")),
];

/// What a process sorts as in a column of [`COLUMNS`].
fn sort_key(p: &Process, column: usize) -> SortKey {
	match column {
		0 => SortKey::Number(f64::from(p.session_id)),
		1 => SortKey::text(&p.login),
		2 => SortKey::text(&p.database),
		3 => SortKey::text(&state(p).1),
		4 => SortKey::text(p.command.as_deref().unwrap_or_default()),
		5 => SortKey::text(p.wait_type.as_deref().unwrap_or_default()),
		6 => SortKey::wide(p.wait_ms),
		7 => SortKey::text(&blocked_text(p)),
		8 => SortKey::wide(p.cpu_ms),
		9 => SortKey::wide(p.reads),
		10 => SortKey::wide(p.writes),
		11 => SortKey::Number(f64::from(p.open_transactions)),
		12 => SortKey::optional(p.percent_complete),
		13 => SortKey::text(&p.program),
		_ => SortKey::text(&p.host),
	}
}

/// A session's state in a word, and the class of its mark.
pub(crate) fn state(p: &Process) -> (&'static str, String) {
	if p.blocked_by != 0 || p.blocker_kind.is_some() {
		("blocked", t!("Blocked").to_owned())
	} else if p.status == "sleeping" && p.open_transactions > 0 {
		("open", t!("Open tran").to_owned())
	} else {
		let mut name = p.status.clone();
		if let Some(first) = name.get_mut(0..1) {
			first.make_ascii_uppercase();
		}
		(if p.status == "sleeping" { "idle" } else { "busy" }, name)
	}
}

/// The session holding up the most others, and those waiting for it: who waits for it directly first, then who waits
/// for them.
fn chain(processes: &[Process]) -> Vec<Process> {
	let behind = |head: &Process| {
		let mut out = vec![head.clone()];
		let mut next = 0;
		while let Some(id) = out.get(next).map(|p| p.session_id) {
			for p in processes {
				if p.blocked_by == id && !out.iter().any(|o| o.session_id == p.session_id) {
					out.push(p.clone());
				}
			}
			next += 1;
		}
		out
	};
	processes
		.iter()
		.filter(|p| p.head_blocker)
		.map(behind)
		.max_by_key(Vec::len)
		.filter(|c| c.len() > 1)
		.unwrap_or_default()
}

/// `42 s`, `3 min`.
pub(crate) fn how_long(ms: i64) -> String {
	let seconds = ms / 1000;
	match seconds {
		..1 => format!("{ms} ms"),
		1..120 => t!("{seconds} s", seconds = seconds),
		_ => t!("{0} min", 0 = seconds / 60),
	}
}

fn visible(p: &Process, filter: &str, blocking_only: bool) -> bool {
	if blocking_only && p.blocked_by == 0 && !p.head_blocker && p.blocker_kind.is_none() {
		return false;
	}
	filter.is_empty()
		|| [&p.login, &p.host, &p.program, &p.database, &p.status]
			.iter()
			.any(|f| f.to_lowercase().contains(filter))
		|| p.session_id.to_string() == filter
}

/// By session id (the server's order) unless a column is chosen.
fn sorted(mut list: Vec<Process>, sort: Option<Sort>) -> Vec<Process> {
	list.sort_by_key(|p| p.session_id);
	sort_rows(&mut list, sort, sort_key);
	list
}

fn blocked_text(p: &Process) -> String {
	match (&p.blocker_kind, p.blocked_by) {
		(Some(kind), _) => kind.clone(),
		(None, 0) => String::new(),
		(None, by) => by.to_string(),
	}
}

#[component]
pub(crate) fn ActivityMonitor(doc: u32, connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = ssmw_ui_kit::use_confirm();
	let server =
		StoredValue::new(open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone())));
	let snapshot = RwSignal::new(None::<Result<Processes, String>>);
	let previous = RwSignal::new(None::<Processes>);
	let active_sort = RwSignal::new(Some(crate::features::monitoring::activity_active::BY_CPU));
	let interval = RwSignal::new(5_u32);
	let filter = RwSignal::new(String::new());
	let blocking_only = RwSignal::new(false);
	let sort = RwSignal::new(None::<Sort>);
	let selected = RwSignal::new(None::<i32>);
	let message = RwSignal::new(None::<String>);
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
	let live = RwSignal::new(Vec::<Plan>::new());
	// Whose live plan is shown, and whether it is still followed (until its request ends or the plan is closed).
	let live_session = RwSignal::new(0_i32);
	let following = RwSignal::new(false);
	let busy = RwSignal::new(false);
	let refreshed = RwSignal::new(0_u32);

	let refresh = move || {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		spawn_local(async move {
			let result = match api.call(DiagnosticsCall::Processes { connection }).await {
				Ok(Reply::Processes(now)) => Ok(now),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			// The snapshot before, for what changed per second since.
			if result.is_ok()
				&& let Some(Some(Ok(old))) = snapshot.try_get_untracked()
			{
				let _ = previous.try_set(Some(old));
			}
			let _ = snapshot.try_set(Some(result));
			let _ = busy.try_set(false);
			let _ = refreshed.try_update(|n| *n += 1);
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
	// One tick a second; refreshes when the interval has passed and the tab is in front.
	let ticks = StoredValue::new(0_u32);
	if let Ok(handle) = set_interval_with_handle(
		move || {
			let every = interval.get_untracked();
			if every == 0 || docs.active.get_untracked() != doc {
				return;
			}
			let n = ticks.get_value() + 1;
			ticks.set_value(n);
			if n.is_multiple_of(every) {
				refresh();
			}
		},
		std::time::Duration::from_secs(1),
	) {
		on_cleanup(move || handle.clear());
	}

	let current = move || {
		let id = selected.get()?;
		snapshot.with(|s| {
			s.as_ref()
				.and_then(|r| r.as_ref().ok())
				.and_then(|now| now.processes.iter().find(|p| p.session_id == id).cloned())
		})
	};
	let kill = move |p: Process| {
		let question = t!(
			"Kill session {0} ({1} on {2})? Its open transactions roll back, which can take as long as they ran.",
			0 = p.session_id,
			1 = p.login,
			2 = p.host
		);
		crate::workspace::confirm_change(
			confirm,
			open,
			connection,
			&question,
			t!("Kill session"),
			true,
			move || {
				spawn_local(async move {
					let call = DiagnosticsCall::KillSession {
						connection,
						session_id: p.session_id,
						login_time: p.login_time.clone(),
					};
					let text = match api.call(call).await {
						Ok(Reply::Killed(KillOutcome::Killed)) => t!("Session {0} killed.", 0 = p.session_id),
						Ok(Reply::Killed(KillOutcome::RollingBack)) => {
							t!(
								"Session {0} was killed already and is still rolling back.",
								0 = p.session_id
							)
						}
						Ok(Reply::Killed(KillOutcome::Gone)) => t!("That session has ended.").to_owned(),
						Ok(Reply::Killed(KillOutcome::NoPermission)) => {
							t!("Killing needs the ALTER ANY CONNECTION permission.").to_owned()
						}
						Ok(_) => t!("unexpected reply").to_owned(),
						Err(e) => e.message,
					};
					let _ = message.try_set(Some(text));
					refresh();
				});
			},
		);
	};
	// The live plan's counters, read again every LIVE_EVERY seconds while the tab is in front.
	let reading_plan = StoredValue::new(false);
	let read_plan = move |session_id: i32| {
		if reading_plan.get_value() {
			return;
		}
		reading_plan.set_value(true);
		spawn_local(async move {
			let reply = api.call(DiagnosticsCall::LivePlan { connection, session_id }).await;
			reading_plan.set_value(false);
			// Closed, or another session's plan asked for, meanwhile.
			if following.try_get_untracked() != Some(true) || live_session.try_get_untracked() != Some(session_id) {
				return;
			}
			let text = match reply {
				Ok(Reply::LivePlan(Some(plan))) => {
					let _ = live.try_set(vec![*plan]);
					return;
				}
				Ok(_) if live.with_untracked(Vec::is_empty) => {
					t!("No live plan: the session runs nothing now, or lightweight profiling is off (it is on by default from SQL Server 2019).")
						.to_owned()
				}
				Ok(_) => t!("Session {id}'s request has ended: the plan shows its last counters.", id = session_id),
				Err(e) => e.message,
			};
			let _ = following.try_set(false);
			let _ = message.try_set(Some(text));
		});
	};
	let show_plan = move |session_id: i32| {
		live.set(Vec::new());
		live_session.set(session_id);
		following.set(true);
		message.set(None);
		reading_plan.set_value(false);
		read_plan(session_id);
	};
	let live_ticks = StoredValue::new(0_u32);
	if let Ok(handle) = set_interval_with_handle(
		move || {
			if !following.get_untracked() || docs.active.get_untracked() != doc {
				return;
			}
			let n = live_ticks.get_value() + 1;
			live_ticks.set_value(n);
			if n.is_multiple_of(LIVE_EVERY) {
				read_plan(live_session.get_untracked());
			}
		},
		std::time::Duration::from_secs(1),
	) {
		on_cleanup(move || handle.clear());
	}
	let open_statement = move |p: Process| {
		let (Some(server), Some(text)) = (server.get_value(), p.statement) else {
			return;
		};
		let database = (!p.database.is_empty()).then_some(p.database);
		docs.open_query(connection, server, database, Some(text));
	};
	let open_script = Callback::new(move |text: String| {
		if let Some(server) = server.get_value() {
			docs.open_query(connection, server, None, Some(text));
		}
	});

	let rows = move || {
		let Some(Ok(now)) = snapshot.get() else {
			return Vec::new();
		};
		let filter = filter.get().trim().to_lowercase();
		let blocking_only = blocking_only.get();
		sorted(now.processes, sort.get())
			.into_iter()
			.filter(|p| visible(p, &filter, blocking_only))
			.collect::<Vec<_>>()
	};

	let processes = move || {
		snapshot.with(|s| {
			s.as_ref()
				.and_then(|r| r.as_ref().ok())
				.map(|now| now.processes.clone())
				.unwrap_or_default()
		})
	};
	let all_processes = Memo::new(move |_| processes());
	let blocking = Memo::new(move |_| all_processes.with(|p| chain(p)));
	let counters = ServerCounters::watch(
		connection,
		refreshed,
		Signal::derive(move || blocking.with(|b| !b.is_empty())),
	);
	let can_kill = move || snapshot.with(|s| s.as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|n| n.can_kill));
	// A lock's session: shown when it is one of the listed sessions (system sessions aren't).
	let choose_session = Callback::new(move |id: i32| {
		let listed = snapshot.with_untracked(|s| {
			s.as_ref()
				.and_then(|r| r.as_ref().ok())
				.is_some_and(|now| now.processes.iter().any(|p| p.session_id == id))
		});
		if listed {
			selected.set(Some(id));
		} else {
			message.set(Some(t!(
				"Session {id} is a system session: it isn't in the Processes list.",
				id = id
			)));
		}
	});
	let tab = RwSignal::new(Tab::Processes);
	// The locks are read with each refresh, and when their tab is chosen, only while it is open.
	let lock_list = LockList::new();
	let locks = lock_list.locks;
	let reading_locks = StoredValue::new(false);
	Effect::new(move |_| {
		refreshed.track();
		if tab.get() != Tab::Locks || reading_locks.get_value() {
			return;
		}
		reading_locks.set_value(true);
		spawn_local(async move {
			let result = match api.call(DiagnosticsCall::Locks { connection }).await {
				Ok(Reply::Locks(now)) => Ok(now),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			reading_locks.set_value(false);
			match result {
				// A failed refresh keeps the list that is showing, and says so.
				Err(e) if locks.try_with_untracked(|l| matches!(l, Some(Ok(_)))) == Some(true) => {
					let _ = message.try_set(Some(e));
				}
				result => {
					let _ = locks.try_set(Some(result));
				}
			}
		});
	});

	view! {
		<div class="activity-monitor" role="region" aria-label=t!("Activity Monitor")>
			{overview(counters)}
			{move || {
				let chain = blocking.get();
				blocking_view(
					&chain,
					can_kill(),
					Callback::new(open_statement),
					Callback::new(kill),
					Callback::new(move |()| {
						tab.set(Tab::Blocking);
						request_animation_frame(move || {
							let id = format!("activity-{doc}-{:?}", Tab::Blocking);
							ssmw_ui_kit::refocus(document().get_element_by_id(&id).and_then(|el| el.dyn_into().ok()));
						});
					}),
				)
			}}
			<div class="activity-lists">
				<section class="activity-list">
					<div class="activity-bar">
						<div class="activity-tabs" role="tablist" aria-label=t!("Lists") on:keydown=move |ev| tab_keys(&ev)>
							{Tab::ALL
								.into_iter()
								.map(|(t, name)| {
									view! {
										<button
											role="tab"
											id=format!("activity-{doc}-{t:?}")
											aria-selected=move || (tab.get() == t).to_string()
											tabindex=move || if tab.get() == t { "0" } else { "-1" }
											on:click=move |_| tab.set(t)
										>
											{tr(name)}
										</button>
									}
								})
								.collect_view()}
						</div>
						<span class="hint grow">
							{move || {
								let all = processes().len();
								let shown = rows().len();
								(tab.get() == Tab::Processes && all > 0)
									.then(|| {
										if shown == all {
											t!("{all} sessions", all = all)
										} else {
											t!("{shown} of {all} sessions", shown = shown, all = all)
										}
									})
							}}
						</span>
						<Show when=move || tab.get() == Tab::Processes>
							<label class="search-field">
								{icon("list-filter")}
								<input
									type="search"
									placeholder=t!("Login, host or database")
									aria-label=t!("Filter sessions")
									prop:value=move || filter.get()
									on:input=move |ev| filter.set(event_target_value(&ev))
								/>
							</label>
							<label class="inline">
								<input type="checkbox" bind:checked=blocking_only />
								{t!("Blocked only")}
							</label>
						</Show>
						<Show when=move || tab.get() == Tab::Locks>
							<label class="search-field">
								{icon("list-filter")}
								<input
									type="search"
									placeholder=t!("Session, database or object")
									aria-label=t!("Filter locks")
									prop:value=move || lock_list.filter.get()
									on:input=move |ev| lock_list.filter.set(event_target_value(&ev))
								/>
							</label>
							<label class="inline">
								<input type="checkbox" bind:checked=lock_list.waiting_only />
								{t!("Waiting only")}
							</label>
							<label class="inline">
								<input type="checkbox" bind:checked=lock_list.database_locks />
								{t!("Shared database locks")}
							</label>
						</Show>
						<select
							aria-label=t!("Refresh")
							on:change=move |ev| {
								interval.set(event_target_value(&ev).parse().unwrap_or(0));
							}
						>
							{INTERVALS
								.iter()
								.map(|&s| {
									let label = if s == 0 { t!("Paused").to_owned() } else { t!("Every {s} s", s = s) };
									view! {
										<option value=s.to_string() selected=s == interval.get_untracked()>
											{label}
										</option>
									}
								})
								.collect_view()}
						</select>
						<button
							class="icon-only"
							title=t!("Refresh now (F5)")
							aria-label=t!("Refresh now")
							on:click=move |_| refresh()
							disabled=move || busy.get()
						>
							{icon("refresh-cw")}
						</button>
					</div>
					{move || match snapshot.get() {
						None => view! { <p class="empty activity-problem">{t!("Loading…")}</p> }.into_any(),
						Some(Err(e)) => {
							view! {
								<p class="auth-error activity-problem" role="alert">
									{e}
								</p>
							}
								.into_any()
						}
						Some(Ok(now)) => {
							(!now.can_view_all)
								.then(|| {
									view! {
										<p class="hint activity-problem">
											{t!("Without the VIEW SERVER STATE permission only this login's own sessions can be seen.")}
										</p>
									}
								})
								.into_any()
						}
					}}
					<div class="table-scroll">
						{move || match tab.get() {
							Tab::Processes => {
								view! {
									<table class="details-table" aria-label=t!("Processes")>
										<thead>
											<SortHead columns=COLUMNS.to_vec() sort=sort />
										</thead>
										<tbody>
											<KeyedRows
												rows=Signal::derive(rows)
												key=|p: &Process| (p.session_id, p.login_time.clone())
												row=move |p| process_row(p, selected)
											/>
										</tbody>
									</table>
								}
									.into_any()
							}
							Tab::Waits => waits_table(counters).into_any(),
							Tab::Files => files_table(counters).into_any(),
							Tab::Queries => queries_table(counters, open_script).into_any(),
							Tab::Active => {
								let visible = Signal::derive(move || {
									snapshot.with(|s| s.as_ref().and_then(|r| r.as_ref().ok()).map(|n| n.can_view_all))
								});
								active_table(all_processes, previous, visible, active_sort, selected, Callback::new(open_statement))
									.into_any()
							}
							Tab::Locks => locks_table(lock_list, selected, choose_session).into_any(),
							Tab::Blocking => {
								let visible = Signal::derive(move || {
									snapshot.with(|s| s.as_ref().and_then(|r| r.as_ref().ok()).map(|n| n.can_view_all))
								});
								blocking_table(all_processes, visible, selected).into_any()
							}
						}}
					</div>
					<Show when=move || !live.with(Vec::is_empty)>
						<section class="activity-plan" aria-label=t!("Live plan")>
							<header>
								<h3 class="grow">
									{move || {
										let id = live_session.get();
										if following.get() {
											t!("Live plan of session {id}, counters so far", id = id)
										} else {
											t!("Live plan of session {id}, its last counters", id = id)
										}
									}}
								</h3>
								<button
									class="icon-only"
									title=t!("Close the live plan")
									aria-label=t!("Close the live plan")
									on:click=move |_| {
										following.set(false);
										live.set(Vec::new());
									}
								>
									{icon("x")}
								</button>
							</header>
							<PlanView plans=Signal::derive(move || live.get()) on_script=open_script />
						</section>
					</Show>
				</section>
				<aside class="activity-side">
					// Always present, so screen readers announce what is put into it; it clears itself.
					<p class="status-line" role="status">
						{move || message.get()}
					</p>
					{move || {
						current()
							.map(|p| {
								session_view(
									p,
									can_kill(),
									SessionActions {
										plan: Callback::new(show_plan),
										statement: Callback::new(open_statement),
										script: Callback::new(move |id: i32| {
											crate::workspace::open_script(open, docs, connection, None, format!("KILL {id};\n"));
										}),
										kill: Callback::new(kill),
										close: Callback::new(move |()| selected.set(None)),
									},
								)
							})
					}}
					{summary(counters, Callback::new(move |()| tab.set(Tab::Queries)))}
				</aside>
			</div>
		</div>
	}
}

fn count(n: i64) -> String {
	crate::features::query::results::thousands(u64::try_from(n).unwrap_or_default())
}

/// The lists under the graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
	Processes,
	Waits,
	Files,
	Queries,
	Locks,
	Blocking,
	Active,
}

impl Tab {
	const ALL: [(Self, &'static str); 7] = [
		(Self::Processes, n!("Processes")),
		(Self::Waits, n!("Resource waits")),
		(Self::Files, n!("Data file I/O")),
		(Self::Queries, n!("Recent expensive queries")),
		(Self::Active, n!("Active expensive queries")),
		(Self::Blocking, n!("Blocking")),
		(Self::Locks, n!("Locks")),
	];
}

fn process_row(process: Memo<Process>, selected: RwSignal<Option<i32>>) -> impl IntoView {
	let id = process.with_untracked(|p| p.session_id);
	view! {
		<tr
			class:selected=move || selected.get() == Some(id)
			aria-current=move || (selected.get() == Some(id)).then_some("true")
			tabindex="0"
			on:click=move |_| selected.set(Some(id))
			on:keydown=move |ev| {
				if ev.key() == "Enter" || ev.key() == " " {
					ev.prevent_default();
					selected.set(Some(id));
				}
			}
		>
			{move || process.with(process_cells)}
		</tr>
	}
}

fn process_cells(p: &Process) -> impl IntoView + use<> {
	let (mark, state) = state(p);
	view! {
		<td class="num">
			<strong>{p.session_id}</strong>
		</td>
		<td>{p.login.clone()}</td>
		<td>{p.database.clone()}</td>
		<td>
			<i class=format!("session-mark {mark}") />
			{state}
			{p.head_blocker.then_some(t!(", holds up others"))}
		</td>
		<td>{p.command.clone()}</td>
		<td class="mono">{p.wait_type.clone()}</td>
		<td class="num">{(p.wait_ms > 0).then(|| p.wait_ms.to_string())}</td>
		<td>{blocked_text(p)}</td>
		<td class="num">{count(p.cpu_ms)}</td>
		<td class="num">{count(p.reads)}</td>
		<td class="num">{count(p.writes)}</td>
		<td class="num">{(p.open_transactions > 0).then(|| p.open_transactions.to_string())}</td>
		<td class="num">{p.percent_complete.map(|v| format!("{v:.0}"))}</td>
		<td>{p.program.clone()}</td>
		<td>{p.host.clone()}</td>
	}
}

/// Who holds up whom: the first of the chain, and the next two waiting.
fn blocking_view(
	chain: &[Process],
	can_kill: bool,
	open: Callback<Process>,
	kill: Callback<Process>,
	all: Callback<()>,
) -> Option<impl IntoView + use<>> {
	const SHOWN: usize = 3;
	let head = chain.first()?.clone();
	let (id, waiting) = (head.session_id, chain.len() - 1);
	let title = match waiting {
		1 => t!("Session {id} is holding up one other", id = id),

		n => tn!(
			n,
			"Session {id} is holding up {n} other",
			"Session {id} is holding up {n} others",
			id = id
		),
	};
	let more = chain.len().saturating_sub(SHOWN);
	let cards = chain
		.iter()
		.take(SHOWN)
		.enumerate()
		.map(|(i, p)| {
			let place = [p.program.as_str(), p.host.as_str()]
				.into_iter()
				.filter(|t| !t.is_empty())
				.collect::<Vec<_>>()
				.join(", ");
			let note = if i == 0 {
				match p.open_transactions {
					0 => t!("Running").to_owned(),

					n => tn!(
						n,
						"{n} transaction open, last batch {when}",
						"{n} transactions open, last batch {when}",
						when = p.last_batch
					),
				}
			} else {
				t!(
					"Waiting {0} for {1} ({2})",
					0 = how_long(p.wait_ms),
					1 = p.blocked_by,
					2 = p.wait_type.as_deref().unwrap_or("?")
				)
			};
			view! {
				{(i > 0).then(|| view! { <span class="waits-for">{t!("waits for")} {icon("arrow-left")}</span> })}
				<article class="blocker" class:head=i == 0>
					<header>
						<strong>{p.session_id}</strong>
						<div>
							<span>{p.login.clone()}</span>
							<span>{place}</span>
						</div>
					</header>
					<code>{p.statement.clone().unwrap_or_default()}</code>
					<p>{icon(if i == 0 { "lock-keyhole" } else { "timer" })} {note}</p>
				</article>
			}
		})
		.collect_view();
	let (to_open, to_kill) = (head.clone(), head.clone());
	Some(view! {
		<section class="blocking" aria-label=t!("Blocking")>
			<header>
				<h2>{title}</h2>
				<p class="grow">
					{chain.get(1).and_then(|p| p.wait_resource.clone()).map(|r| t!("over {r}", r = r))}
					{(more > 0).then(|| t!(" and {more} more", more = more))}
				</p>
				{head
					.statement
					.is_some()
					.then(|| {
						view! {
							<button on:click=move |_| {
								open.run(to_open.clone());
							}>{icon("arrow-right")} {t!("Open its statement")}</button>
						}
					})}
				<button on:click=move |_| all.run(())>{icon("list-tree")} {t!("All chains")}</button>
				{can_kill
					.then(|| {
						view! {
							<button class="danger" on:click=move |_| kill.run(to_kill.clone())>
								{icon("ban")}
								{t!("Kill session {id}", id = id)}
							</button>
						}
					})}
			</header>
			<div class="blocking-chain">{cards}</div>
		</section>
	})
}

#[derive(Clone, Copy)]
struct SessionActions {
	plan: Callback<i32>,
	statement: Callback<Process>,
	script: Callback<i32>,
	kill: Callback<Process>,
	close: Callback<()>,
}

/// The chosen session: what it runs, and what can be done about it.
fn session_view(p: Process, can_kill: bool, on: SessionActions) -> impl IntoView {
	let id = p.session_id;
	let (kill_target, statement_target) = (p.clone(), p.clone());
	let heading = if p.statement_is_last {
		t!("Last batch (idle, transaction open)")
	} else {
		t!("Statement")
	};
	view! {
		<section
			class="session"
			role="group"
			aria-label=t!("Session {id} — {0} on {1}", id = id, 0 = p.login, 1 = p.host)
		>
			<header>
				<h3 class="grow">{t!("Session {id}", id = id)}</h3>
				<button
					class="icon-only"
					title=t!("Close")
					aria-label=t!("Close the session")
					on:click=move |_| on.close.run(())
				>
					{icon("x")}
				</button>
			</header>
			<p>{t!("{0} on {1}", 0 = p.login, 1 = p.host)}</p>
			<p class="hint">
				{t!("Logged in {0}, last batch {1}", 0 = p.login_time, 1 = p.last_batch)}
				{p.wait_resource.clone().map(|r| t!(", waits on {r}", r = r))}
			</p>
			{p
				.statement
				.clone()
				.map(|s| {
					view! {
						<p class="hint">{heading}</p>
						<pre class="statement">{s}</pre>
					}
				})}
			<div class="session-actions">
				<button on:click=move |_| on.plan.run(id)>{t!("Live plan")}</button>
				{p
					.statement
					.is_some()
					.then(|| {
						view! {
							<button on:click=move |_| on.statement.run(statement_target.clone())>{t!("Open in query window")}</button>
						}
					})}
				{can_kill
					.then(|| {
						view! {
							<button title=t!("KILL in a query window, to run yourself") on:click=move |_| on.script.run(id)>
								{t!("Script kill")}
							</button>
							<button class="danger" on:click=move |_| on.kill.run(kill_target.clone())>
								{t!("Kill Process")}
							</button>
						}
					})}
			</div>
		</section>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn process(id: i32, blocked_by: i32, head: bool) -> Process {
		Process {
			session_id: id,
			login: "app".into(),
			host: "web1".into(),
			program: "Shop".into(),
			database: "Sales".into(),
			status: "running".into(),
			command: None,
			wait_type: None,
			wait_ms: 0,
			wait_resource: None,
			blocked_by,
			blocker_kind: None,
			head_blocker: head,
			cpu_ms: i64::from(id),
			reads: 0,
			writes: 0,
			open_transactions: 0,
			percent_complete: None,
			requests: 1,
			login_time: String::new(),
			last_batch: String::new(),
			statement: None,
			statement_is_last: false,
			request: None,
		}
	}

	#[test]
	fn filters_and_sorts() {
		let all = vec![process(51, 0, true), process(52, 51, false), process(53, 0, false)];
		let chains: Vec<i32> = all
			.iter()
			.filter(|p| visible(p, "", true))
			.map(|p| p.session_id)
			.collect();
		assert_eq!(chains, [51, 52]);
		assert!(visible(&all[2], "web", false) && visible(&all[2], "53", false) && !visible(&all[2], "x", false));
		let cpu = Sort {
			column: 8,
			descending: true,
		};
		let by_cpu: Vec<i32> = sorted(all.clone(), Some(cpu)).iter().map(|p| p.session_id).collect();
		assert_eq!(by_cpu, [53, 52, 51]);
		let mut waiting = process(54, 52, false);
		waiting.wait_ms = 31_000;
		let tied: Vec<i32> = chain(&[all.clone(), vec![waiting]].concat())
			.iter()
			.map(|p| p.session_id)
			.collect();
		assert_eq!(tied, [51, 52, 54], "the head first, then who waits for whom");
		assert!(chain(&all[2..]).is_empty(), "nobody waits");
		assert_eq!(state(&all[1]).1, "Blocked");
		assert_eq!(
			(how_long(31_000), how_long(300)),
			("31 s".to_owned(), "300 ms".to_owned())
		);
		let unsorted: Vec<i32> = sorted(all, None).iter().map(|p| p.session_id).collect();
		assert_eq!(unsorted, [51, 52, 53], "session order until a column is chosen");
	}
}
