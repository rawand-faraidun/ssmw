use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use ssmw_application::ports::SettingsStore;
use ssmw_application::{Error, Result};
use ssmw_domain::settings::UserSettings;
use ssmw_domain::{Timestamp, UserId};

use crate::{SqliteStore, storage};

#[async_trait]
impl SettingsStore for SqliteStore {
	async fn settings(&self, user: UserId) -> Result<Option<UserSettings>> {
		let json = self
			.run(move |c| {
				c.query_row(
					"SELECT settings FROM user_settings WHERE user_id = ?1",
					[user.to_string()],
					|r| r.get::<_, String>(0),
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		// Unknown fields (from a newer build) are skipped, missing ones get their default; a copy that can't be read
		// at all falls back to the defaults rather than locking the user out of their settings.
		Ok(json.map(|j| serde_json::from_str(&j).unwrap_or_default()))
	}

	async fn save_settings(&self, user: UserId, settings: &UserSettings, at: Timestamp) -> Result<()> {
		let json = serde_json::to_string(settings).map_err(|e| Error::Storage(format!("settings: {e}")))?;
		self
			.run(move |c| {
				c.execute(
					"INSERT INTO user_settings (user_id, settings, updated_at) VALUES (?1, ?2, ?3) \
					 ON CONFLICT (user_id) DO UPDATE SET settings = excluded.settings, updated_at = excluded.updated_at",
					params![user.to_string(), json, at.0],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}
}

#[cfg(test)]
mod tests {
	use ssmw_application::ports::UserStore;
	use ssmw_domain::Id;
	use ssmw_domain::identity::{Role, User, Username};
	use ssmw_domain::settings::Theme;

	use super::*;

	#[test]
	fn older_stored_copies_get_defaults_for_new_fields() {
		// Fields missing at the top and inside the query options (a copy written by an older build).
		let old: UserSettings =
			serde_json::from_str(r#"{"theme":"Dark","query_options":{"nocount":true}}"#).expect("parse");
		assert_eq!(old.theme, Theme::Dark);
		assert!(old.query_options.nocount);
		assert_eq!(
			old.query_options.textsize,
			ssmw_domain::query::QueryOptions::default().textsize
		);
		assert_eq!(old.max_rows, ssmw_domain::settings::DEFAULT_MAX_ROWS);
	}

	#[tokio::test]
	async fn per_user_replaced_and_gone_with_the_user() {
		let store = SqliteStore::open_in_memory().expect("open");
		let user = User {
			id: UserId(Id::from_u128(1)),
			username: Username::new("alice").expect("username"),
			display_name: "alice".into(),
			role: Role::Reader,
			disabled: false,
		};
		store.create(&user, "h", Timestamp(1)).await.expect("user");
		assert_eq!(store.settings(user.id).await.expect("get"), None);

		let mut mine = UserSettings {
			theme: Theme::Dark,
			..UserSettings::default()
		};
		store.save_settings(user.id, &mine, Timestamp(2)).await.expect("save");
		mine.hold_writes_on_production = true;
		store
			.save_settings(user.id, &mine, Timestamp(3))
			.await
			.expect("replace");
		assert_eq!(store.settings(user.id).await.expect("get"), Some(mine));
		assert_eq!(store.settings(UserId(Id::from_u128(2))).await.expect("get"), None);

		let left: i64 = store
			.run(|c| {
				c.execute("DELETE FROM users", []).map_err(storage)?;
				c.query_row("SELECT COUNT(*) FROM user_settings", [], |r| r.get(0))
					.map_err(storage)
			})
			.await
			.expect("count");
		assert_eq!(left, 0);
	}
}
