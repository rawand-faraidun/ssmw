//! `/api/v1/*`: what scripts and other programs use, with an API token (`Authorization: Bearer ssmw_…`). Cookies don't
//! count here, so no web page can ask in the name of whoever is signed in.
//!
//! A program has no page: each script gets a connection of its own, which closes when the answer ends.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value as Json, json};
use ssmw_application::connections::Workspace;
use ssmw_application::ports::QuerySink;
use ssmw_application::{Error, auth};
use ssmw_domain::connection::{AuthMethod, EnvironmentKind, LoginProfile, ServerRegistration};
use ssmw_domain::identity::User;
use ssmw_domain::query::{Cell, Column, ExecBatch, ExecSummary, QueryEvent, RowBatch, ServerMessage};
use ssmw_domain::{LoginProfileId, RegistrationId, Secret, UserId};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::AppState;
use crate::api::HttpError;

/// Scripts one user's programs can run at the same time.
const AT_ONCE: usize = 8;

/// Pieces of an answer that wait for a slow reader; the SQL Server waits after that.
const WAITING: usize = 4;

/// An error a program reads: `{"error": "…"}`.
#[derive(Debug)]
pub(crate) struct Refused(StatusCode, String);

impl From<Error> for Refused {
	fn from(err: Error) -> Self {
		let HttpError(status, _, message) = err.into();
		Self(status, message)
	}
}

impl IntoResponse for Refused {
	fn into_response(self) -> Response {
		let mut res = (self.0, json!({ "error": self.1 }).to_string()).into_response();
		let headers = res.headers_mut();
		headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
		headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
		if self.0 == StatusCode::UNAUTHORIZED {
			headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
		}
		res
	}
}

/// Whose token came along, and the token.
async fn caller(state: &AppState, headers: &HeaderMap) -> Result<(User, Secret), Refused> {
	let refused = |why: &str| Refused(StatusCode::UNAUTHORIZED, why.to_owned());
	if state.auth.mode() == auth::AuthMode::None {
		return Err(refused(
			"API tokens need sign-in on (SSMW_AUTH_MODE=local, oidc or proxy)",
		));
	}
	let token = headers
		.get(header::AUTHORIZATION)
		.and_then(|v| v.to_str().ok())
		.and_then(|v| v.split_once(' '))
		.filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
		.map(|(_, token)| token.trim())
		.ok_or_else(|| refused("send an API token: Authorization: Bearer ssmw_…"))?;
	let user = state.auth.authenticate_api(token).await?;
	user
		.map(|user| (user, Secret(token.to_owned())))
		.ok_or_else(|| refused("this API token is unknown, too old, or its user can't sign in"))
}

const fn environment(kind: EnvironmentKind) -> &'static str {
	match kind {
		EnvironmentKind::Production => "production",
		EnvironmentKind::Staging => "staging",
		EnvironmentKind::Test => "test",
		EnvironmentKind::Development => "development",
		EnvironmentKind::Unspecified => "",
	}
}

/// A login that opens without anybody typing something.
fn is_ready(login: &LoginProfile) -> bool {
	login.has_secret || !(login.auth.needs_secret() || matches!(login.auth, AuthMethod::EntraInteractive { .. }))
}

fn described(server: &ServerRegistration, shared_by: Option<&str>) -> Json {
	let logins: Vec<Json> = server
		.logins
		.iter()
		.map(|l| {
			json!({
				"name": l.label.as_str(),
				"user": l.auth.display_user(),
				"database": l.default_database,
				"ready": is_ready(l),
			})
		})
		.collect();
	json!({
		"id": server.id.to_string(),
		"name": server.name.as_str(),
		"address": server.address.to_string(),
		"environment": environment(server.environment.kind),
		"login": server.quick_login().map(|l| l.label.as_str()),
		"logins": logins,
		"shared_by": shared_by,
	})
}

/// `GET /api/v1/servers`: the user's saved servers, and those shared with them.
pub(crate) async fn servers(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Response, Refused> {
	let (user, _) = caller(&state, &headers).await?;
	let home = state.catalog.home(&user).await?;
	let own = home.servers.iter().map(|s| described(s, None));
	let shared = home.shared.iter().map(|s| described(&s.server, Some(&s.by)));
	let list: Vec<Json> = own.chain(shared).collect();
	let mut res = Json::from(list).to_string().into_response();
	let headers = res.headers_mut();
	headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
	headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	Ok(res)
}

/// How many scripts each user's programs run now.
#[derive(Debug, Default)]
pub(crate) struct Running(Arc<Mutex<HashMap<UserId, usize>>>);

/// One of them.
struct Turn(Arc<Mutex<HashMap<UserId, usize>>>, UserId);

impl Running {
	fn turn(&self, user: UserId) -> Option<Turn> {
		let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
		let now = all.entry(user).or_default();
		if *now >= AT_ONCE {
			return None;
		}
		*now += 1;
		drop(all);
		Some(Turn(Arc::clone(&self.0), user))
	}
}

impl Drop for Turn {
	fn drop(&mut self) {
		let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
		if let Some(now) = all.get_mut(&self.1) {
			*now -= 1;
			if *now == 0 {
				all.remove(&self.1);
			}
		}
	}
}

/// `POST /api/v1/servers/{id}/query`, as JSON.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
	/// Batches are split at `GO`.
	sql: String,
	/// Without it the login's own.
	database: Option<String>,
	/// The name of one of the server's logins; without it the one a click on the server uses.
	login: Option<String>,
	/// Rows of each result that are sent; the rest are read and dropped.
	max_rows: Option<u64>,
	/// Runs no more batches after one with an error.
	#[serde(default)]
	stop_on_error: bool,
}

fn batches(script: &Script) -> Result<Vec<ExecBatch>, Refused> {
	let bad = |why: String| Refused(StatusCode::BAD_REQUEST, why);
	let all =
		ssmw_tsql::split_batches(&script.sql, &ssmw_tsql::SplitOptions::default()).map_err(|e| bad(e.to_string()))?;
	if all.is_empty() {
		return Err(bad("the script has no statement".into()));
	}
	Ok(
		all
			.into_iter()
			.map(|b| ExecBatch {
				text: b.text,
				start_line: u32::try_from(b.start_line).unwrap_or(u32::MAX),
				repeat: b.repeat,
				stop_on_error: script.stop_on_error,
				always: false,
			})
			.collect(),
	)
}

/// What the answer begins with, once that is known.
enum Beginning {
	Rows(&'static str),
	/// The script ran, and there is nothing to send.
	Nothing,
	Refused(Refused),
}

const JSON_LINES: &str = "application/x-ndjson; charset=utf-8";
const CSV: &str = "text/csv; charset=utf-8";

/// How the answer is written.
enum Shape {
	/// One JSON object a line, for everything that happens.
	Lines,
	/// The first result as CSV.
	Csv(CsvPart),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CsvPart {
	Before,
	Inside,
	After,
}

/// Writes a script's events into the answer.
struct Answer {
	shape: Shape,
	beginning: Option<oneshot::Sender<Beginning>>,
	body: mpsc::Sender<Result<Bytes, std::io::Error>>,
	/// First line of each batch in the script.
	first_lines: Vec<u32>,
	batch: usize,
	/// The first error of the script.
	error: Option<String>,
	/// The names of the CSV columns, until there is a row: an error before it is an answer of its own.
	header: String,
	/// Rows were left out that nobody asked to leave out.
	incomplete: bool,
	limited: bool,
}

impl Answer {
	fn begin(&mut self, with: Beginning) {
		if let Some(beginning) = self.beginning.take() {
			let _ = beginning.send(with);
		}
	}

	/// `false`: nobody reads any more.
	async fn write(&mut self, text: String) -> bool {
		text.is_empty() || self.body.send(Ok(Bytes::from(text))).await.is_ok()
	}

	fn message(&mut self, message: &ServerMessage) -> Json {
		// SQL Server counts from the start of the batch; inside a procedure from the start of that.
		let first = self.first_lines.get(self.batch).copied().unwrap_or_default();
		let line = message.line.map(|l| {
			if message.procedure.is_none() {
				l.saturating_add(first)
			} else {
				l
			}
		});
		if message.is_error() && self.error.is_none() {
			let at = line.map_or_else(String::new, |l| format!(", Line {l}"));
			self.error = Some(format!(
				"Msg {}, Level {}, State {}{at}: {}",
				message.number, message.class, message.state, message.text
			));
		}
		json!({ "message": {
			"error": message.is_error(), "number": message.number, "class": message.class, "state": message.state,
			"line": line, "procedure": message.procedure, "text": message.text,
		} })
	}

	fn lines(&mut self, event: &QueryEvent) -> String {
		let line = match event {
			QueryEvent::ResultSet { columns } => {
				let columns: Vec<Json> = columns
					.iter()
					.map(|c| json!({ "name": c.name, "type": c.type_name }))
					.collect();
				json!({ "columns": columns })
			}
			QueryEvent::Rows(rows) => return json_rows(rows),
			QueryEvent::ResultEnd { rows, truncated, .. } => json!({ "rows": rows, "truncated": truncated }),
			QueryEvent::RowsAffected(rows) => json!({ "rows_affected": rows }),
			QueryEvent::Message(message) => self.message(message),
			QueryEvent::Plan(plan) => json!({ "plan": plan.xml }),
			QueryEvent::BatchStarted { .. } | QueryEvent::BatchFinished { .. } => return String::new(),
		};
		format!("{line}\n")
	}

	fn csv(&mut self, part: CsvPart, event: &QueryEvent) -> (CsvPart, String) {
		match (part, event) {
			(CsvPart::Before, QueryEvent::ResultSet { columns }) => {
				self.header = csv_header(columns);
				(CsvPart::Inside, String::new())
			}
			(CsvPart::Inside, QueryEvent::Rows(rows)) if !rows.is_empty() => {
				(CsvPart::Inside, std::mem::take(&mut self.header) + &csv_rows(rows))
			}
			(CsvPart::Inside, QueryEvent::ResultEnd { truncated, .. }) => {
				self.incomplete = *truncated && !self.limited;
				(CsvPart::After, String::new())
			}
			(part, QueryEvent::Message(message)) => {
				self.message(message);
				(part, String::new())
			}
			(part, _) => (part, String::new()),
		}
	}

	/// The script has ended.
	async fn finish(mut self, ended: Result<ExecSummary, Error>) {
		let summary = match ended {
			Ok(summary) => summary,
			Err(err) => {
				let refused = Refused::from(err);
				let text = refused.1.clone();
				self.begin(Beginning::Refused(refused));
				self.fail(text).await;
				return;
			}
		};
		match self.shape {
			Shape::Lines => {
				self.begin(Beginning::Rows(JSON_LINES));
				let end = json!({ "end": {
					"errors": summary.errors, "cancelled": summary.cancelled, "database": summary.database,
					"elapsed_ms": summary.elapsed_ms,
				} });
				self.write(format!("{end}\n")).await;
			}
			Shape::Csv(_) => {
				let error = self.error.take();
				let why = if summary.errors > 0 || error.is_some() {
					Some(error.unwrap_or_else(|| "the script failed".into()))
				} else if summary.cancelled {
					Some("the script was stopped".into())
				} else if self.incomplete {
					Some("the result has more rows than SSMW_MAX_ROWS allows".into())
				} else {
					None
				};
				match why {
					Some(why) => {
						self.begin(Beginning::Refused(Refused(StatusCode::BAD_REQUEST, why.clone())));
						self.fail(why).await;
					}
					None if matches!(self.shape, Shape::Csv(CsvPart::Before)) => self.begin(Beginning::Nothing),
					// A result without rows.
					None => {
						self.begin(Beginning::Rows(CSV));
						let header = std::mem::take(&mut self.header);
						self.write(header).await;
					}
				}
			}
		}
	}

	/// Something went wrong after the answer began. CSV has no place to say so: the transfer breaks off, and the program
	/// doesn't take half a file for a whole one.
	async fn fail(&mut self, why: String) {
		let last = match self.shape {
			Shape::Lines => Ok(Bytes::from(format!("{}\n", json!({ "error": why })))),
			Shape::Csv(_) => Err(std::io::Error::other(why)),
		};
		let _ = self.body.send(last).await;
	}
}

#[async_trait::async_trait]
impl QuerySink for Answer {
	async fn send(&mut self, event: QueryEvent) -> bool {
		if let QueryEvent::BatchStarted { batch, .. } = event {
			self.batch = batch as usize;
		}
		let text = match self.shape {
			Shape::Lines => {
				self.begin(Beginning::Rows(JSON_LINES));
				self.lines(&event)
			}
			Shape::Csv(part) => {
				let (part, text) = self.csv(part, &event);
				self.shape = Shape::Csv(part);
				if !text.is_empty() {
					self.begin(Beginning::Rows(CSV));
				}
				text
			}
		};
		self.write(text).await
	}
}

fn hex(out: &mut String, bytes: &[u8]) {
	out.push_str("0x");
	for b in bytes {
		let _ = write!(out, "{b:02X}");
	}
}

/// Exact numbers stay text, so that no reader rounds them.
fn json_rows(rows: &RowBatch) -> String {
	let mut out = String::new();
	for row in 0..rows.len() {
		out.push_str("{\"row\":[");
		for column in 0..rows.columns.len() {
			if column > 0 {
				out.push(',');
			}
			match rows.cell(row, column) {
				Cell::Null => out.push_str("null"),
				Cell::Bool(b) => out.push_str(if b { "true" } else { "false" }),
				Cell::Int(n) => {
					let _ = write!(out, "{n}");
				}
				Cell::Float(f) => {
					let _ = write!(out, "{}", Json::from(f));
				}
				Cell::Text(_, text) => {
					let _ = write!(out, "{}", Json::from(text));
				}
				Cell::Binary(bytes) => {
					out.push('"');
					hex(&mut out, bytes);
					out.push('"');
				}
			}
		}
		out.push_str("]}\n");
	}
	out
}

fn csv_text(out: &mut String, text: &str) {
	let odd = |c: char| matches!(c, '"' | ',' | '\r' | '\n');
	// NULL is nothing at all, an empty text is a pair of quotes.
	if text.is_empty() || text.contains(odd) || text.starts_with(' ') || text.ends_with(' ') {
		out.push('"');
		out.push_str(&text.replace('"', "\"\""));
		out.push('"');
	} else {
		out.push_str(text);
	}
}

fn csv_header(columns: &[Column]) -> String {
	let mut out = String::new();
	for (n, column) in columns.iter().enumerate() {
		if n > 0 {
			out.push(',');
		}
		csv_text(&mut out, &column.name);
	}
	out.push_str("\r\n");
	out
}

fn csv_rows(rows: &RowBatch) -> String {
	let mut out = String::new();
	for row in 0..rows.len() {
		for column in 0..rows.columns.len() {
			if column > 0 {
				out.push(',');
			}
			match rows.cell(row, column) {
				Cell::Null => {}
				Cell::Bool(b) => out.push(if b { '1' } else { '0' }),
				Cell::Int(n) => {
					let _ = write!(out, "{n}");
				}
				Cell::Float(f) => {
					let _ = write!(out, "{}", Json::from(f));
				}
				Cell::Text(_, text) => csv_text(&mut out, text),
				Cell::Binary(bytes) => hex(&mut out, bytes),
			}
		}
		out.push_str("\r\n");
	}
	out
}

/// One script, from the connection to its end.
struct Job {
	state: Arc<AppState>,
	workspace: Workspace,
	server: RegistrationId,
	login: Option<LoginProfileId>,
	database: Option<String>,
	batches: Vec<ExecBatch>,
	max_rows: u64,
	cancel: CancellationToken,
	user: User,
	token: Secret,
	_turn: Turn,
}

impl Job {
	async fn run(self, mut answer: Answer) {
		let guard = self.state.config.stop.guard();
		let work = async {
			let conn = tokio::select! {
				conn = self.state.connections.connect(&self.workspace, self.server, self.login, None) => conn?,
				() = self.cancel.cancelled() => return Err(Error::Cancelled),
			};
			let queries = &self.state.queries;
			let window = queries.open(&self.workspace, conn.id, self.database.clone()).await?;
			let script = (self.batches.as_slice(), self.max_rows);
			crate::metrics::execute(
				&self.state,
				&self.workspace,
				window.id,
				script,
				&self.cancel,
				&mut answer,
			)
			.await
		};
		let stopping = async {
			self.state.config.stop.begun().await;
			self.cancel.cancel();
			std::future::pending::<()>().await;
		};
		// A token that was deleted, or a user who was disabled or got another role: the script stops, as a page does.
		let revoked = async {
			loop {
				tokio::time::sleep(self.state.config.keepalive.recheck_every).await;
				let now = self.state.auth.authenticate_api(self.token.expose()).await;
				if now.is_ok_and(|user| user.as_ref() != Some(&self.user)) {
					self.cancel.cancel();
					break;
				}
			}
			std::future::pending::<()>().await;
		};
		let ended = tokio::select! {
			ended = work => ended,
			() = revoked => Err(Error::Cancelled),
			() = stopping => Err(Error::Cancelled),
		};
		answer.finish(ended).await;
		self.workspace.close_all().await;
		drop(guard);
	}
}

/// `POST /api/v1/servers/{id}/query`: runs a script and sends what happens while it runs.
pub(crate) async fn query(
	State(state): State<Arc<AppState>>,
	Path(server): Path<String>,
	headers: HeaderMap,
	body: Bytes,
) -> Result<Response, Refused> {
	let (user, token) = caller(&state, &headers).await?;
	// Read only now: for someone who isn't signed in nothing is parsed. The answer names the field that is wrong.
	let axum::Json(script) =
		axum::Json::<Script>::from_bytes(&body).map_err(|wrong| Refused(StatusCode::BAD_REQUEST, wrong.body_text()))?;
	let batches = batches(&script)?;
	let missing = |what: &str| Refused(StatusCode::NOT_FOUND, what.to_owned());
	let home = state.catalog.home(&user).await?;
	let server = home
		.servers
		.iter()
		.chain(home.shared.iter().map(|s| &s.server))
		.find(|s| s.id.to_string().eq_ignore_ascii_case(&server))
		.ok_or_else(|| missing("no such server: GET /api/v1/servers lists them"))?;
	let login = match &script.login {
		None => None,
		Some(name) => Some(
			server
				.logins
				.iter()
				.find(|l| l.label.as_str().to_lowercase() == name.to_lowercase())
				.ok_or_else(|| missing("the server has no login of this name"))?
				.id,
		),
	};
	let turn = state.programs.turn(user.id).ok_or_else(|| {
		Refused(
			StatusCode::TOO_MANY_REQUESTS,
			format!("{AT_ONCE} scripts of yours run already: wait for one to end"),
		)
	})?;
	let csv = headers
		.get_all(header::ACCEPT)
		.iter()
		.filter_map(|v| v.to_str().ok())
		.any(|v| v.to_ascii_lowercase().contains("text/csv"));
	let (beginning, begun) = oneshot::channel();
	let (sender, pieces) = mpsc::channel(WAITING);
	let answer = Answer {
		shape: if csv { Shape::Csv(CsvPart::Before) } else { Shape::Lines },
		beginning: Some(beginning),
		body: sender,
		first_lines: batches.iter().map(|b| b.start_line).collect(),
		batch: 0,
		error: None,
		header: String::new(),
		incomplete: false,
		limited: script.max_rows.is_some(),
	};
	let cancel = CancellationToken::new();
	// Whoever asked goes away, before the answer or in the middle of it: the script stops.
	let asked = cancel.clone().drop_guard();
	let job = Job {
		workspace: Workspace::new(user.clone()),
		user,
		server: server.id,
		login,
		database: script.database,
		batches,
		max_rows: script.max_rows.unwrap_or(u64::MAX),
		cancel,
		token,
		_turn: turn,
		state,
	};
	tokio::spawn(job.run(answer));
	let content_type = match begun.await {
		Ok(Beginning::Rows(content_type)) => content_type,
		Ok(Beginning::Nothing) => return Ok(StatusCode::NO_CONTENT.into_response()),
		Ok(Beginning::Refused(refused)) => return Err(refused),
		Err(_) => return Err(Error::Internal("the script ended without an answer".into()).into()),
	};
	let stream = futures_util::stream::unfold((pieces, asked), |(mut pieces, asked)| async move {
		let piece = pieces.recv().await?;
		Some((piece, (pieces, asked)))
	});
	let mut res = Body::from_stream(stream).into_response();
	let headers = res.headers_mut();
	headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
	headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	Ok(res)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Id;
	use ssmw_domain::query::Value;

	use super::*;

	fn rows() -> RowBatch {
		let mut rows = RowBatch::new(4);
		rows.push(&[
			Value::Int(1),
			Value::Text("a \"b\", c\n".into()),
			Value::Decimal("1.10".into()),
			Value::Binary(vec![0, 255]),
		]);
		rows.push(&[
			Value::Float(1.5e300),
			Value::Text(String::new()),
			Value::Null,
			Value::Bool(true),
		]);
		rows
	}

	#[test]
	fn rows_as_json_lines_and_as_csv() {
		assert_eq!(
			json_rows(&rows()),
			"{\"row\":[1,\"a \\\"b\\\", c\\n\",\"1.10\",\"0x00FF\"]}\n{\"row\":[1.5e+300,\"\",null,true]}\n"
		);
		assert_eq!(
			csv_rows(&rows()),
			"1,\"a \"\"b\"\", c\n\",1.10,0x00FF\r\n1.5e+300,\"\",,1\r\n"
		);
		let columns = [
			Column::untyped("id", false),
			Column::untyped("a,b", true),
			Column::untyped("", true),
		];
		assert_eq!(csv_header(&columns), "id,\"a,b\",\"\"\r\n");
	}

	#[test]
	fn a_user_has_a_number_of_turns() {
		let running = Running::default();
		let (ana, bob) = (UserId(Id::from_u128(1)), UserId(Id::from_u128(2)));
		let mut turns: Vec<Turn> = (0..AT_ONCE).filter_map(|_| running.turn(ana)).collect();
		assert_eq!(turns.len(), AT_ONCE);
		assert!(running.turn(ana).is_none() && running.turn(bob).is_some());
		turns.pop();
		assert!(running.turn(ana).is_some());
		drop(turns);
		assert_eq!(running.0.lock().expect("lock").len(), 0);
	}

	#[test]
	fn scripts_are_split_at_go() {
		let script = |text: &str| serde_json::from_str::<Script>(text);
		let two = script(r#"{ "sql": "SELECT 1\nGO\nSELECT 2", "stop_on_error": true }"#).expect("script");
		let two = batches(&two).expect("batches");
		assert_eq!(two.iter().map(|b| b.start_line).collect::<Vec<_>>(), [0, 2]);
		assert!(two.iter().all(|b| b.stop_on_error));
		assert!(batches(&script(r#"{ "sql": " -- nothing" }"#).expect("script")).is_err());
		assert!(
			script(r#"{ "sql": "SELECT 1", "data_base": "x" }"#).is_err(),
			"a slip isn't ignored"
		);
	}
}
