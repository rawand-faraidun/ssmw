//! Each user's settings.

use async_trait::async_trait;
use ssmw_domain::settings::UserSettings;
use ssmw_domain::{Timestamp, UserId};

use crate::Result;

#[async_trait]
pub trait SettingsStore: Send + Sync {
	/// The user's settings, or `None` when they never saved any.
	async fn settings(&self, user: UserId) -> Result<Option<UserSettings>>;
	/// Replaces the user's settings.
	async fn save_settings(&self, user: UserId, settings: &UserSettings, at: Timestamp) -> Result<()>;
}
