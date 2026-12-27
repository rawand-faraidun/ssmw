//! Log File Viewer: the SQL Server error log and the SQL Server Agent log — any archive, newest first, filtered by text.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::logs::{LogArchive, LogEntry, LogKind, LogPage};
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, sort_rows};

use crate::connection::use_link;

/// Entries worth a second look (SSMS has no levels for the SQL Server log; these words carry them).
fn is_error(source: &str, text: &str, kind: LogKind) -> bool {
	match kind {
		// Agent: 1 = error, 2 = warning, 3 = information.
		LogKind::Agent => source == "1",
		LogKind::SqlServer => text.starts_with("Error:") || text.contains(" failed") || text.contains("Severity: 2"),
	}
}

/// The entries' columns; the Agent's log has levels where SQL Server's has sources.
fn columns(kind: LogKind) -> Vec<HeadColumn> {
	vec![
		HeadColumn::text(n!("Date")),
		if kind == LogKind::Agent {
			HeadColumn::text(n!("Level"))
		} else {
			HeadColumn::text(n!("Source"))
		},
		HeadColumn::text(n!("Message")),
	]
}

fn sort_key(entry: &LogEntry, column: usize) -> SortKey {
	SortKey::text(match column {
		0 => &entry.date,
		1 => &entry.source,
		_ => &entry.text,
	})
}

#[component]
pub(crate) fn LogViewer(connection: ConnectionId, kind: LogKind, archive: i32) -> impl IntoView {
	let api = use_link();
	let kind = RwSignal::new(kind);
	let archive = RwSignal::new(archive);
	let archives = RwSignal::new(Vec::<LogArchive>::new());
	let search = RwSignal::new(String::new());
	let applied = RwSignal::new(String::new());
	let page = RwSignal::new(None::<Result<LogPage, String>>);
	let refresh = RwSignal::new(0_u32);
	let sort = RwSignal::new(None::<Sort>);
	// A log can be gigabytes: by default only the last week is read.
	let since = RwSignal::new(Some(7_u32));

	Effect::new(move |_| {
		let kind = kind.get();
		spawn_local(async move {
			if let Ok(Reply::LogArchives(list)) = api.call(ServerCall::LogArchives { connection, kind }).await {
				let _ = archives.try_set(list);
			}
		});
	});
	Effect::new(move |_| {
		refresh.track();
		let (kind, archive, text, since_days) = (kind.get(), archive.get(), applied.get(), since.get());
		page.set(None);
		spawn_local(async move {
			let call = ServerCall::ReadLog {
				connection,
				kind,
				archive,
				search: Some(text).filter(|t| !t.trim().is_empty()),
				since_days,
			};
			let result = match api.call(call).await {
				Ok(Reply::LogPage(p)) => Ok(p),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = page.try_set(Some(result));
		});
	});

	view! {
		<div class="page-form activity-monitor" role="region" aria-label=t!("Log File Viewer")>
			<header class="page-head">
				<h2>{t!("Log File Viewer")}</h2>
				<p class="hint">{t!("Times are the server's.")}</p>
			</header>
			<div class="toolbar">
				<label>
					{t!("Log")} " "
					<select
						aria-label=t!("Log")
						on:change=move |ev| {
							kind.set(if event_target_value(&ev) == "agent" { LogKind::Agent } else { LogKind::SqlServer });
							archive.set(0);
						}
					>
						<option value="sql" selected=move || kind.get() == LogKind::SqlServer>
							{t!("SQL Server")}
						</option>
						<option value="agent" selected=move || kind.get() == LogKind::Agent>
							{t!("SQL Server Agent")}
						</option>
					</select>
				</label>
				<label>
					{t!("File")} " "
					<select
						aria-label=t!("Log file")
						on:change=move |ev| {
							archive.set(event_target_value(&ev).parse().unwrap_or(0));
						}
					>
						{move || {
							archives
								.get()
								.into_iter()
								.map(|a| {
									let label = match (a.archive, a.date.is_empty()) {
										(0, true) => t!("Current").to_owned(),
										(0, false) => t!("Current – {0}", 0 = a.date),
										(n, _) => t!("Archive #{n} – {0}", n = n, 0 = a.date),
									};
									view! {
										<option value=a.archive.to_string() selected=a.archive == archive.get_untracked()>
											{label}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</label>
				<select aria-label=t!("Period") on:change=move |ev| since.set(event_target_value(&ev).parse().ok())>
					<option value="1">{t!("Last 24 hours")}</option>
					<option value="7" selected>
						{t!("Last 7 days")}
					</option>
					<option value="30">{t!("Last 30 days")}</option>
					<option value="">{t!("Whole file")}</option>
				</select>
				<input
					type="search"
					placeholder=t!("Filter: entries containing… (Enter)")
					aria-label=t!("Filter log entries")
					prop:value=move || search.get()
					on:input=move |ev| search.set(event_target_value(&ev))
					on:keydown=move |ev| {
						if ev.key() == "Enter" {
							applied.set(search.get_untracked());
						}
					}
				/>
				<button class="ghost" on:click=move |_| applied.set(search.get_untracked())>
					{icon("funnel")}
					{t!("Apply filter")}
				</button>
				<button class="ghost" on:click=move |_| refresh.update(|n| *n += 1)>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
			</div>
			{move || match page.get() {
				None => view! { <p class="empty">{t!("Reading the log…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
						<p class="hint">{t!("Reading the logs needs the securityadmin role (or sysadmin).")}</p>
					}
						.into_any()
				}
				Some(Ok(mut p)) => {
					sort_rows(&mut p.entries, sort.get(), sort_key);
					let count = format!(
						"{}{}",
						tn!(p.entries.len(), "{n} entry", "{n} entries"),
						if p.truncated { t!(" (only the newest are shown — filter to narrow it down)") } else { "" },
					);
					let kind = kind.get_untracked();
					let rows = p
						.entries
						.into_iter()
						.map(|e| {
							let error = is_error(&e.source, &e.text, kind);
							view! {
								<tr class:log-error=error>
									<td class="nowrap">{e.date}</td>
									<td>{e.source}</td>
									<td class="message">{e.text}</td>
								</tr>
							}
						})
						.collect_view();
					view! {
						<p class="hint">{count}</p>
						<div class="table-scroll log-table">
							<table class="details-table" aria-label=t!("Log entries")>
								<thead>
									<SortHead columns=columns(kind) sort=sort />
								</thead>
								<tbody>{rows}</tbody>
							</table>
						</div>
					}
						.into_any()
				}
			}}
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn errors_stand_out() {
		assert!(is_error(
			"spid52",
			"Error: 18456, Severity: 14, State: 8.",
			LogKind::SqlServer
		));
		assert!(is_error("Logon", "Login failed for user 'x'.", LogKind::SqlServer));
		assert!(!is_error("Server", "SQL Server is starting.", LogKind::SqlServer));
		assert!(is_error("1", "anything", LogKind::Agent));
	}
}
