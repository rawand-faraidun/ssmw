//! Activity Monitor's Locks tab: which locks each session holds or waits for, read with each refresh while the tab is
//! open. Waiting locks come first; choosing a row shows its session.

use leptos::prelude::*;
use ssmw_domain::activity::{LOCKS_LISTED, Lock, Locks};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, sort_rows};

/// The Locks table's columns, in order.
const COLUMNS: [HeadColumn; 10] = [
	HeadColumn::number(n!("Session")),
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("Object")),
	HeadColumn::text(n!("Index")),
	HeadColumn::text(n!("Resource type")),
	HeadColumn::text(n!("Mode")),
	HeadColumn::text(n!("Status")),
	HeadColumn::text(n!("Blocked by")),
	HeadColumn::number(n!("Count")),
	HeadColumn::text(n!("Resource")),
];

/// What the Locks tab reads and how it is narrowed down; kept by Activity Monitor across tab switches.
#[derive(Clone, Copy)]
pub(crate) struct LockList {
	/// The last good read (a failed refresh keeps it), or the first read's failure.
	pub(crate) locks: RwSignal<Option<Result<Locks, String>>>,
	pub(crate) filter: RwSignal<String>,
	pub(crate) waiting_only: RwSignal<bool>,
	/// Also the shared database locks every connection holds.
	pub(crate) database_locks: RwSignal<bool>,
	pub(crate) sort: RwSignal<Option<Sort>>,
}

impl LockList {
	pub(crate) fn new() -> Self {
		Self {
			locks: RwSignal::new(None),
			filter: RwSignal::new(String::new()),
			waiting_only: RwSignal::new(false),
			database_locks: RwSignal::new(false),
			sort: RwSignal::new(None),
		}
	}
}

fn status(l: &Lock) -> String {
	match l.status.as_str() {
		"GRANT" => t!("Granted").to_owned(),
		"WAIT" => t!("Waiting").to_owned(),
		"CONVERT" => t!("Waiting to convert").to_owned(),
		other => other.to_owned(),
	}
}

fn blocked_by(l: &Lock) -> Option<String> {
	l.blocked_by.filter(|&id| id != 0).map(|id| id.to_string())
}

fn sort_key(l: &Lock, column: usize) -> SortKey {
	match column {
		0 => SortKey::Number(f64::from(l.session_id)),
		1 => SortKey::text(&l.database),
		2 => SortKey::text(l.object.as_deref().unwrap_or_default()),
		3 => SortKey::text(l.index.as_deref().unwrap_or_default()),
		4 => SortKey::text(&l.resource_type),
		5 => SortKey::text(&l.mode),
		6 => SortKey::text(&status(l)),
		7 => SortKey::text(&blocked_by(l).unwrap_or_default()),
		8 => SortKey::wide(l.count),
		_ => SortKey::text(l.resource.as_deref().unwrap_or_default()),
	}
}

/// The shared lock on its database that every connection holds: rarely what one looks for.
fn shared_database_lock(l: &Lock) -> bool {
	l.resource_type == "DATABASE" && !l.waiting() && l.mode == "S"
}

/// `filter` is lower case: part of the database, object or index name, or the start of the session id.
fn visible(l: &Lock, filter: &str) -> bool {
	filter.is_empty()
		|| [Some(&l.database), l.object.as_ref(), l.index.as_ref()]
			.into_iter()
			.flatten()
			.any(|f| f.to_lowercase().contains(filter))
		|| l.session_id.to_string().starts_with(filter)
}

/// The rows as listed: the server's order (waiting first) unless a column is chosen.
fn shown(mut list: Vec<Lock>, filter: &str, waiting_only: bool, database_locks: bool, sort: Option<Sort>) -> Vec<Lock> {
	list.retain(|l| visible(l, filter) && (!waiting_only || l.waiting()) && (database_locks || !shared_database_lock(l)));
	sort_rows(&mut list, sort, sort_key);
	list
}

/// The Locks table. `choose` is called with the session of the row chosen.
pub(crate) fn locks_table(list: LockList, selected: RwSignal<Option<i32>>, choose: Callback<i32>) -> impl IntoView {
	let rows = move || {
		let Some(Ok(now)) = list.locks.get() else {
			return Vec::new();
		};
		shown(
			now.locks,
			&list.filter.get().trim().to_lowercase(),
			list.waiting_only.get(),
			list.database_locks.get(),
			list.sort.get(),
		)
	};
	let narrowed = move || !list.filter.with(|f| f.trim().is_empty()) || list.waiting_only.get();
	let listed = move || list.locks.with(|l| matches!(l, Some(Ok(now)) if now.visible));
	let truncated = move || list.locks.with(|l| matches!(l, Some(Ok(now)) if now.truncated));
	view! {
		{move || match list.locks.get() {
			None => Some(view! { <p class="empty">{t!("Reading the locks…")}</p> }.into_any()),
			Some(Err(e)) => {
				Some(
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any(),
				)
			}
			Some(Ok(now)) if !now.visible => {
				Some(view! { <p class="hint">{t!("Seeing the locks needs the VIEW SERVER STATE permission.")}</p> }.into_any())
			}
			Some(Ok(_)) => None,
		}}
		<Show when=listed>
			<table class="details-table" aria-label=t!("Locks")>
				<caption class="hint">
					{t!("Locks of the same session, object, mode and status are counted together.")}
					{move || {
						truncated()
							.then(|| {
								let cap = crate::features::query::results::thousands(u64::try_from(LOCKS_LISTED).unwrap_or_default());
								format!(" {}", t!("Only the first {cap} rows are listed.", cap = cap))
							})
					}}
				</caption>
				<thead>
					<SortHead columns=COLUMNS.to_vec() sort=list.sort />
				</thead>
				<tbody>
					<For
						each=rows
						key=|l| (
							l.session_id,
							l.database.clone(),
							l.resource_type.clone(),
							l.object.clone(),
							l.index.clone(),
							l.mode.clone(),
							l.status.clone(),
							l.count,
							l.resource.clone(),
							l.blocked_by,
						)
						let:l
					>
						{lock_row(&l, selected, choose)}
					</For>
				</tbody>
			</table>
			{move || {
				rows()
					.is_empty()
					.then(|| {
						let text = if narrowed() { t!("No locks match the filter.") } else { t!("No locks.") };
						view! { <p class="empty">{text}</p> }
					})
			}}
		</Show>
	}
}

fn lock_row(l: &Lock, selected: RwSignal<Option<i32>>, choose: Callback<i32>) -> impl IntoView + use<> {
	let id = l.session_id;
	view! {
		<tr
			class:selected=move || selected.get() == Some(id)
			aria-current=move || (selected.get() == Some(id)).then_some("true")
			tabindex="0"
			on:click=move |_| choose.run(id)
			on:keydown=move |ev| {
				if ev.key() == "Enter" || ev.key() == " " {
					ev.prevent_default();
					choose.run(id);
				}
			}
		>
			<td class="num">
				<strong>{id}</strong>
			</td>
			<td>
				<bdi>{l.database.clone()}</bdi>
			</td>
			<td>
				<bdi>{l.object.clone()}</bdi>
			</td>
			<td>
				<bdi>{l.index.clone()}</bdi>
			</td>
			<td class="mono">
				<bdi>{l.resource_type.clone()}</bdi>
			</td>
			<td class="mono">
				<bdi>{l.mode.clone()}</bdi>
			</td>
			<td>{l.waiting().then(|| view! { <i class="session-mark blocked" aria-hidden="true" /> })} {status(l)}</td>
			<td class="num">{blocked_by(l)}</td>
			<td class="num">{crate::features::query::results::thousands(u64::try_from(l.count).unwrap_or_default())}</td>
			<td class="mono">
				<bdi>{l.resource.clone()}</bdi>
			</td>
		</tr>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn lock(session_id: i32, object: Option<&str>, status: &str) -> Lock {
		Lock {
			session_id,
			database: "Shop".into(),
			resource_type: "KEY".into(),
			object: object.map(Into::into),
			index: None,
			mode: "X".into(),
			status: status.into(),
			count: 1,
			resource: None,
			blocked_by: None,
		}
	}

	#[test]
	fn filters_and_keeps_the_servers_order() {
		let mut database = lock(61, None, "GRANT");
		database.resource_type = "DATABASE".into();
		database.mode = "S".into();
		let list = vec![
			lock(60, Some("dbo.Orders"), "WAIT"),
			lock(52, Some("dbo.Orders"), "GRANT"),
			lock(53, None, "GRANT"),
			database,
		];
		let ids = |l: &[Lock]| l.iter().map(|l| l.session_id).collect::<Vec<_>>();
		assert_eq!(ids(&shown(list.clone(), "", false, false, None)), [60, 52, 53]);
		assert_eq!(ids(&shown(list.clone(), "", false, true, None)), [60, 52, 53, 61]);
		assert_eq!(ids(&shown(list.clone(), "", true, false, None)), [60]);
		assert_eq!(ids(&shown(list.clone(), "orders", false, false, None)), [60, 52]);
		assert_eq!(ids(&shown(list.clone(), "5", false, false, None)), [52, 53]);
		let by_session = Some(Sort {
			column: 0,
			descending: false,
		});
		assert_eq!(ids(&shown(list, "", false, false, by_session)), [52, 53, 60]);
	}
}
