use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use ssmw_application::ports::{Session, SessionStore, TokenHash};
use ssmw_application::{Error, Result};
use ssmw_domain::{Timestamp, UserId};

use crate::{SqliteStore, storage};

#[async_trait]
impl SessionStore for SqliteStore {
	async fn create(&self, session: &Session) -> Result<()> {
		let s = session.clone();
		self
			.run(move |c| {
				c.execute(
					"INSERT INTO sessions (token_hash, user_id, created_at, last_seen_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
					params![
						s.token_hash.as_slice(),
						s.user.to_string(),
						s.created_at.0,
						s.last_seen_at.0,
						s.expires_at.0
					],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn get(&self, token_hash: &TokenHash) -> Result<Option<Session>> {
		let hash = *token_hash;
		let row = self
			.run(move |c| {
				c.query_row(
					"SELECT user_id, created_at, last_seen_at, expires_at FROM sessions WHERE token_hash = ?1",
					[hash.as_slice()],
					|r| {
						Ok((
							r.get::<_, String>(0)?,
							r.get::<_, i64>(1)?,
							r.get::<_, i64>(2)?,
							r.get::<_, i64>(3)?,
						))
					},
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		row
			.map(|(user, created, seen, expires)| {
				Ok(Session {
					token_hash: hash,
					user: user
						.parse::<UserId>()
						.map_err(|_| Error::Storage("bad user id".into()))?,
					created_at: Timestamp(created),
					last_seen_at: Timestamp(seen),
					expires_at: Timestamp(expires),
				})
			})
			.transpose()
	}

	async fn touch(&self, token_hash: &TokenHash, now: Timestamp) -> Result<()> {
		let hash = *token_hash;
		self
			.run(move |c| {
				c.execute(
					"UPDATE sessions SET last_seen_at = ?2 WHERE token_hash = ?1",
					params![hash.as_slice(), now.0],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn delete(&self, token_hash: &TokenHash) -> Result<()> {
		let hash = *token_hash;
		self
			.run(move |c| {
				c.execute("DELETE FROM sessions WHERE token_hash = ?1", [hash.as_slice()])
					.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn delete_for_user(&self, user: UserId) -> Result<()> {
		self
			.run(move |c| {
				c.execute("DELETE FROM sessions WHERE user_id = ?1", [user.to_string()])
					.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn delete_others(&self, user: UserId, keep: &TokenHash) -> Result<()> {
		let keep = *keep;
		self
			.run(move |c| {
				c.execute(
					"DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2",
					params![user.to_string(), keep.as_slice()],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn delete_expired(&self, now: Timestamp, idle_cutoff: Timestamp) -> Result<u64> {
		self
			.run(move |c| {
				c.execute(
					"DELETE FROM sessions WHERE expires_at <= ?1 OR last_seen_at <= ?2",
					params![now.0, idle_cutoff.0],
				)
				.map(|n| n as u64)
				.map_err(storage)
			})
			.await
	}
}

#[cfg(test)]
mod tests {
	use ssmw_application::ports::UserStore;
	use ssmw_domain::Id;
	use ssmw_domain::identity::{Role, User, Username};

	use super::*;

	#[tokio::test]
	async fn session_lifecycle() {
		let store = SqliteStore::open_in_memory().expect("open");
		let user = User {
			id: UserId(Id::from_u128(7)),
			username: Username::new("u").expect("u"),
			display_name: "U".into(),
			role: Role::Reader,
			disabled: false,
		};
		UserStore::create(&store, &user, "h", Timestamp(0)).await.expect("user");
		let s = Session {
			token_hash: [3; 32],
			user: user.id,
			created_at: Timestamp(10),
			last_seen_at: Timestamp(10),
			expires_at: Timestamp(1_000),
		};
		SessionStore::create(&store, &s).await.expect("create");
		assert_eq!(SessionStore::get(&store, &[3; 32]).await.expect("get"), Some(s.clone()));
		store.touch(&[3; 32], Timestamp(50)).await.expect("touch");
		assert_eq!(
			SessionStore::get(&store, &[3; 32])
				.await
				.expect("get")
				.map(|x| x.last_seen_at),
			Some(Timestamp(50))
		);
		assert_eq!(
			store
				.delete_expired(Timestamp(100), Timestamp(40))
				.await
				.expect("purge"),
			0
		);
		assert_eq!(
			store
				.delete_expired(Timestamp(100), Timestamp(60))
				.await
				.expect("purge"),
			1
		);
		assert!(SessionStore::get(&store, &[3; 32]).await.expect("get").is_none());
	}
}
