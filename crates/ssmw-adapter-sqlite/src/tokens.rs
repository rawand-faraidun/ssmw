use async_trait::async_trait;
use rusqlite::{OptionalExtension, Row, params};
use ssmw_application::ports::{TokenHash, TokenStore};
use ssmw_application::{Error, Result};
use ssmw_domain::identity::ApiToken;
use ssmw_domain::{ApiTokenId, Timestamp, UserId};

use crate::{SqliteStore, storage};

const COLUMNS: &str = "id, name, reads_only, created_at, expires_at, last_used_at";

type Raw = (String, String, bool, i64, i64, Option<i64>);

fn read(r: &Row<'_>) -> rusqlite::Result<Raw> {
	Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
}

fn token((id, name, reads_only, created, expires, used): Raw) -> Result<ApiToken> {
	Ok(ApiToken {
		id: id.parse().map_err(|_| Error::Storage("bad token id".into()))?,
		name,
		reads_only,
		created_at: Timestamp(created),
		expires_at: Timestamp(expires),
		last_used_at: used.map(Timestamp),
	})
}

#[async_trait]
impl TokenStore for SqliteStore {
	async fn add_token(&self, user: UserId, token: &ApiToken, hash: &TokenHash) -> Result<()> {
		let (t, hash) = (token.clone(), *hash);
		self
			.run(move |c| {
				c.execute(
					"INSERT INTO api_tokens (id, user_id, name, token_hash, reads_only, created_at, expires_at)
					 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
					params![
						t.id.to_string(),
						user.to_string(),
						t.name,
						hash.as_slice(),
						t.reads_only,
						t.created_at.0,
						t.expires_at.0
					],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn tokens(&self, user: UserId) -> Result<Vec<ApiToken>> {
		let rows = self
			.run(move |c| {
				let mut stmt = c
					.prepare(&format!(
						"SELECT {COLUMNS} FROM api_tokens WHERE user_id = ?1 ORDER BY created_at DESC, id"
					))
					.map_err(storage)?;
				let rows = stmt
					.query_map([user.to_string()], read)
					.map_err(storage)?
					.collect::<rusqlite::Result<Vec<_>>>();
				rows.map_err(storage)
			})
			.await?;
		rows.into_iter().map(token).collect()
	}

	async fn find_token(&self, hash: &TokenHash) -> Result<Option<(UserId, ApiToken)>> {
		let hash = *hash;
		let found = self
			.run(move |c| {
				c.query_row(
					&format!("SELECT {COLUMNS}, user_id FROM api_tokens WHERE token_hash = ?1"),
					[hash.as_slice()],
					|r| Ok((read(r)?, r.get::<_, String>(6)?)),
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		found
			.map(|(raw, user)| {
				let user = user.parse().map_err(|_| Error::Storage("bad user id".into()))?;
				Ok((user, token(raw)?))
			})
			.transpose()
	}

	async fn token_used(&self, id: ApiTokenId, now: Timestamp) -> Result<()> {
		self
			.run(move |c| {
				c.execute(
					"UPDATE api_tokens SET last_used_at = ?2 WHERE id = ?1",
					params![id.to_string(), now.0],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn remove_token(&self, user: UserId, id: ApiTokenId) -> Result<bool> {
		self
			.run(move |c| {
				c.execute(
					"DELETE FROM api_tokens WHERE id = ?1 AND user_id = ?2",
					[id.to_string(), user.to_string()],
				)
				.map(|n| n > 0)
				.map_err(storage)
			})
			.await
	}

	async fn remove_tokens(&self, user: UserId) -> Result<()> {
		self
			.run(move |c| {
				c.execute("DELETE FROM api_tokens WHERE user_id = ?1", [user.to_string()])
					.map_err(storage)?;
				Ok(())
			})
			.await
	}
}

#[cfg(test)]
mod tests {
	use ssmw_application::ports::{KnownAs, UserStore};
	use ssmw_domain::Id;
	use ssmw_domain::identity::{Role, User, Username};

	use super::*;

	#[tokio::test]
	async fn tokens_and_known_people_go_with_their_user() {
		let store = SqliteStore::open_in_memory().expect("open");
		let ana = User {
			id: UserId(Id::from_u128(1)),
			username: Username::new("ana").expect("name"),
			display_name: "Ana".into(),
			role: Role::Reader,
			disabled: false,
		};
		let known = KnownAs {
			issuer: "https://id.example.com".into(),
			subject: "42".into(),
		};
		store.create_known(&ana, &known, Timestamp(1)).await.expect("create");
		assert_eq!(store.find_known(&known).await.expect("find"), Some(ana.clone()));
		let other = KnownAs {
			issuer: "https://other.example.com".into(),
			..known.clone()
		};
		assert_eq!(store.find_known(&other).await.expect("find"), None);

		let made = ApiToken {
			id: ApiTokenId(Id::from_u128(7)),
			name: "nightly".into(),
			reads_only: true,
			created_at: Timestamp(1),
			expires_at: Timestamp(9),
			last_used_at: None,
		};
		store.add_token(ana.id, &made, &[1; 32]).await.expect("add");
		store.token_used(made.id, Timestamp(5)).await.expect("used");
		let used = ApiToken {
			last_used_at: Some(Timestamp(5)),
			..made.clone()
		};
		assert_eq!(store.tokens(ana.id).await.expect("list"), std::slice::from_ref(&used));
		assert_eq!(store.find_token(&[1; 32]).await.expect("find"), Some((ana.id, used)));
		assert_eq!(store.find_token(&[2; 32]).await.expect("find"), None);
		assert!(
			!store
				.remove_token(UserId(Id::from_u128(2)), made.id)
				.await
				.expect("not theirs")
		);

		store.remove(ana.id).await.expect("remove");
		assert_eq!(store.find_token(&[1; 32]).await.expect("find"), None);
		assert_eq!(store.find_known(&known).await.expect("find"), None);
	}
}
