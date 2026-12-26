//! Each user's settings, kept by SSMW so they follow the user from browser to browser. Every signed-in user has
//! their own; no permission is needed to read or change them.

use std::sync::Arc;

use ssmw_domain::settings::UserSettings;

use crate::Result;
use crate::ports::{Clock, SettingsStore};
use crate::scope::CallScope;

pub struct Settings {
	store: Arc<dyn SettingsStore>,
	clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for Settings {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Settings")
	}
}

impl Settings {
	pub fn new(store: Arc<dyn SettingsStore>, clock: Arc<dyn Clock>) -> Self {
		Self { store, clock }
	}

	/// The user's settings; the defaults until they save some.
	pub async fn get(&self, scope: &CallScope<'_>) -> Result<UserSettings> {
		let stored = self.store.settings(scope.workspace.user.id).await?;
		Ok(stored.unwrap_or_default().normalized())
	}

	/// Saves the user's settings, numbers brought into range.
	pub async fn save(&self, scope: &CallScope<'_>, settings: UserSettings) -> Result<UserSettings> {
		let settings = settings.normalized();
		self
			.store
			.save_settings(scope.workspace.user.id, &settings, self.clock.now())
			.await?;
		Ok(settings)
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::identity::Role;
	use ssmw_domain::settings::Theme;
	use tokio_util::sync::CancellationToken;

	use super::*;
	use crate::scope::testing::tab;
	use crate::testing::{MemSettings, TestClock};

	#[tokio::test]
	async fn defaults_until_saved_then_the_saved_copy() {
		let settings = Settings::new(Arc::new(MemSettings::default()), Arc::new(TestClock::default()));
		// Readers too: settings are no permission.
		let (workspace, _) = tab(Role::Reader).await;
		let cancel = CancellationToken::new();
		let scope = CallScope::new(&workspace, &cancel);
		assert_eq!(settings.get(&scope).await.expect("get"), UserSettings::default());

		let mine = UserSettings {
			theme: Theme::Dark,
			max_rows: 0,
			..UserSettings::default()
		};
		let saved = settings.save(&scope, mine).await.expect("save");
		assert_eq!(saved.max_rows, 1, "normalized");
		assert_eq!(saved.theme, Theme::Dark);
		assert_eq!(settings.get(&scope).await.expect("get"), saved);
	}
}
