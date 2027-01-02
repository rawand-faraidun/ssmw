//! Talking to SQL Server.

use async_trait::async_trait;
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::ConnectionOptions;
use ssmw_domain::query::QueryEvent;
pub use ssmw_domain::query::Value;
use ssmw_domain::server::ServerInfo;
use tokio_util::sync::CancellationToken;

use super::EntraLogin;
use crate::Result;

/// Secret material for one connection attempt. Never logged, never sent to the browser.
#[derive(Clone)]
pub enum SqlCredential {
	SqlServer {
		user: String,
		password: String,
	},
	Windows {
		user: String,
		password: String,
	},
	/// Microsoft Entra ID access token for `https://database.windows.net/`.
	AccessToken(String),
	/// A sign-in to Microsoft Entra ID, which gives a token for each new connection. Made into
	/// [`AccessToken`](Self::AccessToken) before an adapter sees it.
	Entra(EntraLogin),
	/// Whoever is signed in to the computer SSMW runs on: SSMW never sees a secret.
	OwnUser,
}

impl Drop for SqlCredential {
	fn drop(&mut self) {
		use zeroize::Zeroize;
		match self {
			Self::SqlServer { password, .. } | Self::Windows { password, .. } => password.zeroize(),
			Self::AccessToken(token) => token.zeroize(),
			// Its secrets wipe themselves.
			Self::OwnUser | Self::Entra(_) => {}
		}
	}
}

impl std::fmt::Debug for SqlCredential {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::SqlServer { user, .. } => write!(f, "SqlServer({user})"),
			Self::Windows { user, .. } => write!(f, "Windows({user})"),
			Self::AccessToken(_) => f.write_str("AccessToken(..)"),
			Self::Entra(login) => write!(f, "{login:?}"),
			Self::OwnUser => f.write_str("OwnUser"),
		}
	}
}

/// Everything needed to open a connection.
#[derive(Debug, Clone)]
pub struct ConnectRequest {
	pub address: ServerAddress,
	pub options: ConnectionOptions,
	pub credential: SqlCredential,
	/// Initial database; `None` = the login's default.
	pub database: Option<String>,
}

/// A query parameter (always passed through `sp_executesql`, never spliced into SQL).
#[derive(Debug, Clone, PartialEq)]
pub enum SqlParam {
	Null,
	Bool(bool),
	Int(i64),
	Text(String),
}

/// A small, fully buffered result set (metadata queries). Large results stream instead (M2).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rows {
	pub columns: Vec<String>,
	pub rows: Vec<Vec<Value>>,
}

impl Rows {
	/// Index of a column by (case-insensitive) name.
	pub fn column(&self, name: &str) -> Option<usize> {
		self.columns.iter().position(|c| c.eq_ignore_ascii_case(name))
	}
}

/// Opens connections, enforcing the target policy.
#[async_trait]
pub trait SqlSessionFactory: Send + Sync {
	async fn open(&self, request: ConnectRequest) -> Result<Box<dyn SqlSession>>;

	/// Whether the server's port accepts a TCP connection (Connections Home's status), through the same target policy
	/// as [`open`](Self::open). `Ok(None)`: can't tell without connecting (named instance, no port).
	async fn reach(&self, _address: &ServerAddress) -> Result<Option<std::time::Duration>> {
		Ok(None)
	}
}

/// Receives a running batch's events. Applies backpressure by awaiting; returns `false` when nobody listens any more
/// (the batch is then cancelled).
#[async_trait]
pub trait QuerySink: Send {
	async fn send(&mut self, event: QueryEvent) -> bool;
}

/// A server session: `@@SPID` plus its login time, which together identify it (ids are reused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSession {
	pub spid: i32,
	pub login_time: String,
}

/// What one batch did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatchOutcome {
	/// Statements that failed (each was reported as a [`QueryEvent::Message`]).
	pub errors: u32,
}

/// One SQL Server connection.
#[async_trait]
pub trait SqlSession: Send {
	/// Runs a batch (parameterised when `params` is non-empty) and buffers every result set. Fails with
	/// [`crate::Error::Sql`] on the first error. Result sets are capped at `max_rows` rows each.
	async fn query(&mut self, sql: &str, params: &[(&str, SqlParam)], max_rows: usize) -> Result<Vec<Rows>>;
	/// Facts about the server.
	async fn server_info(&mut self) -> Result<ServerInfo>;
	/// Runs one batch the way a query window does: statement errors don't stop it (they become messages, like
	/// SSMS), result sets stream to `sink` in chunks, each capped at `max_rows` rows (the rest is read and dropped).
	///
	/// # Errors
	/// [`crate::Error::Cancelled`] when `cancel` fired (the connection stays usable); [`crate::Error::Connection`]
	/// when the connection broke.
	async fn execute(
		&mut self,
		sql: &str,
		max_rows: u64,
		cancel: &CancellationToken,
		sink: &mut dyn QuerySink,
	) -> Result<BatchOutcome>;
	/// Applies the `SET` options SSMS uses for query windows and identifies the server session.
	async fn prepare_query_window(&mut self) -> Result<ServerSession>;
	/// `@@TRANCOUNT`; `None` when it can't be read (e.g. `SET NOEXEC ON` is in effect).
	async fn open_transactions(&mut self) -> Result<Option<u32>>;
	/// Ends another session (`KILL`), for queries that ignore cancellation — only if it is still the same session
	/// (session ids are reused). `Ok(false)` when it no longer exists.
	async fn kill(&mut self, target: &ServerSession) -> Result<bool>;
	/// Current database (tracked through `USE`).
	fn database(&self) -> String;
	/// The connection is unusable: network failure, severity ≥ 20 error, or a call on it was abandoned half-way (its
	/// future dropped by a deadline or a cancel) and its reply never read. Such a session is closed, not reused.
	fn is_broken(&self) -> bool;
	/// Makes the session as new for whoever uses it next: `SET` options, temporary tables and the database of the last
	/// call are gone when the next one starts. `false`: it can't be, close it.
	fn recycle(&mut self) -> bool {
		true
	}
	async fn close(self: Box<Self>);
}
