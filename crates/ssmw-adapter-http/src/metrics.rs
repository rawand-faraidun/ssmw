//! `/metrics`: numbers for monitoring, in the text format Prometheus reads. They say how much is going on, never who does
//! it, on which server, or what. Off without a token of its own: an API token belongs to a user, monitoring doesn't.

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ssmw_application::Result;
use ssmw_application::connections::Workspace;
use ssmw_application::ports::QuerySink;
use ssmw_application::queries::QueryId;
use ssmw_domain::query::{ExecBatch, ExecSummary, QueryEvent};
use tokio_util::sync::CancellationToken;

use crate::AppState;

pub(crate) const PATH: &str = "/metrics";

/// What happened since the start.
#[derive(Debug)]
pub(crate) struct Metrics {
	begun: Instant,
	running: AtomicU64,
	completed: AtomicU64,
	with_errors: AtomicU64,
	cancelled: AtomicU64,
	failed: AtomicU64,
	script_ms: AtomicU64,
	rows: AtomicU64,
	pub(crate) sign_ins: AtomicU64,
	pub(crate) refused_sign_ins: AtomicU64,
}

impl Default for Metrics {
	fn default() -> Self {
		Self {
			begun: Instant::now(),
			running: AtomicU64::default(),
			completed: AtomicU64::default(),
			with_errors: AtomicU64::default(),
			cancelled: AtomicU64::default(),
			failed: AtomicU64::default(),
			script_ms: AtomicU64::default(),
			rows: AtomicU64::default(),
			sign_ins: AtomicU64::default(),
			refused_sign_ins: AtomicU64::default(),
		}
	}
}

impl Metrics {
	pub(crate) fn signed_in<T, E>(&self, result: &std::result::Result<T, E>) {
		let counter = if result.is_ok() {
			&self.sign_ins
		} else {
			&self.refused_sign_ins
		};
		counter.fetch_add(1, Ordering::Relaxed);
	}

	fn script_ended(&self, result: &Result<ExecSummary>) {
		let counter = match result {
			Ok(summary) if summary.cancelled => &self.cancelled,
			Ok(summary) if summary.errors > 0 => &self.with_errors,
			Ok(_) => &self.completed,
			Err(_) => &self.failed,
		};
		counter.fetch_add(1, Ordering::Relaxed);
		if let Ok(summary) = result {
			self.script_ms.fetch_add(summary.elapsed_ms, Ordering::Relaxed);
		}
	}
}

/// A script that runs now, until it is dropped: also when whoever waited for it is gone.
struct Running<'a>(&'a Metrics);

impl<'a> Running<'a> {
	fn begin(metrics: &'a Metrics) -> Self {
		metrics.running.fetch_add(1, Ordering::Relaxed);
		Self(metrics)
	}
}

impl Drop for Running<'_> {
	fn drop(&mut self) {
		self.0.running.fetch_sub(1, Ordering::Relaxed);
	}
}

struct CountsRows<'a> {
	metrics: &'a Metrics,
	inner: &'a mut dyn QuerySink,
}

#[async_trait]
impl QuerySink for CountsRows<'_> {
	async fn send(&mut self, event: QueryEvent) -> bool {
		if let QueryEvent::Rows(batch) = &event {
			self.metrics.rows.fetch_add(u64::from(batch.rows), Ordering::Relaxed);
		}
		self.inner.send(event).await
	}
}

/// Runs a script, of a page or of a program, and counts it.
pub(crate) async fn execute(
	state: &AppState,
	workspace: &Workspace,
	query: QueryId,
	(batches, max_rows): (&[ExecBatch], u64),
	cancel: &CancellationToken,
	inner: &mut dyn QuerySink,
) -> Result<ExecSummary> {
	let metrics = &state.metrics;
	let _running = Running::begin(metrics);
	let mut sink = CountsRows { metrics, inner };
	let result = state
		.queries
		.execute(workspace, query, batches, max_rows, cancel, &mut sink)
		.await;
	metrics.script_ended(&result);
	result
}

/// `GET /metrics`.
pub(crate) async fn metrics(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
	let Some(expected) = &state.config.metrics_token else {
		return (
			StatusCode::NOT_FOUND,
			"metrics are off (SSMW_METRICS_TOKEN turns them on)",
		)
			.into_response();
	};
	let known = headers
		.get(header::AUTHORIZATION)
		.and_then(|v| v.to_str().ok())
		.and_then(|v| v.split_once(' '))
		.is_some_and(|(scheme, token)| {
			scheme.eq_ignore_ascii_case("bearer") && crate::door::same(token.trim(), expected.expose())
		});
	if !known {
		let ask = [(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"))];
		return (
			StatusCode::UNAUTHORIZED,
			ask,
			"send Authorization: Bearer <SSMW_METRICS_TOKEN>",
		)
			.into_response();
	}
	let format = [
		(
			header::CONTENT_TYPE,
			HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
		),
		(header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
	];
	(format, text(&state)).into_response()
}

fn text(state: &AppState) -> String {
	let metrics = &state.metrics;
	let of = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
	let (tabs, parked) = state.parking.counts();
	let info = &state.config.server_info;
	let mut page = Page::default();
	page.head("ssmw_info", "gauge", "The version that runs.");
	page.line(&format!(
		"ssmw_info{{version=\"{}\",build=\"{}\"}} 1",
		info.version, info.build
	));
	page.one("ssmw_tabs", "gauge", "Browser tabs connected.", tabs);
	page.one(
		"ssmw_tabs_waiting",
		"gauge",
		"Lost tabs whose SQL Server connections wait for them to come back.",
		parked,
	);
	page.one(
		"ssmw_scripts_running",
		"gauge",
		"Scripts that run now.",
		of(&metrics.running),
	);
	page.head("ssmw_scripts_total", "counter", "Scripts that ended, by how.");
	for (result, counter) in [
		("completed", &metrics.completed),
		("errors", &metrics.with_errors),
		("cancelled", &metrics.cancelled),
		("failed", &metrics.failed),
	] {
		page.line(&format!("ssmw_scripts_total{{result=\"{result}\"}} {}", of(counter)));
	}
	let ms = of(&metrics.script_ms);
	page.one(
		"ssmw_script_seconds_total",
		"counter",
		"Time scripts took, all together.",
		format_args!("{}.{:03}", ms / 1000, ms % 1000),
	);
	page.one(
		"ssmw_rows_total",
		"counter",
		"Rows sent to pages and programs.",
		of(&metrics.rows),
	);
	page.head("ssmw_sign_ins_total", "counter", "Sign-ins, by how they ended.");
	page.line(&format!(
		"ssmw_sign_ins_total{{result=\"ok\"}} {}",
		of(&metrics.sign_ins)
	));
	page.line(&format!(
		"ssmw_sign_ins_total{{result=\"refused\"}} {}",
		of(&metrics.refused_sign_ins)
	));
	let up = metrics.begun.elapsed();
	let since = SystemTime::now()
		.checked_sub(up)
		.and_then(|at| at.duration_since(UNIX_EPOCH).ok())
		.map_or(0, |at| at.as_secs());
	page.one(
		"process_start_time_seconds",
		"gauge",
		"When SSMW started, in seconds since 1970.",
		since,
	);
	if let Some(bytes) = memory() {
		page.one("process_resident_memory_bytes", "gauge", "Memory SSMW takes.", bytes);
	}
	page.0
}

/// Linux says so itself; elsewhere the number is left out.
fn memory() -> Option<u64> {
	let status = std::fs::read_to_string("/proc/self/status").ok()?;
	let kib = status
		.lines()
		.find_map(|line| line.strip_prefix("VmRSS:"))?
		.trim()
		.strip_suffix(" kB")?;
	Some(kib.trim().parse::<u64>().ok()? * 1024)
}

#[derive(Default)]
struct Page(String);

impl Page {
	fn line(&mut self, line: &str) {
		self.0.push_str(line);
		self.0.push('\n');
	}

	fn head(&mut self, name: &str, kind: &str, help: &str) {
		// Writing to a `String` doesn't fail.
		let _ = writeln!(self.0, "# HELP {name} {help}\n# TYPE {name} {kind}");
	}

	fn one(&mut self, name: &str, kind: &str, help: &str, value: impl std::fmt::Display) {
		self.head(name, kind, help);
		let _ = writeln!(self.0, "{name} {value}");
	}
}
