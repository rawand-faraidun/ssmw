//! A server's reports (SSMS's server-level standard reports). The page is a shell of tabs; each report is a panel that
//! owns its state, reads the first time its tab is chosen and stays (with its data) when another is: the dashboard,
//! the plan cache's top queries by average or total CPU time, I/O or duration, memory use, and schema changes.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::query::Value;
use ssmw_domain::reports::{
	BufferUse, CacheRank, CachedQueries, CachedQuery, Dashboard, DatabaseLoad, MemoryUse, SchemaAction, SchemaChange,
	SchemaChanges, ServerReport, ServerReportData, uptime,
};
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, DiagnosticsCall, Reply};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, sort_rows, tr};
use wasm_bindgen::JsCast;

use crate::connection::{Api, use_link};
use crate::documents::use_documents;
use crate::features::monitoring::activity_stats::one_line;
use crate::features::query::table_export::{ExportTable, Table, maybe, text};
use crate::workspace::use_open_servers;

/// The rankings to choose from, with the column each one sorts.
const RANKS: [(CacheRank, &str, usize); 6] = [
	(CacheRank::AverageCpu, n!("Average CPU time"), 4),
	(CacheRank::TotalCpu, n!("Total CPU time"), 5),
	(CacheRank::AverageIo, n!("Average I/O"), 8),
	(CacheRank::TotalIo, n!("Total I/O"), 9),
	(CacheRank::AverageDuration, n!("Average duration"), 6),
	(CacheRank::TotalDuration, n!("Total duration"), 7),
];

const COLUMNS: [HeadColumn; 13] = [
	HeadColumn::plain(n!("Query")),
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("Object")),
	HeadColumn::number(n!("Executions")),
	HeadColumn::number(n!("Avg CPU (ms)")),
	HeadColumn::number(n!("Total CPU (ms)")),
	HeadColumn::number(n!("Avg duration (ms)")),
	HeadColumn::number(n!("Total duration (ms)")),
	HeadColumn::number(n!("Avg I/O (pages)")),
	HeadColumn::number(n!("Total I/O (pages)")),
	HeadColumn::number(n!("Plans")),
	HeadColumn::text(n!("Cached since")),
	HeadColumn::text(n!("Last run")),
];

fn rank_label(rank: CacheRank) -> &'static str {
	tr(RANKS.iter().find(|r| r.0 == rank).map_or("", |r| r.1))
}

/// The ranking's own column, sorted most first: what the server ordered by.
fn rank_sort(rank: CacheRank) -> Option<Sort> {
	RANKS.iter().find(|r| r.0 == rank).map(|r| Sort {
		column: r.2,
		descending: true,
	})
}

fn decimal(value: f64) -> String {
	if value >= 100.0 {
		format!("{value:.0}")
	} else {
		format!("{value:.2}")
	}
}

fn sort_key(q: &CachedQuery, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&q.text),
		1 => SortKey::text(q.database.as_deref().unwrap_or_default()),
		2 => SortKey::text(q.object.as_deref().unwrap_or_default()),
		3 => SortKey::wide(q.executions),
		4 => SortKey::Number(q.avg_cpu_ms()),
		5 => SortKey::Number(q.cpu_ms),
		6 => SortKey::Number(q.avg_duration_ms()),
		7 => SortKey::Number(q.duration_ms),
		8 => SortKey::Number(q.avg_io()),
		9 => SortKey::wide(q.io()),
		10 => SortKey::wide(q.plans),
		11 => SortKey::text(&q.cached_since),
		_ => SortKey::text(&q.last_execution),
	}
}

/// The queries on show, for saving: the columns on show (numbers as numbers, the whole statement), then the reads
/// and writes the I/O adds up.
fn saved(list: &[CachedQuery]) -> Table {
	let mut columns: Vec<&str> = COLUMNS.iter().map(|c| tr(c.label)).collect();
	columns.extend([t!("Logical reads"), t!("Logical writes")]);
	let mut table = Table::new(&columns);
	table.rows = list
		.iter()
		.map(|q| {
			vec![
				text(q.text.clone()),
				maybe(q.database.clone()),
				maybe(q.object.clone()),
				Value::Int(q.executions),
				Value::Float(q.avg_cpu_ms()),
				Value::Float(q.cpu_ms),
				Value::Float(q.avg_duration_ms()),
				Value::Float(q.duration_ms),
				Value::Float(q.avg_io()),
				Value::Int(q.io()),
				Value::Int(q.plans),
				text(q.cached_since.clone()),
				text(q.last_execution.clone()),
				Value::Int(q.reads),
				Value::Int(q.writes),
			]
		})
		.collect();
	table
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
	Dashboard,
	TopQueries,
	Memory,
	SchemaChanges,
}

const SECTIONS: [(Section, &str); 4] = [
	(Section::Dashboard, n!("Dashboard")),
	(Section::TopQueries, n!("Top queries")),
	(Section::Memory, n!("Memory")),
	(Section::SchemaChanges, n!("Schema changes")),
];

/// Each page's own element ids (a server can have more than one page open).
static PAGES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The page: a server's reports.
#[component]
pub(crate) fn ServerReportsView(connection: ConnectionId) -> impl IntoView {
	let open = use_open_servers();
	let (server, azure_db) = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((String::new(), false), |s| {
				(s.name.clone(), s.info.engine == Engine::AzureSqlDatabase)
			})
	});
	let title = t!("Server reports · {server}", server = server.clone());
	let label = title.clone();
	let server = StoredValue::new(server);
	let page = PAGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let tab_id = move |s: Section| format!("server-reports-{page}-{s:?}");
	let panel_id = move |s: Section| format!("server-reports-{page}-{s:?}-panel");
	let section = RwSignal::new(Section::Dashboard);
	// The panels shown so far: they stay, so going back to one doesn't read it again.
	let shown = RwSignal::new(vec![Section::Dashboard]);
	let choose = move |s: Section| {
		section.set(s);
		if !shown.with_untracked(|v| v.contains(&s)) {
			shown.update(|v| v.push(s));
		}
	};
	let keys = move |ev: leptos::ev::KeyboardEvent| {
		// Alt+arrows go back and forward in the browser: only plain keys move between tabs.
		if ev.alt_key() || ev.ctrl_key() || ev.meta_key() || ev.shift_key() {
			return;
		}
		let count = SECTIONS.len();
		let at = SECTIONS
			.iter()
			.position(|x| x.0 == section.get_untracked())
			.unwrap_or(0);
		let rtl = document()
			.document_element()
			.and_then(|e| e.get_attribute("dir"))
			.is_some_and(|d| d == "rtl");
		let next = match ev.key().as_str() {
			"ArrowRight" if rtl => at + count - 1,
			"ArrowLeft" if !rtl => at + count - 1,
			"ArrowRight" | "ArrowLeft" => at + 1,
			"Home" => 0,
			"End" => count - 1,
			_ => return,
		} % count;
		ev.prevent_default();
		let s = SECTIONS[next].0;
		choose(s);
		ssmw_ui_kit::refocus(
			document()
				.get_element_by_id(&tab_id(s))
				.and_then(|el| el.dyn_into().ok()),
		);
	};
	let panel = move |s: Section| match s {
		Section::Dashboard => view! { <DashboardPanel connection=connection server=server azure_db=azure_db /> }.into_any(),
		Section::TopQueries => {
			view! { <TopQueries connection=connection server=server.get_value() azure_db=azure_db /> }.into_any()
		}
		Section::Memory => view! { <MemoryPanel connection=connection server=server azure_db=azure_db /> }.into_any(),
		Section::SchemaChanges => {
			view! { <SchemaChangesPanel connection=connection server=server azure_db=azure_db /> }.into_any()
		}
	};
	view! {
		<div class="page-form activity-monitor server-reports" role="region" aria-label=label>
			<header class="page-head">
				<h2>{title}</h2>
			</header>
			<div class="activity-tabs report-tabs" role="tablist" aria-label=t!("Reports") on:keydown=keys>
				{SECTIONS
					.into_iter()
					.map(|(s, name)| {
						view! {
							<button
								role="tab"
								id=tab_id(s)
								aria-controls=panel_id(s)
								aria-selected=move || (section.get() == s).to_string()
								tabindex=move || if section.get() == s { "0" } else { "-1" }
								on:click=move |_| choose(s)
							>
								{tr(name)}
							</button>
						}
					})
					.collect_view()}
			</div>
			{SECTIONS
				.into_iter()
				.map(|(s, _)| {
					view! {
						<div
							class="report-panel"
							role="tabpanel"
							id=panel_id(s)
							aria-labelledby=tab_id(s)
							tabindex="0"
							hidden=move || section.get() != s
						>
							<Show when=move || shown.with(|v| v.contains(&s))>{move || panel(s)}</Show>
						</div>
					}
				})
				.collect_view()}
		</div>
	}
}

/// One report's reading: the last result stays on show (dimmed) while the next is read, and when that fails.
struct Reading<T: Send + Sync + 'static> {
	data: RwSignal<Option<T>>,
	error: RwSignal<Option<String>>,
	loading: RwSignal<bool>,
	/// Each read bumps it: a reply to an earlier one is dropped.
	generation: StoredValue<u64>,
}

impl<T: Send + Sync + 'static> Clone for Reading<T> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<T: Send + Sync + 'static> Copy for Reading<T> {}

impl<T: Send + Sync + 'static> Reading<T> {
	fn new() -> Self {
		Self {
			data: RwSignal::new(None),
			error: RwSignal::new(None),
			loading: RwSignal::new(false),
			generation: StoredValue::new(0),
		}
	}

	fn read(self, api: Api, connection: ConnectionId, report: ServerReport, pick: fn(ServerReportData) -> Option<T>) {
		self.generation.update_value(|g| *g += 1);
		let mine = self.generation.get_value();
		self.loading.set(true);
		spawn_local(async move {
			let result = match api.call(DiagnosticsCall::ServerReport { connection, report }).await {
				Ok(Reply::ServerReport(data)) => pick(data).ok_or_else(|| t!("unexpected reply").to_owned()),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if self.generation.try_get_value() != Some(mine) {
				return;
			}
			let _ = self.loading.try_set(false);
			match result {
				Ok(data) => {
					let _ = self.error.try_set(None);
					let _ = self.data.try_set(Some(data));
				}
				Err(e) => {
					let _ = self.error.try_set(Some(e));
				}
			}
		});
	}

	fn error_view(self) -> impl IntoView {
		move || {
			self.error.get().map(|e| {
				view! {
					<p class="auth-error" role="alert">
						{e}
					</p>
				}
			})
		}
	}
}

const VIEW_SERVER_STATE: &str = n!(
	"This report needs the VIEW SERVER STATE permission (or VIEW SERVER PERFORMANCE STATE on SQL Server 2022 and later; VIEW DATABASE STATE on Azure SQL Database)."
);

#[allow(clippy::cast_precision_loss, reason = "display only")]
fn kb_text(kb: i64) -> String {
	let k = kb as f64;
	if kb >= 1_048_576 {
		format!("{:.1} GB", k / 1_048_576.0)
	} else if kb >= 1024 {
		format!("{:.0} MB", k / 1024.0)
	} else {
		format!("{kb} KB")
	}
}

#[allow(clippy::cast_precision_loss, reason = "display only")]
fn mb(bytes: i64) -> f64 {
	bytes as f64 / 1_048_576.0
}

#[allow(clippy::cast_precision_loss, reason = "display only")]
fn kb_mb(kb: i64) -> f64 {
	kb as f64 / 1024.0
}

/// A share bar with its text: `part` of `whole` (the bar), `text` beside it.
fn share(part: f64, whole: f64, text: String) -> impl IntoView {
	let width = if whole > 0.0 {
		(part / whole * 100.0).clamp(0.0, 100.0)
	} else {
		0.0
	};
	view! {
		<span class="share">
			<span class="share-bar" aria-hidden="true">
				<span style:inline-size=format!("{width:.1}%") />
			</span>
			<bdi>{text}</bdi>
		</span>
	}
}

/// A fact tile: a label, a value and an optional note under it.
fn fact(label: &'static str, value: String, note: Option<String>) -> impl IntoView {
	view! {
		<div>
			<dt>{label}</dt>
			<dd>
				<bdi>{value}</bdi>
				{note.map(|n| view! { <span class="hint">{n}</span> })}
			</dd>
		</div>
	}
}

fn refresh_button(refresh: RwSignal<u32>) -> impl IntoView {
	view! { <button on:click=move |_| refresh.update(|n| *n += 1)>{icon("refresh-cw")} {t!("Refresh")}</button> }
}

const LOAD_COLUMNS: [HeadColumn; 7] = [
	HeadColumn::text(n!("Database")),
	HeadColumn::number(n!("CPU (ms)")),
	HeadColumn::number(n!("CPU share")),
	HeadColumn::number(n!("Logical reads")),
	HeadColumn::number(n!("Read (MB)")),
	HeadColumn::number(n!("Written (MB)")),
	HeadColumn::number(n!("I/O wait (ms)")),
];

fn load_key(d: &DatabaseLoad, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&d.database),
		1 | 2 => SortKey::Number(d.cpu_ms),
		3 => SortKey::wide(d.logical_reads),
		4 => SortKey::wide(d.read_bytes),
		5 => SortKey::wide(d.written_bytes),
		_ => SortKey::wide(d.io_stall_ms),
	}
}

fn saved_loads(list: &[DatabaseLoad], total_cpu: f64) -> Table {
	let columns: Vec<&str> = LOAD_COLUMNS.iter().map(|c| tr(c.label)).collect();
	let mut table = Table::new(&columns);
	table.rows = list
		.iter()
		.map(|d| {
			vec![
				text(d.database.clone()),
				Value::Float(d.cpu_ms),
				Value::Float(if total_cpu > 0.0 {
					d.cpu_ms / total_cpu * 100.0
				} else {
					0.0
				}),
				Value::Int(d.logical_reads),
				Value::Float(mb(d.read_bytes)),
				Value::Float(mb(d.written_bytes)),
				Value::Int(d.io_stall_ms),
			]
		})
		.collect();
	table
}

/// The server at a glance, and each database's share of the work (SSMS's Server Dashboard).
#[component]
fn DashboardPanel(connection: ConnectionId, server: StoredValue<String>, azure_db: bool) -> impl IntoView {
	let api = use_link();
	let reading = Reading::<Dashboard>::new();
	let refresh = RwSignal::new(0_u32);
	Effect::new(move |_| {
		refresh.track();
		reading.read(api, connection, ServerReport::Dashboard, |d| match d {
			ServerReportData::Dashboard(d) => Some(d),
			_ => None,
		});
	});
	let sort = RwSignal::new(Some(Sort {
		column: 1,
		descending: true,
	}));
	let sorted = move || {
		let mut list = reading
			.data
			.with_untracked(|d| d.as_ref().map(|d| d.by_database.clone()))
			.unwrap_or_default();
		sort_rows(&mut list, sort.get_untracked(), load_key);
		list
	};
	let total_cpu = move || {
		reading
			.data
			.with_untracked(|d| d.as_ref().map_or(0.0, |d| d.by_database.iter().map(|b| b.cpu_ms).sum()))
	};
	let save = Callback::new(move |()| saved_loads(&sorted(), total_cpu()));
	let file = Signal::derive(move || format!("{} - {}", server.get_value(), t!("Load by database")));
	let loading = reading.loading;
	view! {
		<section class="disk-usage">
			<div class="toolbar">
				{refresh_button(refresh)} <span class="grow" />
				<ExportTable
					name=file
					rows=save
					disabled=Signal::derive(move || !reading.data.with(|d| d.as_ref().is_some_and(|d| !d.by_database.is_empty())))
				/>
			</div>
			<p class="hint status-line" role="status">
				{move || loading.get().then(|| t!("Reading the server's state…"))}
			</p>
			{reading.error_view()}
			{move || match reading.data.get() {
				None => ().into_any(),
				Some(d) if !d.visible => view! { <p class="hint">{tr(VIEW_SERVER_STATE)}</p> }.into_any(),
				Some(d) => {
					let (days, hours, minutes) = uptime(d.up_minutes);
					let total = d.by_database.iter().map(|b| b.cpu_ms).sum::<f64>();
					let rows = move || {
						sort.track();
						reading.data.track();
						sorted()
							.into_iter()
							.map(|b| {
								let percent = if total > 0.0 { b.cpu_ms / total * 100.0 } else { 0.0 };
								view! {
									<tr>
										<td>
											<bdi>{b.database.clone()}</bdi>
										</td>
										<td class="num">{decimal(b.cpu_ms)}</td>
										<td class="num">{share(percent, 100.0, format!("{percent:.1}%"))}</td>
										<td class="num">{b.logical_reads}</td>
										<td class="num">{format!("{:.1}", mb(b.read_bytes))}</td>
										<td class="num">{format!("{:.1}", mb(b.written_bytes))}</td>
										<td class="num">{b.io_stall_ms}</td>
									</tr>
								}
							})
							.collect_view()
					};
					view! {
						<dl class="fact-tiles" class:dimmed=move || loading.get()>
							{fact(
								t!("Started"),
								d.started.clone(),
								Some(t!("Up {0} d {1} h {2} min", 0 = days, 1 = hours, 2 = minutes)),
							)}
							{(!azure_db)
								.then(|| {
									view! {
										{fact(t!("Processors"), d.cpus.to_string(), None)}
										{fact(t!("Physical memory"), kb_text(d.physical_memory_kb), None)}
									}
								})}
							{fact(t!("Server memory"), kb_text(d.committed_kb), Some(t!("Target: {0}", 0 = kb_text(d.target_kb))))}
							{fact(t!("User sessions"), d.sessions.to_string(), None)}
							{fact(t!("Running requests"), d.requests.to_string(), Some(t!("Blocked: {0}", 0 = d.blocked)))}
							{fact(t!("Databases online"), d.databases_online.to_string(), Some(t!("Of {0}", 0 = d.databases)))}
						</dl>
						<div class="section-head">
							<h3>{t!("Load by database")}</h3>
						</div>
						<p class="hint">
							{t!(
								"CPU and logical reads of the statements in the plan cache, by the database they were compiled in (ad hoc batches: the session's database); file reads, writes and I/O waits since the server started."
							)}
						</p>
						<div class="table-scroll" aria-busy=move || loading.get().then_some("true")>
							<table class="details-table boxed static-rows" class:dimmed=move || loading.get()>
								<caption class="visually-hidden">{t!("Load by database")}</caption>
								<thead>
									<SortHead columns=LOAD_COLUMNS.to_vec() sort=sort />
								</thead>
								<tbody>{rows}</tbody>
							</table>
						</div>
					}
						.into_any()
				}
			}}
		</section>
	}
}

const BUFFER_COLUMNS: [HeadColumn; 4] = [
	HeadColumn::text(n!("Database")),
	HeadColumn::number(n!("Cached (MB)")),
	HeadColumn::number(n!("Dirty (MB)")),
	HeadColumn::number(n!("Pages")),
];

fn buffer_key(b: &BufferUse, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&b.database),
		1 | 3 => SortKey::wide(b.pages),
		_ => SortKey::wide(b.dirty_pages),
	}
}

#[allow(clippy::cast_precision_loss, reason = "display only")]
fn pages_mb(pages: i64) -> f64 {
	pages as f64 * 8.0 / 1024.0
}

fn saved_buffers(list: &[BufferUse]) -> Table {
	let columns: Vec<&str> = BUFFER_COLUMNS.iter().map(|c| tr(c.label)).collect();
	let mut table = Table::new(&columns);
	table.rows = list
		.iter()
		.map(|b| {
			vec![
				text(b.database.clone()),
				Value::Float(pages_mb(b.pages)),
				Value::Float(pages_mb(b.dirty_pages)),
				Value::Int(b.pages),
			]
		})
		.collect();
	table
}

/// Where the server's memory is (SSMS's Memory Consumption).
#[component]
fn MemoryPanel(connection: ConnectionId, server: StoredValue<String>, azure_db: bool) -> impl IntoView {
	let api = use_link();
	let reading = Reading::<MemoryUse>::new();
	let refresh = RwSignal::new(0_u32);
	// Counting buffers reads a row per page in memory: only while asked for (then with every refresh).
	let buffers = RwSignal::new(false);
	Effect::new(move |_| {
		refresh.track();
		let buffers = buffers.get();
		reading.read(api, connection, ServerReport::Memory { buffers }, |d| match d {
			ServerReportData::Memory(m) => Some(m),
			_ => None,
		});
	});
	let sort = RwSignal::new(Some(Sort {
		column: 1,
		descending: true,
	}));
	let sorted = move || {
		let mut list = reading
			.data
			.with_untracked(|m| m.as_ref().and_then(|m| m.buffers.clone()))
			.unwrap_or_default();
		sort_rows(&mut list, sort.get_untracked(), buffer_key);
		list
	};
	let save = Callback::new(move |()| saved_buffers(&sorted()));
	let file = Signal::derive(move || format!("{} - {}", server.get_value(), t!("Buffer pool by database")));
	let loading = reading.loading;
	let kb = |v: Option<i64>| v.map_or_else(|| "–".to_owned(), kb_text);
	let count = |v: Option<i64>| v.map_or_else(|| "–".to_owned(), |v| v.to_string());
	view! {
		<section class="disk-usage">
			<div class="toolbar">
				{refresh_button(refresh)} <label class="inline">
					<input type="checkbox" bind:checked=buffers />
					{t!("Count buffer pages per database")}
				</label> <span class="grow" />
				<ExportTable
					name=file
					rows=save
					disabled=Signal::derive(move || !reading.data.with(|m| m.as_ref().is_some_and(|m| m.buffers.is_some())))
				/>
			</div>
			<p class="hint">
				{azure_db.then(|| t!("On Azure SQL Database these are the database's own figures."))} " "
				{t!(
					"Counting buffer pages reads one row per page in memory: on a server with hundreds of GB it takes minutes."
				)}
			</p>
			<p class="hint status-line" role="status">
				{move || {
					loading
						.get()
						.then(|| {
							if buffers.get_untracked() {
								t!("Reading the server's memory and counting buffer pages…")
							} else {
								t!("Reading the server's memory…")
							}
						})
				}}
			</p>
			{reading.error_view()}
			{move || match reading.data.get() {
				None => ().into_any(),
				Some(m) if !m.visible => view! { <p class="hint">{tr(VIEW_SERVER_STATE)}</p> }.into_any(),
				Some(m) => {
					let largest = m.clerks.iter().map(|c| c.kb).max().unwrap_or(0);
					#[allow(clippy::cast_precision_loss, reason = "display only")]
					let clerks = m
						.clerks
						.iter()
						.map(|c| {
							view! {
								<tr>
									<td class="mono">
										<bdi>{c.clerk.clone()}</bdi>
									</td>
									<td class="num">{share(c.kb as f64, largest as f64, format!("{:.0}", kb_mb(c.kb)))}</td>
								</tr>
							}
						})
						.collect_view();
					let has_buffers = m.buffers.is_some();
					let cached = m.buffers.as_ref().map_or(0, |b| b.iter().map(|b| b.pages).max().unwrap_or(0));
					let buffer_rows = move || {
						sort.track();
						reading.data.track();
						#[allow(clippy::cast_precision_loss, reason = "display only")]
						sorted()
							.into_iter()
							.map(|b| {
								view! {
									<tr>
										<td>
											<bdi>{b.database.clone()}</bdi>
										</td>
										<td class="num">{share(b.pages as f64, cached as f64, format!("{:.1}", pages_mb(b.pages)))}</td>
										<td class="num">{format!("{:.1}", pages_mb(b.dirty_pages))}</td>
										<td class="num">{b.pages}</td>
									</tr>
								}
							})
							.collect_view()
					};
					view! {
						<dl class="fact-tiles" class:dimmed=move || loading.get()>
							{fact(t!("Server memory in use"), kb(m.total_kb), None)}
							{fact(t!("Target server memory"), kb(m.target_kb), None)}
							{fact(t!("Database cache"), kb(m.database_cache_kb), None)}
							{fact(t!("Stolen memory"), kb(m.stolen_kb), Some(t!("Plans, locks, grants and the like").to_owned()))}
							{fact(
								t!("Page life expectancy"),
								m.page_life_expectancy.map_or_else(|| "–".to_owned(), |s| t!("{0} s", 0 = s)),
								None,
							)}
							{fact(
								t!("Memory grants pending"),
								count(m.grants_pending),
								Some(t!("Outstanding: {0}", 0 = count(m.grants_outstanding))),
							)}
						</dl>
						<div class="section-head">
							<h3>{t!("Memory clerks")}</h3>
						</div>
						<div class="table-scroll">
							<table class="details-table boxed static-rows" class:dimmed=move || loading.get()>
								<caption class="visually-hidden">{t!("Memory clerks")}</caption>
								<thead>
									<tr>
										<th scope="col">{t!("Clerk")}</th>
										<th scope="col" class="num">
											{t!("Memory (MB)")}
										</th>
									</tr>
								</thead>
								<tbody>{clerks}</tbody>
							</table>
						</div>
						{has_buffers
							.then(|| {
								view! {
									<div class="section-head">
										<h3>{t!("Buffer pool by database")}</h3>
									</div>
									<div class="table-scroll" aria-busy=move || loading.get().then_some("true")>
										<table class="details-table boxed static-rows" class:dimmed=move || loading.get()>
											<caption class="visually-hidden">{t!("Buffer pool by database")}</caption>
											<thead>
												<SortHead columns=BUFFER_COLUMNS.to_vec() sort=sort />
											</thead>
											<tbody>{buffer_rows}</tbody>
										</table>
									</div>
								}
							})}
					}
						.into_any()
				}
			}}
		</section>
	}
}

const CHANGE_COLUMNS: [HeadColumn; 8] = [
	HeadColumn::text(n!("Time")),
	HeadColumn::text(n!("Change")),
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("Object")),
	HeadColumn::text(n!("Type")),
	HeadColumn::text(n!("Login")),
	HeadColumn::text(n!("Application")),
	HeadColumn::text(n!("Host")),
];

fn action_label(action: SchemaAction) -> &'static str {
	match action {
		SchemaAction::Created => t!("Created"),
		SchemaAction::Dropped => t!("Dropped"),
		SchemaAction::Altered => t!("Altered"),
	}
}

/// What a trace object type code names; the code itself when it isn't one of these.
fn kind_label(code: &str) -> &str {
	let name = match code {
		"U" => n!("Table"),
		"V" => n!("View"),
		"P" | "PC" | "X" => n!("Procedure"),
		"FN" | "IF" | "TF" | "FS" | "FT" | "AF" => n!("Function"),
		"TR" | "TA" => n!("Trigger"),
		"IX" => n!("Index"),
		"PK" => n!("Primary key"),
		"UQ" => n!("Unique constraint"),
		"F" => n!("Foreign key"),
		"C" => n!("Check constraint"),
		"D" => n!("Default"),
		"SN" => n!("Synonym"),
		"SO" => n!("Sequence"),
		"TT" | "TY" => n!("Type"),
		"SQ" => n!("Queue"),
		"DB" => n!("Database"),
		"SC" => n!("Schema"),
		"US" => n!("User"),
		"AS" => n!("Assembly"),
		"PF" => n!("Partition function"),
		"PS" => n!("Partition scheme"),
		_ => return code,
	};
	tr(name)
}

fn change_key(c: &SchemaChange, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&c.changed),
		1 => SortKey::text(action_label(c.action)),
		2 => SortKey::text(&c.database),
		3 => SortKey::text(c.object.as_deref().unwrap_or_default()),
		4 => SortKey::text(kind_label(&c.kind)),
		5 => SortKey::text(&c.login),
		6 => SortKey::text(&c.application),
		_ => SortKey::text(&c.host),
	}
}

fn saved_changes(list: &[SchemaChange]) -> Table {
	let columns: Vec<&str> = CHANGE_COLUMNS.iter().map(|c| tr(c.label)).collect();
	let mut table = Table::new(&columns);
	table.rows = list
		.iter()
		.map(|c| {
			vec![
				text(c.changed.clone()),
				text(action_label(c.action).to_owned()),
				text(c.database.clone()),
				maybe(c.object.clone()),
				text(kind_label(&c.kind).to_owned()),
				text(c.login.clone()),
				text(c.application.clone()),
				text(c.host.clone()),
			]
		})
		.collect();
	table
}

/// Whether a change is on show: its database chosen (or all), and the filter in its object, login or application.
fn matches(c: &SchemaChange, database: &str, filter: &str) -> bool {
	(database.is_empty() || c.database == database)
		&& (filter.is_empty()
			|| [c.object.as_deref().unwrap_or_default(), &c.login, &c.application]
				.iter()
				.any(|f| f.to_lowercase().contains(filter)))
}

/// Objects created, altered and dropped, as the default trace kept them (SSMS's Schema Changes History).
#[component]
fn SchemaChangesPanel(connection: ConnectionId, server: StoredValue<String>, azure_db: bool) -> impl IntoView {
	let api = use_link();
	let reading = Reading::<SchemaChanges>::new();
	let refresh = RwSignal::new(0_u32);
	Effect::new(move |_| {
		refresh.track();
		if azure_db {
			reading.data.set(Some(SchemaChanges::default()));
			return;
		}
		reading.read(api, connection, ServerReport::SchemaChanges, |d| match d {
			ServerReportData::SchemaChanges(c) => Some(c),
			_ => None,
		});
	});
	let database = RwSignal::new(String::new());
	let filter = RwSignal::new(String::new());
	let sort = RwSignal::new(Some(Sort {
		column: 0,
		descending: true,
	}));
	let shown = move || {
		let database = database.get_untracked();
		let filter = filter.get_untracked().trim().to_lowercase();
		let mut list: Vec<SchemaChange> = reading
			.data
			.with_untracked(|c| {
				c.as_ref().map(|c| {
					c.changes
						.iter()
						.filter(|x| matches(x, &database, &filter))
						.cloned()
						.collect()
				})
			})
			.unwrap_or_default();
		sort_rows(&mut list, sort.get_untracked(), change_key);
		list
	};
	let databases = move || {
		let mut names: Vec<String> = reading
			.data
			.with(|c| {
				c.as_ref()
					.map(|c| c.changes.iter().map(|x| x.database.clone()).collect())
			})
			.unwrap_or_default();
		names.sort_unstable_by_key(|n| n.to_lowercase());
		names.dedup();
		names
	};
	let save = Callback::new(move |()| saved_changes(&shown()));
	let file = Signal::derive(move || format!("{} - {}", server.get_value(), t!("Schema changes")));
	let loading = reading.loading;
	let available = move || {
		reading
			.data
			.with(|c| c.as_ref().is_some_and(|c| c.supported && c.enabled && c.visible))
	};
	// A database chosen before a refresh that no longer has changes: all of them again.
	Effect::new(move |_| {
		let chosen = database.get_untracked();
		if !chosen.is_empty() && !databases().contains(&chosen) {
			database.set(String::new());
		}
	});
	let count = move || {
		reading.data.with(|c| {
			c.as_ref().filter(|c| c.supported && c.enabled && c.visible).map(|c| {
				database.track();
				filter.track();
				let all = c.changes.len();
				let on_show = shown().len();
				if on_show == all {
					t!("{0} changes", 0 = all)
				} else {
					t!("{0} of {1} changes", 0 = on_show, 1 = all)
				}
			})
		})
	};
	view! {
		<section class="disk-usage">
			<div class="toolbar">
				{refresh_button(refresh)} <Show when=available>
					<label>
						{t!("Database")} " " <select on:change=move |ev| database.set(event_target_value(&ev))>
							<option value="" prop:selected=move || database.get().is_empty()>
								{t!("All databases")}
							</option>
							{move || {
								databases()
									.into_iter()
									.map(|name| {
										let chosen = name.clone();
										let value = name.clone();
										view! {
											<option value=value prop:selected=move || database.get() == chosen>
												{name}
											</option>
										}
									})
									.collect_view()
							}}
						</select>
					</label>
					<label class="search-field">
						{icon("list-filter")}
						<input
							type="search"
							placeholder=t!("Object, login or application")
							aria-label=t!("Filter changes")
							prop:value=move || filter.get()
							on:input=move |ev| filter.set(event_target_value(&ev))
						/>
					</label>
				</Show> <span class="grow" />
				<ExportTable
					name=file
					rows=save
					disabled=Signal::derive(move || !reading.data.with(|c| c.as_ref().is_some_and(|c| !c.changes.is_empty())))
				/>
			</div>
			<p class="hint">
				{t!(
					"Objects created, altered and dropped, newest first (at most 1000), as the default trace kept them: it keeps five files of 20 MB, so on a busy server only the last hours. A change takes a few seconds to show. tempdb and statistics are left out."
				)}
			</p>
			<p class="hint status-line" role="status">
				{move || loading.get().then(|| t!("Reading the default trace…"))}
			</p>
			<p class="hint count-line">{count}</p>
			{reading.error_view()}
			{move || match reading.data.get() {
				None => ().into_any(),
				Some(c) if !c.supported => {
					view! {
						<p class="hint">{t!("Azure SQL Database has no default trace, so there is no schema change history.")}</p>
					}
						.into_any()
				}
				Some(c) if !c.visible => {
					view! { <p class="hint">{t!("Reading the default trace needs the ALTER TRACE permission.")}</p> }.into_any()
				}
				Some(c) if !c.enabled => {
					view! {
						<p class="hint">{t!("The default trace is off on this server (the 'default trace enabled' option).")}</p>
					}
						.into_any()
				}
				Some(c) if c.changes.is_empty() => {
					view! { <p class="empty">{t!("No schema changes in the default trace.")}</p> }.into_any()
				}
				Some(_) => {
					let rows = move || {
						sort.track();
						database.track();
						filter.track();
						reading.data.track();
						shown()
							.into_iter()
							.map(|c| {
								view! {
									<tr>
										<td>
											<bdi>{c.changed.clone()}</bdi>
										</td>
										<td>{action_label(c.action)}</td>
										<td>
											<bdi>{c.database.clone()}</bdi>
										</td>
										<td>
											<bdi>{c.object.clone()}</bdi>
										</td>
										<td>{kind_label(&c.kind).to_owned()}</td>
										<td>
											<bdi>{c.login.clone()}</bdi>
										</td>
										<td>
											<bdi>{c.application.clone()}</bdi>
										</td>
										<td>
											<bdi>{c.host.clone()}</bdi>
										</td>
									</tr>
								}
							})
							.collect_view()
					};
					view! {
						<p
							class="empty"
							hidden=move || {
								sort.track();
								database.track();
								filter.track();
								!shown().is_empty()
							}
						>
							{t!("No changes match.")}
						</p>
						<div class="table-scroll tall" aria-busy=move || loading.get().then_some("true")>
							<table class="details-table boxed static-rows" class:dimmed=move || loading.get()>
								<caption class="visually-hidden">{t!("Schema changes")}</caption>
								<thead>
									<SortHead columns=CHANGE_COLUMNS.to_vec() sort=sort />
								</thead>
								<tbody>{rows}</tbody>
							</table>
						</div>
					}
						.into_any()
				}
			}}
		</section>
	}
}

/// The plan cache's top statements (SSMS's Performance - Top Queries by Average / Total CPU Time and IO).
#[component]
fn TopQueries(connection: ConnectionId, server: String, azure_db: bool) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let server = StoredValue::new(server);
	let rank = RwSignal::new(CacheRank::default());
	let refresh = RwSignal::new(0_u32);
	// The last list read: it stays on show (dimmed) while the next is read, and when that fails.
	let top = RwSignal::new(None::<CachedQueries>);
	let error = RwSignal::new(None::<String>);
	let loading = RwSignal::new(false);
	let status = RwSignal::new(String::new());
	let sort = RwSignal::new(rank_sort(CacheRank::default()));
	// Each read bumps it: a reply to an earlier one is dropped.
	let generation = StoredValue::new(0_u64);
	Effect::new(move |_| {
		refresh.track();
		let rank = rank.get();
		generation.update_value(|g| *g += 1);
		let mine = generation.get_value();
		loading.set(true);
		status.set(t!("Reading the plan cache…").to_owned());
		spawn_local(async move {
			let result = match api.call(DiagnosticsCall::CachedQueries { connection, rank }).await {
				Ok(Reply::CachedQueries(q)) => Ok(q),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if generation.try_get_value() != Some(mine) {
				return;
			}
			let _ = loading.try_set(false);
			match result {
				Ok(q) => {
					let _ = status.try_set(if q.visible {
						t!(
							"{0} statements by {1}.",
							0 = q.queries.len(),
							1 = rank_label(rank).to_lowercase()
						)
					} else {
						String::new()
					});
					let _ = error.try_set(None);
					let _ = top.try_set(Some(q));
				}
				Err(e) => {
					let _ = status.try_set(String::new());
					let _ = error.try_set(Some(e));
				}
			}
		});
	});
	let open_text = move |q: &CachedQuery| {
		// The statement's own database, so its names resolve as they did (Azure SQL Database: there is only one).
		let database = if azure_db { None } else { q.database.clone() };
		docs.open_query(connection, server.get_value(), database, Some(q.text.clone()));
	};
	let sorted = move || {
		let mut list = top
			.with_untracked(|t| t.as_ref().map(|t| t.queries.clone()))
			.unwrap_or_default();
		sort_rows(&mut list, sort.get_untracked(), sort_key);
		list
	};
	let save = Callback::new(move |()| saved(&sorted()));
	let file = Signal::derive(move || format!("{} - {}", server.get_value(), rank_label(rank.get())));
	let permission = if azure_db {
		t!("The plan cache needs the VIEW DATABASE STATE permission on this database.")
	} else {
		t!(
			"The plan cache needs the VIEW SERVER STATE permission (or VIEW SERVER PERFORMANCE STATE on SQL Server 2022 and later)."
		)
	};

	view! {
		<section class="disk-usage">
			<div class="toolbar">
				<label>
					{t!("Rank by")} " "
					<select on:change=move |ev| {
						let value = event_target_value(&ev);
						let chosen = CacheRank::ALL.into_iter().find(|r| r.code() == value).unwrap_or_default();
						sort.set(rank_sort(chosen));
						rank.set(chosen);
					}>
						{RANKS
							.iter()
							.map(|&(r, label, _)| {
								view! {
									<option value=r.code() prop:selected=move || rank.get() == r>
										{tr(label)}
									</option>
								}
							})
							.collect_view()}
					</select>
				</label>
				<button on:click=move |_| refresh.update(|n| *n += 1)>{icon("refresh-cw")} {t!("Refresh")}</button>
				<span class="grow" />
				<ExportTable
					name=file
					rows=save
					disabled=Signal::derive(move || !top.with(|t| t.as_ref().is_some_and(|q| !q.queries.is_empty())))
				/>
			</div>
			<p class="hint">
				{if azure_db {
					t!(
						"The 50 statements in this database's plan cache that rank highest, with what they cost since they were cached (server time). Statements no longer cached are not counted."
					)
				} else {
					t!(
						"The 50 statements in the plan cache that rank highest, with what they cost since they were cached (server time). Statements no longer cached are not counted."
					)
				}}
			</p>
			// Always present, so screen readers announce what is put into it.
			<p class="hint status-line" role="status">
				{move || status.get()}
			</p>
			{move || {
				error
					.get()
					.map(|e| {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
					})
			}}
			{move || match top.get() {
				None if loading.get() => view! { <p class="empty">{t!("Reading the plan cache…")}</p> }.into_any(),
				None => ().into_any(),
				Some(q) if !q.visible => view! { <p class="hint">{permission}</p> }.into_any(),
				Some(q) if q.queries.is_empty() => view! { <p class="empty">{t!("The plan cache is empty.")}</p> }.into_any(),
				Some(_) => {
					let rows = move || {
						sort.track();
						top.track();
						sorted()
							.into_iter()
							.map(|q| {
								let shown = q.clone();
								view! {
									<tr>
										<td class="query-cell">
											<button
												class="link-button mono"
												dir="ltr"
												title=t!("Open in query window")
												on:click=move |_| open_text(&shown)
											>
												{one_line(&q.text, 60)}
											</button>
										</td>
										<td>
											<bdi>{q.database.clone()}</bdi>
										</td>
										<td>
											<bdi>{q.object.clone()}</bdi>
										</td>
										<td class="num">{q.executions}</td>
										<td class="num">{decimal(q.avg_cpu_ms())}</td>
										<td class="num">{decimal(q.cpu_ms)}</td>
										<td class="num">{decimal(q.avg_duration_ms())}</td>
										<td class="num">{decimal(q.duration_ms)}</td>
										<td class="num">{decimal(q.avg_io())}</td>
										<td class="num">{q.io()}</td>
										<td class="num">{q.plans}</td>
										<td>
											<bdi>{q.cached_since.clone()}</bdi>
										</td>
										<td>
											<bdi>{q.last_execution.clone()}</bdi>
										</td>
									</tr>
								}
							})
							.collect_view()
					};
					view! {
						<div class="table-scroll tall" aria-busy=move || loading.get().then_some("true")>
							<table class="details-table boxed static-rows" class:dimmed=move || loading.get()>
								<caption class="visually-hidden">
									{move || t!("Top queries by {0}", 0 = rank_label(rank.get()).to_lowercase())}
								</caption>
								<thead>
									<SortHead columns=COLUMNS.to_vec() sort=sort />
								</thead>
								<tbody>{rows}</tbody>
							</table>
						</div>
					}
						.into_any()
				}
			}}
		</section>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn saved_rows_match_the_header() {
		let q = CachedQuery {
			text: "SELECT 1".into(),
			database: Some("db".into()),
			object: None,
			executions: 2,
			cpu_ms: 4.0,
			duration_ms: 6.0,
			reads: 8,
			writes: 2,
			plans: 1,
			cached_since: "2026-01-01 00:00:00".into(),
			last_execution: "2026-01-02 00:00:00".into(),
		};
		let table = saved(std::slice::from_ref(&q));
		assert!(table.rows.iter().all(|r| r.len() == table.columns.len()));
		assert_eq!(table.rows[0][4], Value::Float(2.0));
		assert_eq!(table.rows[0][9], Value::Int(10));
	}

	fn change(database: &str, object: Option<&str>, login: &str) -> SchemaChange {
		SchemaChange {
			changed: "2026-01-01 00:00:00.000".into(),
			action: SchemaAction::Created,
			database: database.into(),
			object: object.map(Into::into),
			kind: "U".into(),
			login: login.into(),
			host: "h".into(),
			application: "app".into(),
		}
	}

	#[test]
	fn changes_filter_by_database_and_text() {
		let c = change("Sales", Some("Orders"), "ana");
		assert!(matches(&c, "", ""));
		assert!(matches(&c, "Sales", "ord"));
		assert!(matches(&c, "", "ana"));
		assert!(!matches(&c, "HR", ""));
		assert!(!matches(&c, "", "nobody"));
		assert!(matches(&change("Sales", None, "ana"), "Sales", "app"));
	}

	#[test]
	fn saved_tables_match_their_headers() {
		let changes = saved_changes(&[change("db", None, "l")]);
		assert!(changes.rows.iter().all(|r| r.len() == changes.columns.len()));
		assert_eq!(changes.rows[0][4], text("Table".to_owned()));
		let load = DatabaseLoad {
			database: "db".into(),
			cpu_ms: 5.0,
			logical_reads: 1,
			read_bytes: 1_048_576,
			written_bytes: 0,
			io_stall_ms: 2,
		};
		let loads = saved_loads(&[load], 10.0);
		assert!(loads.rows.iter().all(|r| r.len() == loads.columns.len()));
		assert_eq!(loads.rows[0][2], Value::Float(50.0));
		assert_eq!(loads.rows[0][4], Value::Float(1.0));
		let buffers = saved_buffers(&[BufferUse {
			database: "db".into(),
			pages: 128,
			dirty_pages: 0,
		}]);
		assert!(buffers.rows.iter().all(|r| r.len() == buffers.columns.len()));
		assert_eq!(buffers.rows[0][1], Value::Float(1.0));
	}

	#[test]
	fn sizes_and_kinds_read_naturally() {
		assert_eq!(kb_text(512), "512 KB");
		assert_eq!(kb_text(2048), "2 MB");
		assert_eq!(kb_text(3 * 1_048_576), "3.0 GB");
		assert_eq!(kind_label("IX"), "Index");
		assert_eq!(kind_label("ZZ"), "ZZ");
		assert_eq!(SECTIONS.len(), 4);
	}

	#[test]
	fn each_ranking_sorts_its_own_column() {
		for (rank, _, column) in RANKS {
			let head = COLUMNS[column].label;
			let expected = match rank {
				CacheRank::AverageCpu => "Avg CPU (ms)",
				CacheRank::TotalCpu => "Total CPU (ms)",
				CacheRank::AverageIo => "Avg I/O (pages)",
				CacheRank::TotalIo => "Total I/O (pages)",
				CacheRank::AverageDuration => "Avg duration (ms)",
				CacheRank::TotalDuration => "Total duration (ms)",
			};
			assert_eq!(head, expected, "{rank:?}");
		}
		assert_eq!(RANKS.len(), CacheRank::ALL.len());
	}
}
