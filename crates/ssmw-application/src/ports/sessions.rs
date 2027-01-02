use async_trait::async_trait;
use ssmw_domain::{Timestamp, UserId};

use crate::Result;

/// SHA-256 of a session token. Only hashes are stored, so a leaked database can't be replayed as cookies.
pub type TokenHash = [u8; 32];

/// A signed-in browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
	pub token_hash: TokenHash,
	pub user: UserId,
	pub created_at: Timestamp,
	pub last_seen_at: Timestamp,
	/// Absolute expiry, regardless of activity.
	pub expires_at: Timestamp,
}

/// Persistence of app sessions.
#[async_trait]
pub trait SessionStore: Send + Sync {
	async fn create(&self, session: &Session) -> Result<()>;
	async fn get(&self, token_hash: &TokenHash) -> Result<Option<Session>>;
	async fn touch(&self, token_hash: &TokenHash, now: Timestamp) -> Result<()>;
	async fn delete(&self, token_hash: &TokenHash) -> Result<()>;
	async fn delete_for_user(&self, user: UserId) -> Result<()>;
	/// Ends every session of `user` but `keep`, in one step.
	async fn delete_others(&self, user: UserId, keep: &TokenHash) -> Result<()>;
	/// Removes sessions past `absolute` expiry or idle since before `idle_cutoff`; returns how many.
	async fn delete_expired(&self, now: Timestamp, idle_cutoff: Timestamp) -> Result<u64>;
}
