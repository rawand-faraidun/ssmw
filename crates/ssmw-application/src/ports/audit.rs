//! The audit trail store.

use async_trait::async_trait;
use ssmw_domain::{Id, Timestamp};

use super::SealedSecret;
use crate::Result;

/// One action as stored. A script's text is sealed by the vault (it can contain passwords).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
	pub id: Id,
	pub at: Timestamp,
	pub user: String,
	pub action: String,
	pub refused: bool,
	pub details: String,
	pub statement: Option<SealedSecret>,
}

/// An entry and its place in the trail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAudit {
	pub seq: u64,
	pub entry: AuditEntry,
}

/// Which entries, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditQuery {
	/// Only entries older than this one; `None` from the newest.
	pub before: Option<u64>,
	/// Only entries whose user, action or details contain this (ASCII case ignored); empty for all.
	pub text: String,
	pub limit: u32,
}

/// Everyone's audited actions, for administrators.
#[async_trait]
pub trait AuditTrail: Send + Sync {
	async fn append(&self, entries: Vec<AuditEntry>) -> Result<()>;
	async fn page(&self, query: AuditQuery) -> Result<Vec<StoredAudit>>;
	/// Deletes the entries recorded before `before`, and the oldest beyond the newest `keep`; how many.
	async fn prune(&self, before: Timestamp, keep: u64) -> Result<u64>;
}
