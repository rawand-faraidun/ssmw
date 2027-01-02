//! Activity Monitor's Blocking tab: every blocking chain as a tree — each session holding up others, then who waits for
//! it, then who waits for those. The banner above shows only the longest chain.

use std::collections::HashSet;

use leptos::prelude::*;
use ssmw_domain::activity::Process;

/// A session in a chain: its place in the tree and how many wait behind it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Link {
	pub(crate) session_id: i32,
	pub(crate) depth: usize,
	/// The session it waits for (0 for a chain's head).
	pub(crate) waits_for: i32,
	/// Sessions waiting behind it, directly or not.
	pub(crate) behind: usize,
}

/// Every chain, head first, each waiting session under the one it waits for (the longest waits first). A session
/// shows once; sessions waiting on each other in a cycle without a head (a deadlock about to be resolved) are left
/// out.
pub(crate) fn chains(processes: &[Process]) -> Vec<Link> {
	fn grow(p: &Process, depth: usize, all: &[Process], seen: &mut HashSet<i32>, out: &mut Vec<Link>) -> usize {
		let at = out.len();
		out.push(Link {
			session_id: p.session_id,
			depth,
			waits_for: if depth == 0 { 0 } else { p.blocked_by },
			behind: 0,
		});
		let mut waiting: Vec<&Process> = all
			.iter()
			.filter(|w| w.blocked_by == p.session_id && seen.insert(w.session_id))
			.collect();
		waiting.sort_by_key(|w| (std::cmp::Reverse(w.wait_ms), w.session_id));
		let behind = waiting
			.into_iter()
			.map(|w| 1 + grow(w, depth + 1, all, seen, out))
			.sum();
		out[at].behind = behind;
		behind
	}
	let mut seen: HashSet<i32> = processes
		.iter()
		.filter(|p| p.head_blocker)
		.map(|p| p.session_id)
		.collect();
	let mut heads: Vec<&Process> = processes.iter().filter(|p| p.head_blocker).collect();
	heads.sort_by_key(|p| p.session_id);
	let mut out = Vec::new();
	for head in heads {
		grow(head, 0, processes, &mut seen, &mut out);
	}
	out
}

/// The tree as a table, indented; choosing a row shows its session. `visible`: `None` until the sessions are read,
/// then whether every session could be seen (VIEW SERVER STATE).
pub(crate) fn blocking_table(
	processes: Memo<Vec<Process>>,
	visible: Signal<Option<bool>>,
	selected: RwSignal<Option<i32>>,
) -> impl IntoView {
	let links = Memo::new(move |_| processes.with(|p| chains(p)));
	// Rows are kept by session: a chain growing or shrinking updates them in place (focus stays).
	let ids = move || links.with(|l| l.iter().map(|l| l.session_id).collect::<Vec<_>>());
	let empty = move || match visible.get() {
		None => None,
		Some(true) => Some(t!("No session is holding up another.")),
		Some(false) => Some(t!("No blocking among the sessions you can see.")),
	};
	view! {
		<Show
			when=move || !links.with(Vec::is_empty)
			fallback=move || empty().map(|text| view! { <p class="empty">{text}</p> })
		>
			<table class="details-table blocking-tree" aria-label=t!("Blocking chains")>
				<thead>
					<tr>
						<th scope="col">{t!("Session")}</th>
						<th scope="col">{t!("Waits for")}</th>
						<th scope="col" class="num" title=t!("Sessions waiting behind it, directly or through others")>
							{t!("Holding up")}
						</th>
						<th scope="col">{t!("State")}</th>
						<th scope="col" class="num">
							{t!("Open tran")}
						</th>
						<th scope="col">{t!("Login")}</th>
						<th scope="col">{t!("Database")}</th>
						<th scope="col" class="num">
							{t!("Waiting")}
						</th>
						<th scope="col">{t!("Wait type")}</th>
						<th scope="col">{t!("Wait resource")}</th>
						<th scope="col">{t!("Statement")}</th>
					</tr>
				</thead>
				<tbody>
					<For each=ids key=|id| *id let:id>
						{link_row(id, links, processes, selected)}
					</For>
				</tbody>
			</table>
		</Show>
	}
}

/// Indentation per level, in rem; deep chains stop indenting at [`DEEPEST`].
const INDENT: f64 = 0.16;
const DEEPEST: usize = 8;

fn link_row(
	id: i32,
	links: Memo<Vec<Link>>,
	processes: Memo<Vec<Process>>,
	selected: RwSignal<Option<i32>>,
) -> impl IntoView {
	let link = move || {
		links
			.with(|l| l.iter().find(|l| l.session_id == id).cloned())
			.unwrap_or(Link {
				session_id: id,
				depth: 0,
				waits_for: 0,
				behind: 0,
			})
	};
	let get = move |f: fn(&Process) -> Option<String>| {
		move || processes.with(|ps| ps.iter().find(|p| p.session_id == id).and_then(f))
	};
	#[allow(clippy::cast_precision_loss, reason = "a few levels")]
	let indent = move || format!("{:.2}rem", 0.06 + link().depth.min(DEEPEST) as f64 * INDENT);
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
			<td class="blocking-session" style:padding-inline-start=indent>
				<i
					class=move || if link().depth == 0 { "session-mark open" } else { "session-mark blocked" }
					aria-hidden="true"
				/>
				<strong>{id}</strong>
			</td>
			<td class="num">
				{move || {
					let l = link();
					if l.depth == 0 {
						view! {
							<span aria-hidden="true">"—"</span>
							<span class="visually-hidden">{t!("Nobody: it heads the chain")}</span>
						}
							.into_any()
					} else {
						l.waits_for.into_any()
					}
				}}
			</td>
			<td class="num">{move || Some(link().behind).filter(|&n| n > 0)}</td>
			<td>{get(|p| Some(crate::features::monitoring::activity::state(p).1))}</td>
			<td class="num">{get(|p| (p.open_transactions > 0).then(|| p.open_transactions.to_string()))}</td>
			<td>
				<bdi>{get(|p| Some(p.login.clone()))}</bdi>
			</td>
			<td>
				<bdi>{get(|p| Some(p.database.clone()))}</bdi>
			</td>
			<td class="num">
				{get(|p| (p.blocked_by != 0).then(|| crate::features::monitoring::activity::how_long(p.wait_ms)))}
			</td>
			<td class="mono">{get(|p| if p.blocked_by != 0 { p.wait_type.clone() } else { None })}</td>
			<td class="mono">
				<bdi>{get(|p| if p.blocked_by != 0 { p.wait_resource.clone() } else { None })}</bdi>
			</td>
			<td class="message mono">
				<bdi>
					{get(|p| {
						p.statement
							.as_deref()
							.map(|s| {
								let line = crate::features::monitoring::activity_stats::one_line(s, 80);
								if p.statement_is_last { t!("Last batch: {0}", 0 = line) } else { line }
							})
					})}
				</bdi>
			</td>
		</tr>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn process(id: i32, blocked_by: i32, wait_ms: i64) -> Process {
		Process {
			session_id: id,
			login: "sa".into(),
			host: String::new(),
			program: String::new(),
			database: "Shop".into(),
			status: "running".into(),
			command: None,
			wait_type: None,
			wait_ms,
			wait_resource: None,
			blocked_by,
			blocker_kind: None,
			head_blocker: false,
			cpu_ms: 0,
			reads: 0,
			writes: 0,
			open_transactions: 0,
			percent_complete: None,
			requests: 0,
			login_time: String::new(),
			last_batch: String::new(),
			statement: None,
			statement_is_last: false,
			request: None,
		}
	}

	fn head(id: i32) -> Process {
		Process {
			head_blocker: true,
			..process(id, 0, 0)
		}
	}

	#[test]
	fn every_chain_as_a_tree() {
		let all = [
			process(60, 51, 100),
			head(51),
			process(61, 51, 900),
			process(70, 61, 50),
			head(80),
			process(81, 80, 10),
			process(90, 0, 0),
			// A cycle without a head isn't a chain anyone starts.
			process(95, 96, 5),
			process(96, 95, 5),
		];
		let got: Vec<(i32, usize, i32, usize)> = chains(&all)
			.into_iter()
			.map(|l| (l.session_id, l.depth, l.waits_for, l.behind))
			.collect();
		assert_eq!(
			got,
			[
				(51, 0, 0, 3),
				(61, 1, 51, 1),
				(70, 2, 61, 0),
				(60, 1, 51, 0),
				(80, 0, 0, 1),
				(81, 1, 80, 0)
			]
		);
	}
}
