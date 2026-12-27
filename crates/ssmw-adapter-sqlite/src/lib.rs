//! SQLite adapter: SSMW's own data (users, saved servers and logins, encrypted secrets, folders, the audit trail).
//!
//! One connection in WAL mode behind a mutex; every call runs on Tokio's blocking pool.

mod audit;
mod catalog;
mod history;
mod migrations;
mod scripts;
mod sealed;
mod sessions;
mod settings;
mod tokens;
mod users;

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use ssmw_application::{Error, Result};

/// Handle to the SSMW database. Cheap to clone.
#[derive(Clone)]
pub struct SqliteStore {
	conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for SqliteStore {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SqliteStore").finish_non_exhaustive()
	}
}

impl SqliteStore {
	/// Opens (creating if needed) the database file and applies migrations.
	pub fn open(path: &Path) -> Result<Self> {
		let conn = Connection::open(path).map_err(storage)?;
		// Password hashes and sealed secrets live here: owner-only.
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
				.map_err(|e| Error::Storage(e.to_string()))?;
		}
		conn.pragma_update(None, "journal_mode", "WAL").map_err(storage)?;
		Self::init(conn)
	}

	/// In-memory database (tests).
	pub fn open_in_memory() -> Result<Self> {
		Self::init(Connection::open_in_memory().map_err(storage)?)
	}

	fn init(mut conn: Connection) -> Result<Self> {
		conn.pragma_update(None, "foreign_keys", "ON").map_err(storage)?;
		// Deleted rows (cleared query history, removed secrets) are overwritten, not left in free pages.
		conn.pragma_update(None, "secure_delete", "ON").map_err(storage)?;
		conn.pragma_update(None, "synchronous", "NORMAL").map_err(storage)?;
		conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(storage)?;
		migrations::apply(&mut conn)?;
		Ok(Self {
			conn: Arc::new(Mutex::new(conn)),
		})
	}

	/// Runs `f` with the connection on the blocking pool.
	async fn run<T, F>(&self, f: F) -> Result<T>
	where
		T: Send + 'static,
		F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
	{
		let conn = Arc::clone(&self.conn);
		tokio::task::spawn_blocking(move || {
			let mut guard = conn
				.lock()
				.map_err(|_| Error::Storage("database lock poisoned".into()))?;
			f(&mut guard)
		})
		.await
		.map_err(|e| Error::Internal(format!("storage task failed: {e}")))?
	}
}

pub(crate) fn storage(err: rusqlite::Error) -> Error {
	match err {
		rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
			Error::Conflict("already exists".into())
		}
		other => Error::Storage(other.to_string()),
	}
}

pub(crate) fn json<T: serde::Serialize>(value: &T) -> Result<String> {
	serde_json::to_string(value).map_err(|e| Error::Internal(e.to_string()))
}

pub(crate) fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
	serde_json::from_str(text).map_err(|e| Error::Storage(format!("corrupt row: {e}")))
}
