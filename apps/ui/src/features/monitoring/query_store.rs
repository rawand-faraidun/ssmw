//! Query Store: a database's most expensive queries over a window (SSMS's Top Resource Consuming Queries), those that
//! got slower than before (Regressed Queries), those with a forced plan, one query tracked by its id, or what queries
//! waited on (Query Wait Statistics) — the plans each one used, and forcing or unforcing a plan.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::query::Value;
use ssmw_domain::querystore::{Metric, Regression, Report, StoredPlan, StoredQuery, TopQueries, WaitCategory};
use ssmw_protocol::{ConnectionId, DiagnosticsCall, Reply};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, sort_rows, tr};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::query::plan::{PlanCompare, PlanView};
use crate::features::query::table_export::{ExportTable, Table, maybe, text};
use crate::workspace::use_open_servers;

/// Windows in hours: last hour, day, week, month.
const WINDOWS: [(u32, &str); 4] = [
	(1, n!("last hour")),
	(24, n!("last day")),
	(168, n!("last week")),
	(720, n!("last month")),
];

fn number(value: f64) -> String {
	if value >= 100.0 {
		format!("{value:.0}")
	} else {
		format!("{value:.2}")
	}
}

fn clip(text: &str, chars: usize) -> String {
	let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
	match flat.char_indices().nth(chars) {
		Some((at, _)) => format!("{}…", &flat[..at]),
		None => flat,
	}
}

const fn unit(metric: Metric) -> &'static str {
	match metric {
		Metric::Duration | Metric::Cpu => "ms",
		Metric::Reads => "pages",
	}
}

/// A column of the queries table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
	Id,
	Total,
	/// A wait report's total: the query's wait in the category (ms).
	Wait,
	Recent,
	History,
	Worse,
	Extra,
	Executions,
	AvgDuration,
	AvgCpu,
	AvgReads,
	Plans,
	Forced,
	LastRun,
	Object,
	Text,
}

/// The columns a report shows: a regression's averages before and after, instead of the total.
fn columns(report: Report) -> Vec<Col> {
	let mut list = vec![Col::Id];
	match report {
		Report::Regressed => list.extend([Col::Extra, Col::Recent, Col::History, Col::Worse]),
		Report::Waits { .. } => list.push(Col::Wait),
		_ => list.push(Col::Total),
	}
	list.extend([
		Col::Executions,
		Col::AvgDuration,
		Col::AvgCpu,
		Col::AvgReads,
		Col::Plans,
		Col::Forced,
		Col::LastRun,
		Col::Object,
		Col::Text,
	]);
	list
}

/// A column's header; totals and averages of the metric are in its unit.
/// A query's plans, in order.
const PLAN_COLUMNS: [HeadColumn; 8] = [
	HeadColumn::number(n!("Plan")),
	HeadColumn::number(n!("Executions")),
	HeadColumn::number(n!("Avg duration (ms)")),
	HeadColumn::number(n!("Avg CPU (ms)")),
	HeadColumn::number(n!("Avg reads")),
	HeadColumn::text(n!("Last run")),
	HeadColumn::text(n!("Forced")),
	HeadColumn::hidden(n!("Actions")),
];

fn plan_sort_key(plan: &StoredPlan, column: usize) -> SortKey {
	match column {
		0 => SortKey::wide(plan.plan_id),
		1 => SortKey::wide(plan.executions),
		2 => SortKey::Number(plan.avg_duration_ms),
		3 => SortKey::Number(plan.avg_cpu_ms),
		4 => SortKey::Number(plan.avg_reads),
		5 => SortKey::text(plan.last_execution.as_deref().unwrap_or_default()),
		_ => SortKey::text(if plan.forced { "yes" } else { "" }),
	}
}

fn head(col: Col, unit: &str) -> HeadColumn {
	let pages = unit == "pages";
	match col {
		Col::Id => HeadColumn::number(t!("Query")),
		Col::Total => HeadColumn::number(if pages { t!("Total (pages)") } else { t!("Total (ms)") }),
		Col::Wait => HeadColumn::number(t!("Wait (ms)")),
		Col::Recent => HeadColumn::number(if pages {
			t!("Recent avg (pages)")
		} else {
			t!("Recent avg (ms)")
		}),
		Col::History => HeadColumn::number(if pages {
			t!("Before avg (pages)")
		} else {
			t!("Before avg (ms)")
		}),
		Col::Worse => HeadColumn::number(t!("Times worse")),
		Col::Extra => HeadColumn::number(if pages { t!("Extra (pages)") } else { t!("Extra (ms)") }),
		Col::Executions => HeadColumn::number(t!("Executions")),
		Col::AvgDuration => HeadColumn::number(t!("Avg duration (ms)")),
		Col::AvgCpu => HeadColumn::number(t!("Avg CPU (ms)")),
		Col::AvgReads => HeadColumn::number(t!("Avg reads (pages)")),
		Col::Plans => HeadColumn::number(t!("Plans")),
		Col::Forced => HeadColumn::text(t!("Forced")),
		Col::LastRun => HeadColumn::text(t!("Last run")),
		Col::Object => HeadColumn::text(t!("Object")),
		Col::Text => HeadColumn::plain(t!("Text")),
	}
}

fn sort_key(q: &StoredQuery, col: Col) -> SortKey {
	let regression = q.regression.as_ref();
	match col {
		Col::Id => SortKey::wide(q.query_id),
		Col::Total | Col::Wait => SortKey::Number(q.total),
		Col::Recent => SortKey::optional(regression.map(|r| r.recent)),
		Col::History => SortKey::optional(regression.map(|r| r.history)),
		Col::Worse => SortKey::optional(regression.and_then(Regression::ratio)),
		Col::Extra => SortKey::optional(regression.map(Regression::extra)),
		Col::Executions => SortKey::wide(q.executions),
		Col::AvgDuration => SortKey::Number(q.avg_duration_ms),
		Col::AvgCpu => SortKey::Number(q.avg_cpu_ms),
		Col::AvgReads => SortKey::Number(q.avg_reads),
		Col::Plans => SortKey::wide(q.plans),
		Col::Forced => q.forced_plan.map_or(SortKey::Missing, SortKey::wide),
		Col::LastRun => SortKey::text(&q.last_execution),
		Col::Object => SortKey::text(q.object.as_deref().unwrap_or_default()),
		Col::Text => SortKey::text(&q.text),
	}
}

fn cell(q: &StoredQuery, col: Col) -> AnyView {
	let regression = q.regression.as_ref();
	let num = |text: Option<String>| view! { <td class="num">{text}</td> }.into_any();
	match col {
		Col::Id => num(Some(q.query_id.to_string())),
		Col::Total | Col::Wait => num(Some(number(q.total))),
		Col::Recent => num(regression.map(|r| number(r.recent))),
		Col::History => num(regression.map(|r| number(r.history))),
		Col::Extra => num(regression.map(|r| number(r.extra()))),
		Col::Worse => {
			let worse = regression
				.and_then(Regression::ratio)
				.map_or_else(|| "—".to_owned(), |x| format!("{x:.1}×"));
			view! {
				<td class="num">
					<bdi>{worse}</bdi>
				</td>
			}
			.into_any()
		}
		Col::Executions => num(Some(q.executions.to_string())),
		Col::AvgDuration => num(Some(number(q.avg_duration_ms))),
		Col::AvgCpu => num(Some(number(q.avg_cpu_ms))),
		Col::AvgReads => num(Some(number(q.avg_reads))),
		Col::Plans => num(Some(q.plans.to_string())),
		Col::Forced => num(q.forced_plan.map(|p| p.to_string())),
		Col::LastRun => view! {
			<td>
				<bdi>{q.last_execution.clone()}</bdi>
			</td>
		}
		.into_any(),
		Col::Object => view! {
			<td>
				<bdi>{q.object.clone()}</bdi>
			</td>
		}
		.into_any(),
		Col::Text => view! {
			<td class="message" title=q.text.clone()>
				<bdi>{clip(&q.text, 80)}</bdi>
			</td>
		}
		.into_any(),
	}
}

/// A cell as saved: numbers as numbers, the whole text.
fn export_value(q: &StoredQuery, col: Col) -> Value {
	let regression = q.regression.as_ref();
	let float = |v: Option<f64>| v.map_or_else(|| text(""), Value::Float);
	match col {
		Col::Id => Value::Int(q.query_id),
		Col::Total | Col::Wait => Value::Float(q.total),
		Col::Recent => float(regression.map(|r| r.recent)),
		Col::History => float(regression.map(|r| r.history)),
		Col::Worse => float(regression.and_then(Regression::ratio)),
		Col::Extra => float(regression.map(Regression::extra)),
		Col::Executions => Value::Int(q.executions),
		Col::AvgDuration => Value::Float(q.avg_duration_ms),
		Col::AvgCpu => Value::Float(q.avg_cpu_ms),
		Col::AvgReads => Value::Float(q.avg_reads),
		Col::Plans => Value::Int(q.plans),
		Col::Forced => q.forced_plan.map_or_else(|| text(""), Value::Int),
		Col::LastRun => text(q.last_execution.clone()),
		Col::Object => maybe(q.object.clone()),
		Col::Text => text(q.text.clone()),
	}
}

const fn report_code(report: Report) -> &'static str {
	match report {
		Report::Top => "top",
		Report::Regressed => "regressed",
		Report::Forced => "forced",
		Report::Tracked { .. } => "tracked",
		Report::Waits { .. } => "waits",
	}
}

/// A wait category's name in the interface language (Query Store's English one when it is new).
fn category_name(w: &WaitCategory) -> String {
	let known = match w.name.as_str() {
		"Unknown" => t!("Unknown"),
		"CPU" => t!("CPU"),
		"Worker Thread" => t!("Worker thread"),
		"Lock" => t!("Lock"),
		"Latch" => t!("Latch"),
		"Buffer Latch" => t!("Buffer latch"),
		"Buffer IO" => t!("Buffer I/O"),
		"Compilation" => t!("Compilation"),
		"SQL CLR" => t!("SQL CLR"),
		"Mirroring" => t!("Mirroring"),
		"Transaction" => t!("Transaction"),
		"Idle" => t!("Idle"),
		"Preemptive" => t!("Preemptive"),
		"Service Broker" => t!("Service Broker"),
		"Tran Log IO" => t!("Transaction log I/O"),
		"Network IO" => t!("Network I/O"),
		"Parallelism" => t!("Parallelism"),
		"Memory" => t!("Memory"),
		"User Wait" => t!("User wait"),
		"Tracing" => t!("Tracing"),
		"Full Text Search" => t!("Full-text search"),
		"Other Disk IO" => t!("Other disk I/O"),
		"Replication" => t!("Replication"),
		"Log Rate Governor" => t!("Log rate governor"),
		other => return other.to_owned(),
	};
	known.to_owned()
}

/// The reports to choose from, with the value their option carries.
const REPORTS: [(&str, &str); 5] = [
	("top", n!("Top resource consumers")),
	("regressed", n!("Regressed queries")),
	("forced", n!("Queries with forced plans")),
	("tracked", n!("Tracked query")),
	("waits", n!("Query wait statistics")),
];

/// What choosing a wait category touches.
#[derive(Clone, Copy)]
struct WaitPick {
	wait_category: RwSignal<Option<i16>>,
	selected: RwSignal<Option<StoredQuery>>,
	keep_selection: StoredValue<bool>,
	message: RwSignal<Option<String>>,
	/// The chosen row takes the focus back once the list is drawn again with the category's queries.
	refocus: StoredValue<bool>,
}

/// A category's name by its id, from the last list (for the queries' caption).
fn named(list: Option<&Vec<WaitCategory>>, category: i16) -> String {
	list
		.and_then(|l| l.iter().find(|w| w.category == category))
		.map_or_else(|| category.to_string(), category_name)
}

/// The wait categories of a wait report, most first; choosing one lists the queries that waited on it most.
fn wait_categories(list: Option<Vec<WaitCategory>>, p: WaitPick) -> AnyView {
	use wasm_bindgen::JsCast;
	let Some(list) = list else {
		return view! { <p class="empty">{t!("Query Store keeps wait statistics from SQL Server 2017 on.")}</p> }
			.into_any();
	};
	if list.is_empty() {
		return view! { <p class="empty">{t!("Nothing waited in this window.")}</p> }.into_any();
	}
	let all = list.iter().map(|w| w.total_ms).sum::<f64>().max(0.001);
	let table = NodeRef::<leptos::html::Table>::new();
	if p.refocus.get_value() {
		p.refocus.set_value(false);
		request_animation_frame(move || {
			if let Some(row) = table
				.try_get_untracked()
				.flatten()
				.and_then(|t| t.query_selector("tr[aria-current]").ok().flatten())
				.and_then(|r| r.dyn_into::<web_sys::HtmlElement>().ok())
			{
				let _ = row.focus();
			}
		});
	}
	// The list on show stays while the category's queries load.
	let pick = move |c: i16, name: &str| {
		if p.wait_category.get_untracked() != Some(c) {
			p.selected.set(None);
			p.keep_selection.set_value(true);
			p.refocus.set_value(true);
			p.message.set(Some(t!(
				"Reading the queries that waited on {category}…",
				category = name
			)));
			p.wait_category.set(Some(c));
		}
	};
	view! {
		<div class="table-scroll">
			<table class="details-table" aria-label=t!("Wait categories") node_ref=table>
				<thead>
					<tr>
						<th>{t!("Category")}</th>
						<th class="num">{t!("Wait (ms)")}</th>
						<th class="num">{t!("Share")}</th>
						<th class="num">{t!("Queries")}</th>
					</tr>
				</thead>
				<tbody>
					{list
						.into_iter()
						.map(|w| {
							let c = w.category;
							let share = w.total_ms / all * 100.0;
							let name = category_name(&w);
							let chosen = move || p.wait_category.get() == Some(c);
							let (click, key) = (name.clone(), name.clone());
							view! {
								<tr
									class=move || if chosen() { "selected" } else { "" }
									aria-current=move || chosen().then_some("true")
									tabindex="0"
									on:click=move |_| pick(c, &click)
									on:keydown=move |ev| {
										if ev.key() == "Enter" || ev.key() == " " {
											ev.prevent_default();
											pick(c, &key);
										}
									}
								>
									<td>
										<bdi>{name}</bdi>
									</td>
									<td class="num">{number(w.total_ms)}</td>
									<td class="num">
										<span class="share">
											<span class="share-bar" aria-hidden="true">
												<span style:inline-size=format!("{share:.1}%") />
											</span>
											<bdi>{format!("{share:.1}%")}</bdi>
										</span>
									</td>
									<td class="num">{w.queries}</td>
								</tr>
							}
						})
						.collect_view()}
				</tbody>
			</table>
		</div>
	}
	.into_any()
}

#[component]
pub(crate) fn QueryStoreView(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = ssmw_ui_kit::use_confirm();
	let server =
		StoredValue::new(open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone())));
	let database = StoredValue::new(database);
	let metric = RwSignal::new(Metric::Duration);
	let hours = RwSignal::new(24_u32);
	// The report chosen, and for a tracked query the id typed (none yet: nothing to read).
	let choice = RwSignal::new("top");
	let tracked_id = RwSignal::new(None::<i64>);
	let id_text = RwSignal::new(String::new());
	// The wait category whose queries are listed (none yet: only the categories).
	let wait_category = RwSignal::new(None::<i16>);
	let report = Memo::new(move |_| match choice.get() {
		"regressed" => Some(Report::Regressed),
		"waits" => Some(Report::Waits {
			category: wait_category.get(),
		}),
		"forced" => Some(Report::Forced),
		"tracked" => tracked_id.get().map(|query_id| Report::Tracked { query_id }),
		_ => Some(Report::Top),
	});
	let refresh = RwSignal::new(0_u32);
	// The last reply, with the report and metric it answers (its columns and unit follow them, not the toolbar).
	let top = RwSignal::new(None::<(Report, Metric, Result<TopQueries, String>)>);
	// Each read bumps it: a reply to an older one is dropped.
	let generation = StoredValue::new(0_u64);
	// The next read keeps the chosen query and its plans (after forcing, or tracking the query shown).
	let keep_selection = StoredValue::new(false);
	let bad_id = RwSignal::new(false);
	let report_select = NodeRef::<leptos::html::Select>::new();
	let id_input = NodeRef::<leptos::html::Input>::new();
	let selected = RwSignal::new(None::<StoredQuery>);
	let top_sort = RwSignal::new(None::<Sort>);
	let plans = RwSignal::new(None::<Result<Vec<StoredPlan>, String>>);
	let shown_plan = RwSignal::new(None::<i64>);
	let plan_sort = RwSignal::new(None::<Sort>);
	// Another of the query's plans to compare the shown one with (SSMS's Compare Plans).
	let compare_with = RwSignal::new(None::<i64>);
	// Choosing the plan it is compared with shows that plan alone.
	Effect::new(move |_| {
		let shown = shown_plan.get();
		if shown.is_some() && compare_with.get_untracked() == shown {
			compare_with.set(None);
		}
	});
	let message = RwSignal::new(None::<String>);
	// A read is under way (the list on show is the last one).
	let loading = RwSignal::new(false);
	// A wait report's categories, kept while a category's queries load (or fail to).
	let last_waits = StoredValue::new(None::<Option<Vec<WaitCategory>>>);
	let wait_pick = WaitPick {
		wait_category,
		selected,
		keep_selection,
		message,
		refocus: StoredValue::new(false),
	};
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

	let load_plans = move |query_id: i64| {
		plans.set(None);
		spawn_local(async move {
			let call = DiagnosticsCall::QueryPlans {
				connection,
				database: database.get_value(),
				query_id,
				hours: hours.get_untracked(),
			};
			let result = match api.call(call).await {
				Ok(Reply::QueryPlans(list)) => Ok(list),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let first = result
				.as_ref()
				.ok()
				.and_then(|l| l.iter().find(|p| p.plan.is_some()).map(|p| p.plan_id));
			let _ = shown_plan.try_set(first);
			let _ = compare_with.try_set(None);
			let _ = plans.try_set(Some(result));
		});
	};
	Effect::new(move |_| {
		refresh.track();
		let (metric, hours, report) = (metric.get(), hours.get(), report.get());
		let keep = keep_selection.get_value();
		keep_selection.set_value(false);
		generation.update_value(|g| *g += 1);
		let mine = generation.get_value();
		if !keep {
			top.set(None);
			selected.set(None);
			last_waits.set_value(None);
		}
		let Some(report) = report else {
			top.set(None);
			loading.set(false);
			return;
		};
		loading.set(true);
		spawn_local(async move {
			let call = DiagnosticsCall::TopQueries {
				connection,
				database: database.get_value(),
				report,
				metric,
				hours,
			};
			let result = match api.call(call).await {
				Ok(Reply::TopQueries(t)) => Ok(t),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if generation.try_get_value() != Some(mine) {
				return;
			}
			let _ = loading.try_set(false);
			if let (Ok(t), Report::Waits { .. }) = (&result, report) {
				last_waits.set_value(Some(t.waits.clone()));
			}
			// A tracked query shows its plans at once (unless they are showing already).
			let only = match (&result, report) {
				(Ok(t), Report::Tracked { .. }) if t.queries.len() == 1 && !keep => t.queries.first().cloned(),
				_ => None,
			};
			let _ = top.try_set(Some((report, metric, result)));
			if let Some(q) = only {
				let id = q.query_id;
				let _ = selected.try_set(Some(q));
				load_plans(id);
			}
		});
	});
	let force = move |query_id: i64, plan_id: i64, on: bool| {
		let what = t!(
			"{0} plan {plan_id} for query {query_id} in {1}?",
			0 = if on { t!("Force") } else { t!("Unforce") },
			plan_id = plan_id,
			query_id = query_id,
			1 = database.get_value()
		);
		let action = if on { t!("Force plan") } else { t!("Unforce plan") };
		crate::workspace::confirm_change(confirm, open, connection, &what, action, false, move || {
			spawn_local(async move {
				let call = DiagnosticsCall::ForcePlan {
					connection,
					database: database.get_value(),
					query_id,
					plan_id,
					force: on,
				};
				let text = match api.call(call).await {
					Ok(_) if on => t!(
						"Plan {plan_id} is forced for query {query_id}.",
						plan_id = plan_id,
						query_id = query_id
					),
					Ok(_) => t!("Plan {plan_id} is no longer forced.", plan_id = plan_id),
					Err(e) => e.message,
				};
				let _ = message.try_set(Some(text));
				load_plans(query_id);
				// The list's Forced column (and the forced-plans report) change too.
				keep_selection.set_value(true);
				let _ = refresh.try_update(|n| *n += 1);
			});
		});
	};
	let open_text = move |text: String| {
		if let Some(server) = server.get_value() {
			docs.open_query(connection, server, Some(database.get_value()), Some(text));
		}
	};
	let open_script = Callback::new(open_text);
	let enable_script = move || {
		let Ok(db) = ssmw_tsql::quote_ident(&database.get_value()) else {
			return;
		};
		open_text(format!(
			"ALTER DATABASE {db} SET QUERY_STORE = ON (OPERATION_MODE = READ_WRITE, QUERY_CAPTURE_MODE = AUTO);\nGO\n"
		));
	};
	let capture_script = move || {
		let Ok(db) = ssmw_tsql::quote_ident(&database.get_value()) else {
			return;
		};
		open_text(format!(
			"ALTER DATABASE {db} SET QUERY_STORE (WAIT_STATS_CAPTURE_MODE = ON);\nGO\n"
		));
	};

	view! {
		<div class="page-form activity-monitor" role="region" aria-label=t!("Query Store")>
			<header class="page-head">
				<h2>{move || t!("Query Store · {0}", 0 = database.get_value())}</h2>
				<p class="hint">
					{move || match choice.get() {
						"regressed" => {
							t!(
								"Queries whose average in the window is worse than in the {days} days before it, ranked by the extra time (or reads) the slowdown added. Times are UTC.",
									days = Report::history_hours(hours.get()) / 24
							)
						}
						"forced" => t!("Queries with a forced plan, run in the window or not. Times are UTC.").to_owned(),
						"tracked" => t!("One query, by its id: its statistics and plans. Times are UTC.").to_owned(),
						"waits" => {
							t!(
								"What queries waited on in the window, by category: choose one to see the queries that waited on it most. Times are UTC."
							)
								.to_owned()
						}
						_ => t!("The queries with the highest totals in the window. Times are UTC.").to_owned(),
					}}
				</p>
			</header>
			<div class="toolbar">
				<label>
					{t!("Report")} " "
					<select
						node_ref=report_select
						on:change=move |ev| {
							let value = event_target_value(&ev);
							top_sort.set(None);
							bad_id.set(false);
							if value == "tracked" {
								id_text.set(tracked_id.get_untracked().map(|id| id.to_string()).unwrap_or_default());
								if tracked_id.get_untracked().is_none() {
									request_animation_frame(move || {
										if let Some(input) = id_input.try_get_untracked().flatten() {
											let _ = input.focus();
										}
									});
								}
							}
							if value != "waits" {
								wait_category.set(None);
							}
							choice.set(REPORTS.iter().find(|(code, _)| *code == value).map_or("top", |(code, _)| code));
						}
					>
						{REPORTS
							.iter()
							.map(|&(code, label)| {
								view! {
									<option value=code prop:selected=move || choice.get() == code>
										{tr(label)}
									</option>
								}
							})
							.collect_view()}
					</select>
				</label>
				<Show when=move || choice.get() == "tracked">
					<form
						class="inline"
						on:submit=move |ev| {
							ev.prevent_default();
							match id_text.get_untracked().trim().parse::<i64>() {
								Ok(id) if id > 0 => {
									bad_id.set(false);
									tracked_id.set(Some(id));
									refresh.update(|n| *n += 1);
								}
								_ => {
									bad_id.set(true);
									message.set(Some(t!("That is not a query id: Query Store numbers them 1, 2, 3…").to_owned()));
								}
							}
						}
					>
						<input
							node_ref=id_input
							type="text"
							inputmode="numeric"
							autocomplete="off"
							size="8"
							aria-invalid=move || bad_id.get().then_some("true")
							aria-label=t!("Query id")
							placeholder=t!("Query id")
							prop:value=move || id_text.get()
							on:input=move |ev| id_text.set(event_target_value(&ev))
						/>
						<button type="submit">{t!("Track")}</button>
					</form>
				</Show>
				// Waits are in ms whatever the metric.
				<Show when=move || choice.get() != "waits">
					<label>
						{t!("By")} " "
						<select on:change=move |ev| {
							metric
								.set(
									match event_target_value(&ev).as_str() {
										"cpu" => Metric::Cpu,
										"reads" => Metric::Reads,
										_ => Metric::Duration,
									},
								);
						}>
							<option value="duration" prop:selected=move || metric.get() == Metric::Duration>
								{t!("Duration")}
							</option>
							<option value="cpu" prop:selected=move || metric.get() == Metric::Cpu>
								{t!("CPU time")}
							</option>
							<option value="reads" prop:selected=move || metric.get() == Metric::Reads>
								{t!("Logical reads")}
							</option>
						</select>
					</label>
				</Show>
				<label>
					{t!("Over the")} " "
					<select on:change=move |ev| {
						wait_category.set(None);
						hours.set(event_target_value(&ev).parse().unwrap_or(24));
					}>
						{WINDOWS
							.iter()
							.map(|&(h, label)| {
								view! {
									<option value=h.to_string() selected=h == 24>
										{tr(label)}
									</option>
								}
							})
							.collect_view()}
					</select>
				</label>
				<button on:click=move |_| refresh.update(|n| *n += 1)>{icon("refresh-cw")} {t!("Refresh")}</button>
			</div>
			// Always present, so screen readers announce what is put into it; it clears itself.
			<p class="hint status-line" role="status">
				{move || message.get()}
			</p>
			{move || match top.get() {
				None if report.get().is_none() => {
					view! { <p class="empty">{t!("Type a query id from another report or from a plan, then Track.")}</p> }
						.into_any()
				}
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some((shown_report, _, Err(e))) => {
					let waits = matches!(shown_report, Report::Waits { .. })
						.then(|| last_waits.get_value())
						.flatten()
						.map(|list| wait_categories(list, wait_pick));
					// A category's queries that failed to load keep the categories on show.
					view! {
						{waits}
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some((shown_report, shown_metric, Ok(t))) => {
					let state = t.state.clone();
					let off = state.state == "OFF" || state.state.is_empty();
					let storage = t!(
						"Query Store is {0} · {1} of {2} MB used", 0 = if state.state.is_empty() { "OFF" } else { state.state.as_str() }, 1 = state.current_storage_mb, 2 = state.max_storage_mb
					);
					let unit = unit(shown_metric);
					let cols = columns(shown_report);
					let heads: Vec<HeadColumn> = cols.iter().map(|&c| head(c, unit)).collect();
					let mut queries = t.queries;
					sort_rows(&mut queries, top_sort.get(), |q, i| sort_key(q, cols.get(i).copied().unwrap_or(Col::Id)));
					let category = match shown_report {
						Report::Waits { category: Some(c) } => Some(named(t.waits.as_ref(), c)),
						_ => None,
					};
					let empty = match shown_report {
						Report::Regressed => t!("No query got slower than before.").to_owned(),
						Report::Forced => t!("No query has a forced plan.").to_owned(),
						Report::Tracked { .. } => t!("Query Store has no query with that id.").to_owned(),
						Report::Top => t!("No queries ran in this window.").to_owned(),
						Report::Waits { .. } => {
							t!(
								"No query waited on {category} in this window.",
									category = category.clone().unwrap_or_default()
							)
						}
					};
					let waits = matches!(shown_report, Report::Waits { .. }).then(|| wait_categories(t.waits.clone(), wait_pick));
					let not_capturing = (matches!(shown_report, Report::Waits { .. }) && !off && t.waits.is_some()
						&& !t.capturing_waits)
						.then(|| {
							// The category whose queries are listed, by name.
							// Capture turned off: the list is only what was captured before.
							view! {
								<p class="hint">
									{t!(
										"Query Store isn't capturing wait statistics in this database: the list holds what it captured before."
									)} " " <button class="link-button" on:click=move |_| capture_script()>
										{t!("Script capturing them")}
									</button>
								</p>
							}
						});
					let name = category
						.as_ref()
						.map_or_else(
							|| tr(REPORTS.iter().find(|(code, _)| *code == report_code(shown_report)).map_or("", |r| r.1)).to_owned(),
							|c| t!("Queries that waited on {category}", category = c),
						);
					let shown = StoredValue::new((
						heads.iter().map(|h| h.label).collect::<Vec<_>>(),
						cols.clone(),
						queries.clone(),
					));
					let save = Callback::new(move |()| {
						shown
							.with_value(|(labels, cols, queries)| {
								let mut table = Table::new(labels);
								table.rows = queries.iter().map(|q| cols.iter().map(|&c| export_value(q, c)).collect()).collect();
								table
							})
					});
					let file = Signal::stored(
						match shown_report {
							Report::Tracked { query_id } => {
								format!("{} - {}", database.get_value(), t!("Query {query_id}", query_id = query_id))
							}
							_ => format!("{} - {}", database.get_value(), name),
						},
					);
					let caption = category
						.as_ref()
						.filter(|_| !queries.is_empty())
						.map(|c| {
							view! { <p class="hint">{t!("The 25 queries that waited most on {category}.", category = c)}</p> }
						});
					view! {
						<p class="hint">
							{storage}
							{off
								.then(|| {
									view! {
										" — "
										<button class="link-button" on:click=move |_| enable_script()>
											{t!("Script turning it on")}
										</button>
									}
								})}
						</p>
						{not_capturing}
						{waits}
						{caption}
						{if matches!(shown_report, Report::Waits { category: None }) {
							().into_any()
						} else if queries.is_empty() {
							view! { <p class="empty">{empty}</p> }.into_any()
						} else {
							view! {
								<div class="section-head end">
									<ExportTable name=file rows=save />
								</div>
								<div class="table-scroll" aria-busy=move || loading.get().then_some("true")>
									<table class="details-table" aria-label=name>
										<thead>
											<SortHead columns=heads sort=top_sort />
										</thead>
										<tbody>
											{queries
												.into_iter()
												.map(|q| {
													let id = q.query_id;
													let pick = q.clone();
													view! {
														<tr
															class=move || {
																if selected.with(|s| s.as_ref().is_some_and(|s| s.query_id == id)) {
																	"selected"
																} else {
																	""
																}
															}
															aria-current=move || {
																selected.with(|s| s.as_ref().is_some_and(|s| s.query_id == id)).then_some("true")
															}
															tabindex="0"
															on:click={
																let pick = pick.clone();
																move |_| {
																	selected.set(Some(pick.clone()));
																	load_plans(id);
																}
															}
															on:keydown=move |ev| {
																if ev.key() == "Enter" || ev.key() == " " {
																	ev.prevent_default();
																	selected.set(Some(pick.clone()));
																	load_plans(id);
																}
															}
														>
															{cols.iter().map(|&c| cell(&q, c)).collect_view()}
														</tr>
													}
												})
												.collect_view()}
										</tbody>
									</table>
								</div>
							}
								.into_any()
						}}
					}
						.into_any()
				}
			}}
			{move || {
				let q = selected.get()?;
				let (query_id, text) = (q.query_id, q.text.clone());
				Some(
					view! {
						<fieldset class="card">
							<legend>{t!("Query {query_id} — plans", query_id = query_id)}</legend>
							<div class="toolbar">
								<span class="hint grow">{q.object.clone().unwrap_or_else(|| t!("Ad hoc").to_owned())}</span>
								<button class="ghost" on:click=move |_| open_text(text.clone())>
									{t!("Open in query window")}
								</button>
								<Show when=move || choice.get() != "tracked">
									<button
										class="ghost"
										title=t!("Only this query, whatever its rank")
										on:click=move |_| {
											keep_selection.set_value(true);
											bad_id.set(false);
											id_text.set(query_id.to_string());
											tracked_id.set(Some(query_id));
											top_sort.set(None);
											choice.set("tracked");
											message.set(Some(t!("Tracking query {query_id}.", query_id = query_id)));
											request_animation_frame(move || {
												if let Some(select) = report_select.try_get_untracked().flatten() {
													let _ = select.focus();
												}
											});
										}
									>
										{t!("Track this query")}
									</button>
								</Show>
							</div>
							{move || match plans.get() {
								None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
								Some(Err(e)) => {
									view! {
										<p class="auth-error" role="alert">
											{e}
										</p>
									}
										.into_any()
								}
								Some(Ok(list)) => {
									let for_select = list.clone();
									let for_plans = list.clone();
									view! {
										<table class="details-table" aria-label=t!("Plans")>
											<thead>
												<SortHead columns=PLAN_COLUMNS.to_vec() sort=plan_sort />
											</thead>
											<tbody>
												{move || {
													let mut list = list.clone();
													sort_rows(&mut list, plan_sort.get(), plan_sort_key);
													list
														.into_iter()
														.map(|p| {
															let plan_id = p.plan_id;
															let forced = p.forced;
															let failure = p
																.last_force_failure
																.clone()
																.filter(|f| !f.is_empty() && f != "NONE")
																.map(|f| t!(" (forcing failed {0}×: {f})", 0 = p.force_failures, f = f));
															view! {
																<tr
																	class=move || if shown_plan.get() == Some(plan_id) { "selected" } else { "" }
																	aria-current=move || (shown_plan.get() == Some(plan_id)).then_some("true")
																	tabindex="0"
																	on:click=move |_| shown_plan.set(Some(plan_id))
																	on:keydown=move |ev| {
																		if ev.key() == "Enter" || ev.key() == " " {
																			ev.prevent_default();
																			shown_plan.set(Some(plan_id));
																		}
																	}
																>
																	<td class="num">{plan_id}</td>
																	<td class="num">{p.executions}</td>
																	<td class="num">{number(p.avg_duration_ms)}</td>
																	<td class="num">{number(p.avg_cpu_ms)}</td>
																	<td class="num">{number(p.avg_reads)}</td>
																	<td>{p.last_execution.clone()}</td>
																	<td>{if forced { t!("Yes") } else { "" }}{failure}</td>
																	<td>
																		<button
																			class="ghost"
																			aria-label=t!(
																				"{0} plan {plan_id}", 0 = if forced { t!("Unforce") } else { t!("Force") }, plan_id = plan_id
																			)
																			on:click=move |ev| {
																				ev.stop_propagation();
																				force(query_id, plan_id, !forced);
																			}
																		>
																			{if forced { t!("Unforce plan") } else { t!("Force plan") }}
																		</button>
																		<button
																			class="ghost"
																			aria-label=t!("Script plan {plan_id}", plan_id = plan_id)
																			on:click=move |ev| {
																				ev.stop_propagation();
																				let call = if forced {
																					"sp_query_store_unforce_plan"
																				} else {
																					"sp_query_store_force_plan"
																				};
																				crate::workspace::open_script(
																					open,
																					docs,
																					connection,
																					Some(database.get_value()),
																					format!("EXEC sys.{call} @query_id = {query_id}, @plan_id = {plan_id};\n"),
																				);
																			}
																		>
																			{t!("Script")}
																		</button>
																	</td>
																</tr>
															}
														})
														.collect_view()
												}}
											</tbody>
										</table>
										{move || {
											let shown_id = shown_plan.get();
											let has_shown = for_select.iter().any(|p| Some(p.plan_id) == shown_id && p.plan.is_some());
											let others: Vec<i64> = for_select
												.iter()
												.filter(|p| p.plan.is_some() && Some(p.plan_id) != shown_id)
												.map(|p| p.plan_id)
												.collect();
											(has_shown && !others.is_empty())
												.then(|| {
													view! {
														<div class="toolbar">
															<label>
																{t!("Compare with")} " "
																<select on:change=move |ev| compare_with.set(event_target_value(&ev).parse().ok())>
																	<option value="" prop:selected=move || compare_with.get().is_none()>
																		{t!("No other plan")}
																	</option>
																	{others
																		.into_iter()
																		.map(|id| {
																			view! {
																				<option
																					value=id.to_string()
																					prop:selected=move || compare_with.get() == Some(id)
																				>
																					{t!("Plan {plan_id}", plan_id = id)}
																				</option>
																			}
																		})
																		.collect_view()}
																</select>
															</label>
														</div>
													}
												})
										}}
										{move || {
											let shown_id = shown_plan.get();
											let shown = for_plans.iter().find(|p| Some(p.plan_id) == shown_id).and_then(|p| p.plan.clone());
											let other = compare_with
												.get()
												.filter(|id| Some(*id) != shown_id)
												.and_then(|id| for_plans.iter().find(|p| p.plan_id == id))
												.and_then(|p| p.plan.clone().map(|plan| (p.plan_id, plan)));
											match (shown, other) {
												(Some(plan), Some((other_id, other))) => {
													view! {
														<PlanCompare
															left=plan
															right=other
															left_name=t!("Plan {plan_id}", plan_id = shown_id.unwrap_or_default())
															right_name=t!("Plan {plan_id}", plan_id = other_id)
															on_script=open_script
														/>
													}
														.into_any()
												}
												(Some(plan), None) => {
													view! { <PlanView plans=Signal::derive(move || vec![plan.clone()]) on_script=open_script /> }
														.into_any()
												}
												_ => ().into_any(),
											}
										}}
									}
										.into_any()
								}
							}}
						</fieldset>
					},
				)
			}}
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_report_saves_a_value_per_column() {
		let q = StoredQuery {
			query_id: 7,
			object: None,
			text: "SELECT 1".into(),
			plans: 1,
			executions: 2,
			total: 3.0,
			avg_duration_ms: 1.5,
			avg_cpu_ms: 1.0,
			avg_reads: 2.0,
			last_execution: String::new(),
			forced_plan: None,
			regression: None,
		};
		for report in [
			Report::Top,
			Report::Regressed,
			Report::Forced,
			Report::Tracked { query_id: 7 },
			Report::Waits { category: Some(1) },
		] {
			let cols = columns(report);
			let row: Vec<Value> = cols.iter().map(|&c| export_value(&q, c)).collect();
			let heads: Vec<HeadColumn> = cols.iter().map(|&c| head(c, "ms")).collect();
			assert_eq!(row.len(), heads.len());
			assert_eq!(row[0], Value::Int(7));
		}
	}

	#[test]
	fn formatting() {
		assert_eq!(number(1234.5), "1234");
		assert_eq!(number(1.234), "1.23");
		assert_eq!(clip("SELECT  *\n  FROM t", 80), "SELECT * FROM t");
		assert_eq!(clip("abcdef", 3), "abc…");
	}
}
