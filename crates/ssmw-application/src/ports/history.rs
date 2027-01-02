//! The query history store.

use async_trait::async_trait;
use ssmw_domain::{Id, RegistrationId, Timestamp, UserId};

use super::SealedSecret;
use crate::Result;

/// Most entries kept per user; older ones are dropped as new ones arrive.
pub const HISTORY_LIMIT: u32 = 1000;

/// A history entry as stored: the script text is sealed by the vault (it can contain passwords).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredHistory {
	pub id: Id,
	pub server: RegistrationId,
	pub server_name: String,
	pub database: String,
	pub sealed_text: SealedSecret,
	pub started_at: Timestamp,
	pub elapsed_ms: u64,
	pub errors: u32,
	pub cancelled: bool,
}

/// Scripts users ran, private to each user.
#[async_trait]
pub trait QueryHistory: Send + Sync {
	/// Adds an entry and trims the user's history to [`HISTORY_LIMIT`].
	async fn record(&self, user: UserId, entry: &StoredHistory) -> Result<()>;
	/// The user's entries, newest first.
	async fn all(&self, user: UserId) -> Result<Vec<StoredHistory>>;
	async fn get(&self, user: UserId, id: Id) -> Result<Option<StoredHistory>>;
	/// Deletes the user's history (and overwrites it on disk).
	async fn clear(&self, user: UserId) -> Result<()>;
	/// Deletes everyone's history (history turned off).
	async fn purge(&self) -> Result<()>;
}
