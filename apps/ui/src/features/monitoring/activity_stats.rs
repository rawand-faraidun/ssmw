//! Activity Monitor's server counters, fetched with each refresh: two snapshots in a row give per-second rates, like
//! SSMS. Drawn as graphs of the recent past, the top waits and the most expensive queries; the whole lists are tabs.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::activity::{ExpensiveQuery, FileRate, Rates, ServerStats};
use ssmw_protocol::{ConnectionId, DiagnosticsCall, Reply};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, sort_rows};

use crate::connection::use_link;

/// Samples kept for the graphs.
const HISTORY: usize = 48;
/// The expensive-queries scan reads the whole plan cache, so it runs with one refresh in this many.
const EXPENSIVE_EVERY: u32 = 12;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sample {
	at_ms: i64,
	cpu: f64,
	waiting: f64,
	io_mb: f64,
	batches: f64,
	/// Someone was blocked.
	blocked: bool,
}

/// What the graphs and lists read.
#[derive(Clone, Copy)]
pub(crate) struct ServerCounters {
	latest: RwSignal<Option<Result<ServerStats, String>>>,
	/// The last refresh failed; what is shown is older.
	failure: RwSignal<Option<String>>,
	rates: RwSignal<Option<Rates>>,
	samples: RwSignal<Vec<Sample>>,
}

impl ServerCounters {
	/// `refreshed` ticks whenever the sessions were read; `blocked`: someone waits for someone.
	pub(crate) fn watch(connection: ConnectionId, refreshed: RwSignal<u32>, blocked: Signal<bool>) -> Self {
		let api = use_link();
		let it = Self {
			latest: RwSignal::new(None),
			failure: RwSignal::new(None),
			rates: RwSignal::new(None),
			samples: RwSignal::new(Vec::new()),
		};
		// A refresh still in flight skips the next tick.
		let in_flight = StoredValue::new(false);
		let asked = StoredValue::new(0_u32);
		Effect::new(move |_| {
			refreshed.track();
			if in_flight.get_value() {
				return;
			}
			in_flight.set_value(true);
			let expensive = asked.get_value().is_multiple_of(EXPENSIVE_EVERY);
			asked.update_value(|n| *n += 1);
			spawn_local(async move {
				let reply = api.call(DiagnosticsCall::ServerStats { connection, expensive }).await;
				in_flight.set_value(false);
				let result = match reply {
					Ok(Reply::ServerStats(now)) => Ok(now),
					Ok(_) => Err(t!("unexpected reply").to_owned()),
					Err(e) => Err(e.message),
				};
				it.take(result, expensive, blocked.try_get_untracked().unwrap_or_default());
			});
		});
		it
	}

	fn take(self, result: Result<ServerStats, String>, expensive: bool, blocked: bool) {
		let before = self
			.latest
			.try_with_untracked(|l| l.as_ref().and_then(|r| r.as_ref().ok()).cloned())
			.flatten();
		match result {
			Ok(mut now) => {
				if let Some(r) = before.as_ref().and_then(|b| now.rates_since(b)) {
					#[allow(clippy::cast_precision_loss, reason = "small counts")]
					let sample = Sample {
						at_ms: now.sampled_ms,
						// Unknown CPU is drawn as the last known value, not as 0 %.
						cpu: r
							.cpu_percent
							.unwrap_or_else(|| self.samples.with_untracked(|s| s.last().map_or(0.0, |x| x.cpu))),
						waiting: now.waiting_tasks as f64,
						io_mb: r.database_io_mb,
						batches: r.batch_requests,
						blocked,
					};
					let _ = self.samples.try_update(|s| {
						s.push(sample);
						if s.len() > HISTORY {
							s.remove(0);
						}
					});
					let _ = self.rates.try_set(Some(r));
				}
				if !expensive && let Some(before) = before {
					now.expensive = before.expensive;
				}
				let _ = self.latest.try_set(Some(Ok(now)));
				let _ = self.failure.try_set(None);
			}
			// A failed refresh keeps the last good snapshot (the graphs' baseline) and says so.
			Err(e) if before.is_some() => {
				let _ = self.failure.try_set(Some(e));
			}
			Err(e) => {
				let _ = self.latest.try_set(Some(Err(e)));
			}
		}
	}

	fn visible(self) -> bool {
		self.latest.with(|l| !matches!(l, Some(Ok(s)) if !s.visible))
	}
}

/// The points of a line through the last samples, and the same closed to an area. `top` is the scale's end.
#[allow(clippy::cast_precision_loss, reason = "at most HISTORY points")]
fn graph(values: &[f64], top: f64) -> (String, String) {
	let step = 100.0 / (HISTORY - 1) as f64;
	let start = HISTORY.saturating_sub(values.len());
	let points: Vec<(f64, f64)> = values
		.iter()
		.enumerate()
		.map(|(i, v)| ((start + i) as f64 * step, 100.0 - v.min(top) / top * 100.0))
		.collect();
	let line = points
		.iter()
		.map(|(x, y)| format!("{x:.1},{y:.1}"))
		.collect::<Vec<_>>()
		.join(" ");
	let area = match (points.first(), points.last()) {
		(Some((from, _)), Some((to, _))) => format!("{from:.1},100 {line} {to:.1},100"),
		_ => String::new(),
	};
	(line, area)
}

/// A round number at or above the highest value: 1, 2 or 5 and zeros.
fn scale_top(values: &[f64], least: f64) -> f64 {
	let highest = values.iter().copied().fold(least, f64::max);
	let power = 10_f64.powf(highest.log10().floor());
	[1.0, 2.0, 5.0, 10.0]
		.into_iter()
		.map(|m| m * power)
		.find(|t| *t >= highest)
		.unwrap_or(highest)
}

fn rate(value: f64) -> String {
	if value >= 100.0 || value.fract() == 0.0 {
		format!("{value:.0}")
	} else {
		format!("{value:.1}")
	}
}

/// `4 min ago`.
fn ago(ms: i64) -> String {
	let seconds = (ms / 1000).max(0);
	if seconds < 90 {
		t!("{seconds} s ago", seconds = seconds)
	} else {
		t!("{0} min ago", 0 = (seconds + 30) / 60)
	}
}

/// A number and its recent past; `least` is the smallest scale (a quiet server isn't drawn as a busy one).
#[component]
fn Metric(
	label: &'static str,
	unit: &'static str,
	counters: ServerCounters,
	pick: fn(&Sample) -> f64,
	least: f64,
	#[prop(optional)] fixed: bool,
) -> impl IntoView {
	let samples = counters.samples;
	let values = Memo::new(move |_| samples.with(|s| s.iter().map(pick).collect::<Vec<f64>>()));
	let top = move || values.with(|v| if fixed { least } else { scale_top(v, least) });
	// Where the blocking that is still going on began.
	#[allow(clippy::cast_precision_loss, reason = "at most HISTORY points")]
	let since = move || {
		samples.with(|s| {
			let run = s.iter().rev().take_while(|x| x.blocked).count();
			(run > 0).then(|| 100.0 - (run - 1) as f64 * 100.0 / (HISTORY - 1) as f64)
		})
	};
	view! {
		<div class="metric">
			<div class="metric-head">
				<span>{label}</span>
				<strong>
					{move || values.with(|h| h.last().map_or_else(|| "–".to_owned(), |v| format!("{}{unit}", rate(*v))))}
				</strong>
			</div>
			<div class="metric-graph">
				<span>{move || format!("{}{unit}", rate(top()))}</span>
				<svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
					<polygon points=move || values.with(|h| graph(h, top()).1) />
					<polyline points=move || values.with(|h| graph(h, top()).0) />
				</svg>
				{move || since().map(|x| view! { <i style:inset-inline-start=format!("{x:.1}%") /> })}
			</div>
			<div class="metric-foot">
				<span>
					{move || {
						samples
							.with(|s| match (s.first(), s.last()) {
								(Some(a), Some(b)) if b.at_ms > a.at_ms => ago(b.at_ms - a.at_ms),
								_ => String::new(),
							})
					}}
				</span>
				{move || since().map(|_| view! { <strong>{t!("block starts")}</strong> })}
				<span>{t!("now")}</span>
			</div>
		</div>
	}
}

/// The four graphs on top, or why there are none.
pub(crate) fn overview(counters: ServerCounters) -> impl IntoView {
	let problem = move || {
		counters.failure.get().or_else(|| match counters.latest.get() {
			Some(Err(e)) => Some(e),
			_ => None,
		})
	};
	view! {
		{move || {
			problem()
				.map(|e| {
					view! {
						<p class="auth-error activity-problem" role="alert">
							{e}
						</p>
					}
				})
		}}
		<Show
			when=move || counters.visible()
			fallback=|| {
				view! {
					<p class="activity-problem hint">
						{t!(
							"The server's counters need the VIEW SERVER STATE permission (Azure SQL Database: VIEW DATABASE STATE)."
						)}
					</p>
				}
			}
		>
			<div class="metrics">
				<Metric label=t!("Processor time") unit="%" counters=counters pick=|s| s.cpu least=100.0 fixed=true />
				<Metric label=t!("Waiting tasks") unit="" counters=counters pick=|s| s.waiting least=5.0 />
				<Metric label=t!("Database I/O") unit=t!(" MB/s") counters=counters pick=|s| s.io_mb least=5.0 />
				<Metric label=t!("Batch requests") unit=" /s" counters=counters pick=|s| s.batches least=10.0 />
			</div>
		</Show>
	}
}

/// One line of text for a statement.
pub(crate) fn one_line(text: &str, most: usize) -> String {
	let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
	if line.chars().count() > most {
		format!("{}…", line.chars().take(most).collect::<String>())
	} else {
		line
	}
}

/// Beside the sessions: what the server waits on, and what costs the most.
pub(crate) fn summary(counters: ServerCounters, on_all: Callback<()>) -> impl IntoView {
	let waits = move || {
		let mut waits = counters.rates.with(|r| r.as_ref().map(|r| r.waits.clone()))?;
		waits.retain(|(_, v)| *v > 0.0);
		waits.sort_by(|a, b| b.1.total_cmp(&a.1));
		waits.truncate(6);
		let most = waits.first().map_or(1.0, |w| w.1);
		Some(
			waits
				.into_iter()
				.map(|(category, v)| {
					let lock = category == "Lock";
					view! {
						<div class="wait" class:lock=lock>
							<span>{category}</span>
							<i style=("--share", format!("{:.3}", v / most)) />
							<strong>{rate(v)}</strong>
						</div>
					}
				})
				.collect_view(),
		)
	};
	let queries = move || {
		let list = counters
			.latest
			.with(|l| l.as_ref().and_then(|r| r.as_ref().ok()).map(|s| s.expensive.clone()))
			.unwrap_or_default();
		list
			.into_iter()
			.take(4)
			.map(|q| {
				#[allow(clippy::cast_precision_loss, reason = "a rounded number of seconds")]
				let cpu = format!("{:.1} s", q.cpu_ms as f64 / 1000.0);
				view! {
					<li title=q.text.clone()>
						<code>{one_line(&q.text, 60)}</code>
						<strong>{cpu}</strong>
						<span>{q.database.clone().unwrap_or_default()} ", " {tn!(q.executions, "{n} run", "{n} runs")}</span>
					</li>
				}
			})
			.collect_view()
	};
	view! {
		<h2>{t!("Resource waits, ms per second")}</h2>
		{move || {
			waits()
				.map_or_else(
					|| view! { <p class="hint">{t!("Shown after the second refresh.")}</p> }.into_any(),
					IntoAny::into_any,
				)
		}}
		<h2>{t!("Most expensive queries")}</h2>
		<ul class="costly">{queries}</ul>
		<button class="link-button" on:click=move |_| on_all.run(())>
			{t!("Show them all")}
		</button>
	}
}

const WAIT_COLUMNS: [HeadColumn; 4] = [
	HeadColumn::text(n!("Category")),
	HeadColumn::number(n!("Wait time (ms/s)")),
	HeadColumn::number(n!("Since start (s)")),
	HeadColumn::number(n!("Waits since start")),
];

/// Every wait category since the server started.
pub(crate) fn waits_table(counters: ServerCounters) -> impl IntoView {
	let sort = RwSignal::new(None::<Sort>);
	let rows = move || {
		let waits = match counters.latest.get() {
			Some(Ok(now)) => now.waits,
			_ => Vec::new(),
		};
		let rates = counters.rates.get();
		let mut rows: Vec<_> = waits
			.into_iter()
			.map(|w| {
				let per_second = rates
					.as_ref()
					.and_then(|r| r.waits.iter().find(|(c, _)| *c == w.category))
					.map(|(_, v)| *v);
				(w, per_second)
			})
			.collect();
		sort_rows(&mut rows, sort.get(), |(w, per_second), column| match column {
			0 => SortKey::text(&w.category),
			1 => SortKey::optional(*per_second),
			2 => SortKey::wide(w.wait_ms),
			_ => SortKey::wide(w.waiting_tasks),
		});
		rows
			.into_iter()
			.map(|(w, per_second)| {
				view! {
					<tr>
						<td>{w.category}</td>
						<td class="num">{per_second.map(rate)}</td>
						<td class="num">{w.wait_ms / 1000}</td>
						<td class="num">{w.waiting_tasks}</td>
					</tr>
				}
			})
			.collect_view()
	};
	view! {
		<table class="details-table" aria-label=t!("Resource waits")>
			<thead>
				<SortHead columns=WAIT_COLUMNS.to_vec() sort=sort />
			</thead>
			<tbody>{rows}</tbody>
		</table>
	}
}

const FILE_COLUMNS: [HeadColumn; 7] = [
	HeadColumn::text(n!("Database")),
	HeadColumn::text(n!("File")),
	HeadColumn::text(n!("Type")),
	HeadColumn::number(n!("Read (MB/s)")),
	HeadColumn::number(n!("Written (MB/s)")),
	HeadColumn::number(n!("Read latency (ms)")),
	HeadColumn::number(n!("Write latency (ms)")),
];

fn file_sort_key(file: &FileRate, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&file.database),
		1 => SortKey::text(&file.file),
		2 => SortKey::text(&file.kind),
		3 => SortKey::Number(file.read_mb),
		4 => SortKey::Number(file.write_mb),
		5 => SortKey::optional(file.read_latency_ms),
		_ => SortKey::optional(file.write_latency_ms),
	}
}

/// Reads and writes of every database file.
pub(crate) fn files_table(counters: ServerCounters) -> impl IntoView {
	let sort = RwSignal::new(None::<Sort>);
	let rows = move || {
		let mut files = counters.rates.get().map(|r| r.files).unwrap_or_default();
		sort_rows(&mut files, sort.get(), file_sort_key);
		files
			.into_iter()
			.map(|f| {
				view! {
					<tr>
						<td>{f.database}</td>
						<td>{f.file}</td>
						<td>{if f.kind == "LOG" { t!("Log") } else { t!("Data") }}</td>
						<td class="num">{format!("{:.2}", f.read_mb)}</td>
						<td class="num">{format!("{:.2}", f.write_mb)}</td>
						<td class="num">{f.read_latency_ms.map(|v| format!("{v:.1}"))}</td>
						<td class="num">{f.write_latency_ms.map(|v| format!("{v:.1}"))}</td>
					</tr>
				}
			})
			.collect_view()
	};
	view! {
		<Show
			when=move || counters.rates.with(Option::is_some)
			fallback=|| view! { <p class="empty">{t!("Rates appear after the second refresh.")}</p> }
		>
			<table class="details-table" aria-label=t!("Data file I/O")>
				<thead>
					<SortHead columns=FILE_COLUMNS.to_vec() sort=sort />
				</thead>
				<tbody>{rows}</tbody>
			</table>
		</Show>
	}
}

const QUERY_COLUMNS: [HeadColumn; 9] = [
	HeadColumn::text(n!("Query")),
	HeadColumn::text(n!("Database")),
	HeadColumn::number(n!("Executions")),
	HeadColumn::number(n!("CPU (ms)")),
	HeadColumn::number(n!("Avg CPU (ms)")),
	HeadColumn::number(n!("Avg duration (ms)")),
	HeadColumn::number(n!("Avg reads")),
	HeadColumn::number(n!("Plans")),
	HeadColumn::text(n!("Last run")),
];

/// A total per run.
#[allow(clippy::cast_precision_loss, reason = "averages")]
fn average(query: &ExpensiveQuery, total: i64) -> f64 {
	total as f64 / query.executions.max(1) as f64
}

fn query_sort_key(query: &ExpensiveQuery, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&one_line(&query.text, 90)),
		1 => SortKey::text(query.database.as_deref().unwrap_or_default()),
		2 => SortKey::wide(query.executions),
		3 => SortKey::wide(query.cpu_ms),
		4 => SortKey::Number(average(query, query.cpu_ms)),
		5 => SortKey::Number(average(query, query.duration_ms)),
		6 => SortKey::Number(average(query, query.reads)),
		7 => SortKey::wide(query.plans),
		_ => SortKey::text(&query.last_execution),
	}
}

/// Statements whose plans ran in the last minutes, by CPU.
pub(crate) fn queries_table(counters: ServerCounters, open: Callback<String>) -> impl IntoView {
	let sort = RwSignal::new(None::<Sort>);
	let rows = move || {
		let mut queries = match counters.latest.get() {
			Some(Ok(now)) => now.expensive,
			_ => Vec::new(),
		};
		sort_rows(&mut queries, sort.get(), query_sort_key);
		queries
			.into_iter()
			.map(|q| {
				let avg = |total: i64| format!("{:.1}", average(&q, total));
				let text = q.text.clone();
				view! {
					<tr>
						<td class="message" title=q.text.clone()>
							<button class="link-button mono" on:click=move |_| open.run(text.clone())>
								{one_line(&q.text, 90)}
							</button>
						</td>
						<td>{q.database.clone()}</td>
						<td class="num">{q.executions}</td>
						<td class="num">{q.cpu_ms}</td>
						<td class="num">{avg(q.cpu_ms)}</td>
						<td class="num">{avg(q.duration_ms)}</td>
						<td class="num">{avg(q.reads)}</td>
						<td class="num">{q.plans}</td>
						<td>{q.last_execution.clone()}</td>
					</tr>
				}
			})
			.collect_view()
	};
	view! {
		<table class="details-table" aria-label=t!("Recent expensive queries")>
			<caption class="hint">
				{t!("Statements whose plans ran in the last 10 minutes; totals since the plan was cached. Read once a minute.")}
			</caption>
			<thead>
				<SortHead columns=QUERY_COLUMNS.to_vec() sort=sort />
			</thead>
			<tbody>{rows}</tbody>
		</table>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn graphs_scale_and_end_at_now() {
		let (line, area) = graph(&[0.0, 100.0], 100.0);
		assert_eq!(line.split(' ').count(), 2);
		assert!(line.ends_with("100.0,0.0"), "{line}");
		assert!(area.ends_with("100.0,100"), "{area}");
		assert_eq!(graph(&[], 1.0).1, "");
	}

	#[test]
	fn scales_are_round() {
		assert!((scale_top(&[3.0], 5.0) - 5.0).abs() < 1e-9);
		assert!((scale_top(&[14.2], 5.0) - 20.0).abs() < 1e-9);
		assert!((scale_top(&[412.0], 10.0) - 500.0).abs() < 1e-9);
		assert_eq!(rate(1234.5), "1234");
		assert_eq!(rate(1.25), "1.2");
		assert_eq!(rate(2.0), "2");
		assert_eq!(
			(ago(40_000), ago(236_000)),
			("40 s ago".to_owned(), "4 min ago".to_owned())
		);
	}
}
