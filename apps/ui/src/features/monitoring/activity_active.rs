//! Activity Monitor's Active Expensive Queries: the requests running now, by what they have cost so far — CPU first,
//! with the CPU they use per second since the last refresh. Choosing a row shows its session (and its live plan).

use leptos::prelude::*;
use ssmw_domain::activity::{Process, Processes, RequestCost};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, sort_rows};

/// The table's columns, in order.
const COLUMNS: [HeadColumn; 13] = [
	HeadColumn::number(n!("Session")),
	HeadColumn::plain(n!("Query")),
	HeadColumn::text(n!("Login")),
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("Wait type")),
	HeadColumn::text(n!("Blocked by")),
	HeadColumn::number(n!("Elapsed")),
	HeadColumn::number(n!("CPU ms")),
	HeadColumn::number(n!("CPU ms/s")),
	HeadColumn::number(n!("Logical reads")),
	HeadColumn::number(n!("Writes")),
	HeadColumn::number(n!("Rows")),
	HeadColumn::number(n!("Memory (MB)")),
];

/// Without a chosen column: the most CPU first, like SSMS.
pub(crate) const BY_CPU: Sort = Sort {
	column: 7,
	descending: true,
};

/// Requests that stay open while doing nothing (`sp_server_diagnostics`, Service Broker activation, WAITFOR, live event
/// data, trace readers): not expensive, so left out here (Processes still lists them).
const IDLE_WAITS: [&str; 6] = [
	"SP_SERVER_DIAGNOSTICS_SLEEP",
	"WAITFOR",
	"BROKER_RECEIVE_WAITFOR",
	"BROKER_EVENTHANDLER",
	"XE_LIVE_TARGET_TVF",
	"TRACEWRITE",
];

/// A running request, and its CPU per second since the snapshot before.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Active {
	pub(crate) process: Process,
	pub(crate) cost: RequestCost,
	pub(crate) cpu_per_second: Option<f64>,
}

fn sort_key(a: &Active, column: usize) -> SortKey {
	let p = &a.process;
	match column {
		0 => SortKey::Number(f64::from(p.session_id)),
		2 => SortKey::text(&p.login),
		3 => SortKey::text(&p.database),
		4 => SortKey::text(p.wait_type.as_deref().unwrap_or_default()),
		5 => SortKey::Number(f64::from(p.blocked_by)),
		6 => SortKey::wide(a.cost.elapsed_ms),
		7 => SortKey::wide(a.cost.cpu_ms),
		8 => SortKey::optional(a.cpu_per_second),
		9 => SortKey::wide(a.cost.logical_reads),
		10 => SortKey::wide(a.cost.writes),
		11 => SortKey::wide(a.cost.rows),
		_ => SortKey::wide(a.cost.memory_kb),
	}
}

/// The running requests, sorted; `before` is the snapshot read before `now`.
pub(crate) fn active(now: &[Process], before: Option<&Processes>, sort: Option<Sort>) -> Vec<Active> {
	let mut list: Vec<Active> = now
		.iter()
		.filter(|p| {
			!p.wait_type.as_deref().is_some_and(|w| IDLE_WAITS.contains(&w))
				&& !matches!(p.status.as_str(), "background" | "sleeping")
		})
		.filter_map(|p| {
			let cost = p.request.clone()?;
			let earlier = before
				.and_then(|b| b.processes.iter().find(|o| o.session_id == p.session_id))
				.and_then(|o| o.request.as_ref());
			Some(Active {
				cpu_per_second: earlier.and_then(|e| cost.cpu_per_second(e)),
				cost,
				process: p.clone(),
			})
		})
		.collect();
	list.sort_by_key(|a| a.process.session_id);
	sort_rows(&mut list, Some(sort.unwrap_or(BY_CPU)), sort_key);
	list
}

fn count(n: i64) -> String {
	crate::features::query::results::thousands(u64::try_from(n).unwrap_or_default())
}

/// The table. `visible`: `None` until the sessions are read; `open` opens a statement in a query window.
pub(crate) fn active_table(
	processes: Memo<Vec<Process>>,
	before: RwSignal<Option<Processes>>,
	visible: Signal<Option<bool>>,
	sort: RwSignal<Option<Sort>>,
	selected: RwSignal<Option<i32>>,
	open: Callback<Process>,
) -> impl IntoView {
	let rows = Memo::new(move |_| processes.with(|now| before.with(|b| active(now, b.as_ref(), sort.get()))));
	// Rows are kept per request (session + start time), their numbers updated in place.
	let keys = move || {
		rows.with(|r| {
			r.iter()
				.map(|a| (a.process.session_id, a.cost.started.clone()))
				.collect::<Vec<_>>()
		})
	};
	let empty = move || {
		visible.get().map(|all| {
			if all {
				t!("No query is running now.")
			} else {
				t!("None of the sessions you can see is running a query.")
			}
		})
	};
	view! {
		<Show
			when=move || !rows.with(Vec::is_empty)
			fallback=move || empty().map(|text| view! { <p class="empty">{text}</p> })
		>
			<table class="details-table" aria-label=t!("Active expensive queries")>
				<caption class="hint">
					{t!(
						"What each running request has cost so far; CPU per second since the last refresh (blank on its first reading)."
					)}
				</caption>
				<thead>
					<SortHead columns=COLUMNS.to_vec() sort=sort />
				</thead>
				<tbody>
					<For each=keys key=Clone::clone let:key>
						{active_row(key.0, rows, selected, open)}
					</For>
				</tbody>
			</table>
		</Show>
	}
}

fn active_row(
	id: i32,
	rows: Memo<Vec<Active>>,
	selected: RwSignal<Option<i32>>,
	open: Callback<Process>,
) -> impl IntoView {
	let get = move |f: fn(&Active) -> Option<String>| {
		move || rows.with(|r| r.iter().find(|a| a.process.session_id == id).and_then(f))
	};
	// Only a new statement rebuilds the button (a focused one stays across refreshes).
	let statement = Memo::new(move |_| {
		rows.with(|r| {
			r.iter()
				.find(|a| a.process.session_id == id)
				.and_then(|a| a.process.statement.clone())
		})
	});
	let open_it = move || {
		if let Some(p) = rows.with_untracked(|r| r.iter().find(|a| a.process.session_id == id).map(|a| a.process.clone())) {
			open.run(p);
		}
	};
	view! {
		<tr
			class:selected=move || selected.get() == Some(id)
			aria-current=move || (selected.get() == Some(id)).then_some("true")
			tabindex="0"
			on:click=move |_| selected.set(Some(id))
			on:keydown=move |ev| {
				if (ev.key() == "Enter" || ev.key() == " ") && ev.target() == ev.current_target() {
					ev.prevent_default();
					selected.set(Some(id));
				}
			}
		>
			<td class="num">
				<strong>{id}</strong>
			</td>
			<td class="message">
				{move || {
					statement
						.get()
						.map(|text| {
							view! {
								<button
									class="link-button mono"
									aria-label=t!("Open the statement of session {id} in a query window", id = id)
									title=text.clone()
									on:click=move |ev| {
										ev.stop_propagation();
										open_it();
									}
								>
									<bdi>{crate::features::monitoring::activity_stats::one_line(&text, 80)}</bdi>
								</button>
							}
						})
				}}
			</td>
			<td>
				<bdi>{get(|a| Some(a.process.login.clone()))}</bdi>
			</td>
			<td>
				<bdi>{get(|a| Some(a.process.database.clone()))}</bdi>
			</td>
			<td class="mono">{get(|a| a.process.wait_type.clone())}</td>
			<td class="num">{get(|a| (a.process.blocked_by != 0).then(|| a.process.blocked_by.to_string()))}</td>
			<td class="num">{get(|a| Some(crate::features::monitoring::activity::how_long(a.cost.elapsed_ms)))}</td>
			<td class="num">{get(|a| Some(count(a.cost.cpu_ms)))}</td>
			<td class="num">
				{get(|a| {
					#[allow(clippy::cast_possible_truncation, reason = "ms per second")]
					a.cpu_per_second.map(|c| count(c.round() as i64))
				})}
			</td>
			<td class="num">{get(|a| Some(count(a.cost.logical_reads)))}</td>
			<td class="num">{get(|a| Some(count(a.cost.writes)))}</td>
			<td class="num">{get(|a| Some(count(a.cost.rows)))}</td>
			<td class="num">
				{get(|a| {
					#[allow(clippy::cast_precision_loss, reason = "megabytes to show")]
					let mb = a.cost.memory_kb as f64 / 1024.0;
					(a.cost.memory_kb > 0).then(|| format!("{mb:.1}"))
				})}
			</td>
		</tr>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn running(id: i32, started: &str, elapsed_ms: i64, cpu_ms: i64) -> Process {
		Process {
			session_id: id,
			login: "sa".into(),
			host: String::new(),
			program: String::new(),
			database: "Shop".into(),
			status: "running".into(),
			command: None,
			wait_type: None,
			wait_ms: 0,
			wait_resource: None,
			blocked_by: 0,
			blocker_kind: None,
			head_blocker: false,
			cpu_ms: 0,
			reads: 0,
			writes: 0,
			open_transactions: 0,
			percent_complete: None,
			requests: 1,
			login_time: String::new(),
			last_batch: String::new(),
			statement: None,
			statement_is_last: false,
			request: Some(RequestCost {
				started: started.into(),
				elapsed_ms,
				cpu_ms,
				..RequestCost::default()
			}),
		}
	}

	#[test]
	fn most_cpu_first_with_a_rate_for_the_same_request() {
		let mut idle = running(52, "", 0, 0);
		idle.request = None;
		let mut waiting = running(53, "t9", 90_000, 0);
		waiting.wait_type = Some("WAITFOR".into());
		let before = Processes {
			processes: vec![running(60, "t1", 1_000, 500), running(61, "t0", 1_000, 100)],
			..Processes::default()
		};
		let now = [
			idle,
			waiting,
			running(60, "t1", 3_000, 2_500),
			running(61, "t2", 500, 50),
			running(62, "t3", 10, 9_000),
		];
		let got = active(&now, Some(&before), None);
		let ids: Vec<i32> = got.iter().map(|a| a.process.session_id).collect();
		assert_eq!(
			ids,
			[62, 60, 61],
			"idle sessions and requests aren't listed; most CPU first"
		);
		// 2000 ms of CPU over 2 s; 61 runs another request now, 62 wasn't there before.
		assert_eq!(got[1].cpu_per_second, Some(1000.0));
		assert_eq!(got[2].cpu_per_second, None);
		assert_eq!(got[0].cpu_per_second, None);
	}
}
