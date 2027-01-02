use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
/// The column SQL Server returns showplan XML in (`SET SHOWPLAN_XML` / `SET STATISTICS XML`).
const SHOWPLAN_COLUMN: &str = "Microsoft SQL Server 2005 XML Showplan";

use mssql_tds::connection::tds_client::{BatchErrorMode, ExecuteOptions, ResultSet, StatementResult, TdsClient};
use mssql_tds::core::CancelHandle;
use mssql_tds::datatypes::sql_string::SqlString;
use mssql_tds::datatypes::sqltypes::SqlType;
use mssql_tds::error::Error as TdsError;
use mssql_tds::message::parameters::rpc_parameters::{RpcParameter, StatusFlags};
use ssmw_application::ports::{BatchOutcome, QuerySink, Rows, ServerSession, SqlParam, SqlSession, Value};
use ssmw_application::{Error, Result};
use ssmw_domain::query::{Column, QueryEvent, RowBatch, ServerMessage};
use ssmw_domain::server::{Engine, ServerInfo};
use tokio_util::sync::CancellationToken;

use crate::convert;

const SERVER_INFO: &str = include_str!("../sql/server/info.sql");
const PREPARE_WINDOW: &str = include_str!("../sql/query/prepare_window.sql");
const OPEN_TRANSACTIONS: &str = include_str!("../sql/query/open_transactions.sql");
const KILL: &str = include_str!("../sql/query/kill.sql");

/// Rows are sent in chunks of at most this many rows / approximate bytes, or after this long, whichever comes first
/// (fast first paint, few frames for bulk results).
const CHUNK_ROWS: usize = 1000;
const CHUNK_BYTES: usize = 256 * 1024;
const CHUNK_AGE: Duration = Duration::from_millis(30);

/// Characters (or bytes) of one cell kept for the grid, SSMS's "Maximum Characters Retrieved" for non-XML data.
const MAX_CELL: usize = 65_535;

fn cap(v: Value) -> Value {
	match v {
		Value::Text(s) if s.len() > MAX_CELL => Value::Text(s.chars().take(MAX_CELL).collect()),
		Value::Binary(mut b) if b.len() > MAX_CELL => {
			b.truncate(MAX_CELL);
			Value::Binary(b)
		}
		other => other,
	}
}

fn approx_size(v: &Value) -> usize {
	match v {
		Value::Text(s) | Value::Decimal(s) | Value::Other(s) => s.len() + 2,
		Value::Binary(b) => b.len() + 2,
		_ => 9,
	}
}

/// How a driver error affects a running batch.
enum Failure {
	/// Statement errors: reported, and the batch continues when `continues`.
	Statement {
		continues: bool,
	},
	Cancelled,
	Fatal(Error),
}

/// Sends events, turning "nobody listens" into cancellation.
struct Out<'a> {
	sink: &'a mut dyn QuerySink,
	cancel: &'a CancelHandle,
}

impl Out<'_> {
	async fn send(&mut self, event: QueryEvent) -> Result<()> {
		if self.sink.send(event).await {
			Ok(())
		} else {
			self.cancel.cancel();
			Err(Error::Cancelled)
		}
	}
}

/// One connection.
pub struct MssqlSession {
	client: TdsClient,
	/// Plans sent during the current `execute` (a loop under SET STATISTICS XML returns one per statement run).
	plans_sent: usize,
	/// A request is on the wire. Still set once nobody runs one: its future was dropped half-way (a deadline, a
	/// cancelled call), the reply was never read to its end, and the connection can't be used again.
	in_flight: bool,
}

/// Plans shown per batch; the rest are counted, not parsed.
const MAX_PLANS: usize = 100;

impl std::fmt::Debug for MssqlSession {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("MssqlSession")
			.field("database", &self.client.database())
			.finish_non_exhaustive()
	}
}

impl MssqlSession {
	pub(crate) const fn new(client: TdsClient) -> Self {
		Self {
			client,
			plans_sent: 0,
			in_flight: false,
		}
	}

	async fn flush_messages(&mut self, out: &mut Out<'_>) -> Result<()> {
		for m in self.client.take_info_messages() {
			if let Some(message) = convert::info_message(&m) {
				out.send(QueryEvent::Message(message)).await?;
			}
		}
		Ok(())
	}

	/// Reports a driver error and says what it means for the batch.
	async fn failure(&mut self, err: TdsError, out: &mut Out<'_>) -> Result<Failure> {
		self.flush_messages(out).await?;
		Ok(match err {
			TdsError::SqlServerError { diagnostics } => {
				for m in &diagnostics.info_messages {
					if let Some(message) = convert::info_message(m) {
						out.send(QueryEvent::Message(message)).await?;
					}
				}
				for e in &diagnostics.errors {
					out.send(QueryEvent::Message(convert::error_message(e))).await?;
				}
				Failure::Statement {
					continues: self.client.has_open_batch(),
				}
			}
			TdsError::OperationCancelledError(_) => Failure::Cancelled,
			other => Failure::Fatal(Error::Connection(format!(
				"the connection to SQL Server failed: {other}"
			))),
		})
	}

	/// A showplan result set: each row is one plan's XML. Read whole (cells are otherwise clipped), parsed here and
	/// sent as [`QueryEvent::Plan`]; XML that doesn't parse is shown as an ordinary one-cell result.
	async fn stream_plans(&mut self, out: &mut Out<'_>) -> Result<(u32, bool)> {
		let mut plans = Vec::new();
		let mut skipped = 0_usize;
		let ended = loop {
			match self.client.next_row().await {
				Ok(Some(row)) => {
					if self.plans_sent + plans.len() >= MAX_PLANS {
						skipped += 1;
						continue;
					}
					if let Some(xml) = row.into_iter().next().map(convert::value)
						&& let Some(text) = xml.as_str()
					{
						// Only real showplans (a user column could carry this name too).
						let parsed = if text.trim_start().starts_with("<ShowPlanXML") {
							ssmw_showplan::parse(text).map_err(|_| text.to_owned())
						} else {
							Err(text.to_owned())
						};
						plans.push(parsed);
					}
				}
				Ok(None) => break None,
				Err(err) => break Some(err),
			}
		};
		self.plans_sent += plans.len();
		if skipped > 0 {
			out
				.send(QueryEvent::Message(ServerMessage::note(format!(
					"{skipped} more execution plan(s) not shown (at most {MAX_PLANS} per batch)."
				))))
				.await?;
		}
		for plan in plans {
			match plan {
				Ok(plan) => out.send(QueryEvent::Plan(Box::new(plan))).await?,
				Err(text) => {
					out
						.send(QueryEvent::ResultSet {
							columns: vec![Column::untyped(SHOWPLAN_COLUMN.to_owned(), true)],
						})
						.await?;
					let mut batch = RowBatch::new(1);
					batch.push(&[cap(Value::Text(text))]);
					out.send(QueryEvent::Rows(batch)).await?;
					out
						.send(QueryEvent::ResultEnd {
							rows: 1,
							truncated: false,
							counted: false,
						})
						.await?;
				}
			}
		}
		match ended {
			None => Ok((0, true)),
			Some(err) => match self.failure(err, out).await? {
				Failure::Statement { continues } => Ok((1, continues)),
				Failure::Cancelled => Err(Error::Cancelled),
				Failure::Fatal(e) => Err(e),
			},
		}
	}

	/// Streams the current result set. Returns the number of statement errors met inside it (0 or 1) and whether the
	/// batch continues.
	async fn stream_rows(&mut self, max_rows: u64, out: &mut Out<'_>) -> Result<(u32, bool)> {
		let columns: Vec<Column> = self
			.client
			.get_metadata()
			.iter()
			.map(|c| Column {
				name: c.column_name.clone(),
				nullable: c.is_nullable(),
				type_name: convert::column_type(c),
			})
			.collect();
		if let [only] = columns.as_slice()
			&& only.name == SHOWPLAN_COLUMN
		{
			return self.stream_plans(out).await;
		}
		let width = columns.len();
		out.send(QueryEvent::ResultSet { columns }).await?;
		let (mut chunk, mut bytes, mut since) = (RowBatch::new(width), 0_usize, Instant::now());
		let (mut total, mut kept) = (0_u64, 0_u64);
		let ended = loop {
			match self.client.next_row().await {
				Ok(Some(row)) => {
					total += 1;
					if kept < max_rows {
						kept += 1;
						let row: Vec<Value> = row.into_iter().map(|c| cap(convert::value(c))).collect();
						bytes += row.iter().map(approx_size).sum::<usize>();
						chunk.push(&row);
					}
					if !chunk.is_empty() && (chunk.len() >= CHUNK_ROWS || bytes >= CHUNK_BYTES || since.elapsed() >= CHUNK_AGE) {
						let full = std::mem::replace(&mut chunk, RowBatch::new(width));
						out.send(QueryEvent::Rows(full)).await?;
						(bytes, since) = (0, Instant::now());
					}
				}
				Ok(None) => break None,
				Err(err) => break Some(err),
			}
		};
		if !chunk.is_empty() {
			out.send(QueryEvent::Rows(chunk)).await?;
		}
		out
			.send(QueryEvent::ResultEnd {
				rows: total,
				truncated: total > kept,
				counted: ended.is_none() && self.client.last_result_row_count().is_some(),
			})
			.await?;
		match ended {
			None => Ok((0, true)),
			Some(err) => match self.failure(err, out).await? {
				Failure::Statement { continues } => Ok((1, continues)),
				Failure::Cancelled => Err(Error::Cancelled),
				Failure::Fatal(e) => Err(e),
			},
		}
	}

	async fn run_batch(&mut self, sql: &str, max_rows: u64, out: &mut Out<'_>) -> Result<BatchOutcome> {
		let options = ExecuteOptions::new()
			.cancel(out.cancel)
			.on_error(BatchErrorMode::Continue);
		let mut step = self.client.execute(sql.to_owned(), options).await;
		let mut errors = 0;
		loop {
			self.flush_messages(out).await?;
			let continues = match step {
				Ok(StatementResult::End) => break,
				Ok(StatementResult::Rows) => {
					let (failed, continues) = self.stream_rows(max_rows, out).await?;
					errors += failed;
					continues
				}
				Ok(StatementResult::NoRows { rows_affected }) => {
					if let Some(n) = rows_affected {
						out.send(QueryEvent::RowsAffected(n)).await?;
					}
					true
				}
				Err(err) => match self.failure(err, out).await? {
					Failure::Statement { continues } => {
						errors += 1;
						continues
					}
					Failure::Cancelled => return Err(Error::Cancelled),
					Failure::Fatal(e) => return Err(e),
				},
			};
			if !continues {
				break;
			}
			step = self.client.advance().await;
		}
		self.flush_messages(out).await?;
		if let Err(err) = self.client.close_query().await {
			// Errors the drain skipped over still belong on the Messages tab.
			if let Failure::Statement { .. } = self.failure(err, out).await? {
				errors += 1;
			}
		}
		Ok(BatchOutcome { errors })
	}

	async fn collect(
		&mut self,
		first: mssql_tds::core::TdsResult<StatementResult>,
		max_rows: usize,
	) -> Result<Vec<Rows>> {
		let mut sets = Vec::new();
		let mut result = first;
		loop {
			match result.map_err(|e| convert::query_error(&e))? {
				StatementResult::End => break,
				StatementResult::Rows => {
					let columns = self
						.client
						.get_metadata()
						.iter()
						.map(|c| c.column_name.clone())
						.collect();
					let mut rows = Vec::new();
					while let Some(row) = self.client.next_row().await.map_err(|e| convert::query_error(&e))? {
						if rows.len() < max_rows {
							rows.push(row.into_iter().map(convert::value).collect());
						}
					}
					sets.push(Rows { columns, rows });
				}
				StatementResult::NoRows { .. } => {}
			}
			result = self.client.advance().await;
		}
		self.client.close_query().await.map_err(|e| convert::query_error(&e))?;
		let _ = self.client.take_info_messages();
		Ok(sets)
	}
}

fn rpc_param(name: &str, value: &SqlParam) -> RpcParameter {
	let name = Some(if name.starts_with('@') {
		name.to_owned()
	} else {
		format!("@{name}")
	});
	let value = match value {
		SqlParam::Null => SqlType::NVarchar(None, 1),
		SqlParam::Bool(b) => SqlType::Bit(Some(*b)),
		SqlParam::Int(n) => SqlType::BigInt(Some(*n)),
		// One declared length for every short text (not the value's own), so a batch's plan is cached once, not once
		// per length of a database or object name.
		SqlParam::Text(s) => {
			let text = SqlString::from_utf8_string(s.clone());
			if s.encode_utf16().count() <= 4000 {
				SqlType::NVarchar(Some(text), 4000)
			} else {
				SqlType::NVarcharMax(Some(text))
			}
		}
	};
	RpcParameter::new(name, StatusFlags::empty(), value)
}

#[async_trait]
impl SqlSession for MssqlSession {
	async fn query(&mut self, sql: &str, params: &[(&str, SqlParam)], max_rows: usize) -> Result<Vec<Rows>> {
		self.in_flight = true;
		let first = if params.is_empty() {
			self.client.execute(sql.to_owned(), ()).await
		} else {
			let params = params.iter().map(|(n, v)| rpc_param(n, v)).collect();
			self.client.execute_sp_executesql(sql.to_owned(), params, ()).await
		};
		let out = self.collect(first, max_rows).await;
		if out.is_err() {
			// Leave the connection usable after an error.
			let _ = self.client.close_query().await;
		}
		self.in_flight = false;
		out
	}

	async fn server_info(&mut self) -> Result<ServerInfo> {
		let sets = self.query(SERVER_INFO, &[], 1).await?;
		let rows = sets
			.into_iter()
			.next()
			.ok_or_else(|| Error::Internal("server info returned nothing".into()))?;
		let row = rows
			.rows
			.first()
			.ok_or_else(|| Error::Internal("server info returned no row".into()))?;
		let text = |name: &str| {
			rows
				.column(name)
				.and_then(|i| row[i].as_str())
				.unwrap_or_default()
				.to_owned()
		};
		let product_version = text("product_version");
		let major_version = product_version
			.split('.')
			.next()
			.and_then(|m| m.parse().ok())
			.unwrap_or_default();
		let engine_edition = rows
			.column("engine_edition")
			.and_then(|i| row[i].as_i64())
			.unwrap_or_default();
		Ok(ServerInfo {
			server_name: text("server_name"),
			product_version,
			major_version,
			edition: text("edition"),
			engine: Engine::from_engine_edition(i32::try_from(engine_edition).unwrap_or_default()),
			product_level: text("product_level"),
			host_platform: text("host_platform"),
			login: text("login_name"),
		})
	}

	async fn execute(
		&mut self,
		sql: &str,
		max_rows: u64,
		cancel: &CancellationToken,
		sink: &mut dyn QuerySink,
	) -> Result<BatchOutcome> {
		self.plans_sent = 0;
		self.in_flight = true;
		let handle = Arc::new(CancelHandle::new());
		// Cancelling the token sends a TDS attention; the server stops at the next opportunity.
		let bridge = {
			let (handle, cancel) = (Arc::clone(&handle), cancel.clone());
			tokio::spawn(async move {
				cancel.cancelled().await;
				handle.cancel();
			})
		};
		let mut out = Out { sink, cancel: &handle };
		let result = self.run_batch(sql, max_rows, &mut out).await;
		bridge.abort();
		if result.is_err() && !self.client.is_connection_dead() {
			// Drain whatever is left so the window can run its next query.
			let _ = self.client.close_query().await;
			let _ = self.client.take_info_messages();
		}
		self.in_flight = false;
		result
	}

	async fn prepare_query_window(&mut self) -> Result<ServerSession> {
		let sets = self.query(PREPARE_WINDOW, &[], 1).await?;
		let rows = sets
			.iter()
			.find(|r| r.column("spid").is_some())
			.ok_or_else(|| Error::Internal("@@SPID returned nothing".into()))?;
		let row = rows
			.rows
			.first()
			.ok_or_else(|| Error::Internal("@@SPID returned no row".into()))?;
		let spid = rows
			.column("spid")
			.and_then(|i| row[i].as_i64())
			.and_then(|n| i32::try_from(n).ok())
			.ok_or_else(|| Error::Internal("@@SPID is not a number".into()))?;
		let login_time = rows
			.column("login_time")
			.and_then(|i| row[i].as_str())
			.unwrap_or_default()
			.to_owned();
		Ok(ServerSession { spid, login_time })
	}

	async fn open_transactions(&mut self) -> Result<Option<u32>> {
		let sets = self.query(OPEN_TRANSACTIONS, &[], 1).await?;
		Ok(
			sets
				.iter()
				.find(|r| r.column("open_transactions").is_some())
				.and_then(|rows| rows.rows.first()?.first()?.as_i64())
				.and_then(|n| u32::try_from(n).ok()),
		)
	}

	async fn kill(&mut self, target: &ServerSession) -> Result<bool> {
		let params = [
			("spid", SqlParam::Int(i64::from(target.spid))),
			("login_time", SqlParam::Text(target.login_time.clone())),
		];
		let sets = self.query(KILL, &params, 1).await?;
		Ok(
			sets
				.iter()
				.find_map(|r| r.column("killed").and_then(|i| r.rows.first()?.get(i)?.as_bool()))
				.unwrap_or(false),
		)
	}

	fn database(&self) -> String {
		self.client.database().to_owned()
	}

	fn is_broken(&self) -> bool {
		self.in_flight || self.client.is_connection_dead()
	}

	fn recycle(&mut self) -> bool {
		// The reset comes with the next call, and nobody knows when that is: until then a transaction would keep its
		// locks.
		if self.client.has_active_transaction() {
			return false;
		}
		self.client.prepare_reset_connection(false);
		true
	}

	async fn close(mut self: Box<Self>) {
		let _ = self.client.close_connection().await;
	}
}
