//! Each user's saved scripts.

use async_trait::async_trait;
use ssmw_domain::scripts::{MAX_SCRIPTS, MAX_SCRIPTS_BYTES, ScriptInfo, ScriptPath};
use ssmw_domain::{Id, Timestamp, UserId};

use super::SealedSecret;
use crate::Result;

/// A saved script as stored: the text is sealed by the vault (scripts can contain passwords).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredScript {
	pub info: ScriptInfo,
	pub sealed_text: SealedSecret,
}

/// How much one user may keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptQuota {
	pub scripts: usize,
	pub bytes: u64,
}

impl Default for ScriptQuota {
	fn default() -> Self {
		Self {
			scripts: MAX_SCRIPTS,
			bytes: MAX_SCRIPTS_BYTES,
		}
	}
}

/// Scripts users saved, private to each user. Paths are unique per user by [`ScriptPath::key`].
#[async_trait]
pub trait ScriptStore: Send + Sync {
	/// The user's scripts (no texts), by path key.
	async fn list(&self, user: UserId) -> Result<Vec<ScriptInfo>>;
	async fn get(&self, user: UserId, id: Id) -> Result<Option<StoredScript>>;
	/// The user's script with `path`'s key.
	async fn find(&self, user: UserId, path: &ScriptPath) -> Result<Option<ScriptInfo>>;
	/// Adds the script, or replaces the user's script with its id — in one step with the quota check, so saves at
	/// the same moment can't overshoot it. `Ok(false)`: refused, the user's other scripts plus this one would exceed
	/// `quota`.
	///
	/// # Errors
	/// [`Error::Conflict`](crate::Error::Conflict) when another of the user's scripts has its path.
	async fn put(&self, user: UserId, script: &StoredScript, quota: ScriptQuota) -> Result<bool>;
	/// Moves a script to another path.
	///
	/// # Errors
	/// [`Error::NotFound`](crate::Error::NotFound) for an unknown id; [`Error::Conflict`](crate::Error::Conflict) when
	/// the path is taken.
	async fn rename(&self, user: UserId, id: Id, path: &ScriptPath, at: Timestamp) -> Result<()>;
	/// # Errors
	/// [`Error::NotFound`](crate::Error::NotFound) for an unknown id.
	async fn delete(&self, user: UserId, id: Id) -> Result<()>;
}
