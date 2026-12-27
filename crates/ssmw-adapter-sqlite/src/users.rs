use async_trait::async_trait;
use rusqlite::{Connection, OptionalExtension, Row, params};
use ssmw_application::ports::{KnownAs, StoredUser, UserStore};
use ssmw_application::{Error, Result};
use ssmw_domain::identity::{Role, User, Username};
use ssmw_domain::{Timestamp, UserId};

use crate::{SqliteStore, storage};

fn role_text(role: Role) -> &'static str {
	match role {
		Role::Reader => "reader",
		Role::Operator => "operator",
		Role::Admin => "admin",
	}
}

pub(crate) fn parse_role(text: &str) -> Result<Role> {
	Ok(match text {
		"reader" => Role::Reader,
		"operator" => Role::Operator,
		"admin" => Role::Admin,
		other => return Err(Error::Storage(format!("unknown role `{other}`"))),
	})
}

const COLUMNS: &str = "id, username, display_name, role, disabled, password_hash";

fn read(row: &Row<'_>) -> rusqlite::Result<(String, String, String, String, bool, String)> {
	Ok((
		row.get(0)?,
		row.get(1)?,
		row.get(2)?,
		row.get(3)?,
		row.get(4)?,
		row.get(5)?,
	))
}

fn to_stored(raw: (String, String, String, String, bool, String)) -> Result<StoredUser> {
	let (id, username, display_name, role, disabled, password_hash) = raw;
	Ok(StoredUser {
		user: User {
			id: id.parse().map_err(|_| Error::Storage("bad user id".into()))?,
			username: Username::new(&username).map_err(|e| Error::Storage(e.to_string()))?,
			display_name,
			role: parse_role(&role)?,
			disabled,
		},
		password_hash,
	})
}

fn insert(c: &Connection, user: &User, password_hash: &str, now: Timestamp) -> Result<()> {
	c.execute(
		"INSERT INTO users (id, username, display_name, role, disabled, password_hash, created_at)
		 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
		params![
			user.id.to_string(),
			user.username.as_str(),
			user.display_name,
			role_text(user.role),
			user.disabled,
			password_hash,
			now.0
		],
	)
	.map_err(storage)
	.map_err(|e| {
		if matches!(e, Error::Conflict(_)) {
			Error::Conflict("user name is taken".into())
		} else {
			e
		}
	})?;
	Ok(())
}

#[async_trait]
impl UserStore for SqliteStore {
	async fn count(&self) -> Result<u64> {
		self
			.run(|c| {
				c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0))
					.map_err(storage)
			})
			.await
			.map(|n| u64::try_from(n).unwrap_or_default())
	}

	async fn create(&self, user: &User, password_hash: &str, now: Timestamp) -> Result<()> {
		let user = user.clone();
		let hash = password_hash.to_owned();
		self.run(move |c| insert(c, &user, &hash, now)).await
	}

	async fn create_known(&self, user: &User, known: &KnownAs, now: Timestamp) -> Result<()> {
		let (user, known) = (user.clone(), known.clone());
		self
			.run(move |c| {
				let tx = c.transaction().map_err(storage)?;
				insert(&tx, &user, "!", now)?;
				tx.execute(
					"INSERT INTO known_users (issuer, subject, user_id) VALUES (?1, ?2, ?3)",
					params![known.issuer, known.subject, user.id.to_string()],
				)
				.map_err(storage)?;
				tx.commit().map_err(storage)
			})
			.await
	}

	async fn find_known(&self, known: &KnownAs) -> Result<Option<User>> {
		let known = known.clone();
		let raw = self
			.run(move |c| {
				c.query_row(
					&format!(
						"SELECT {COLUMNS} FROM users
						 WHERE id = (SELECT user_id FROM known_users WHERE issuer = ?1 AND subject = ?2)"
					),
					[known.issuer, known.subject],
					read,
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		Ok(raw.map(to_stored).transpose()?.map(|s| s.user))
	}

	async fn find_by_username(&self, username: &Username) -> Result<Option<StoredUser>> {
		let name = username.as_str().to_owned();
		let raw = self
			.run(move |c| {
				c.query_row(
					&format!("SELECT {COLUMNS} FROM users WHERE username = ?1"),
					[name],
					read,
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		raw.map(to_stored).transpose()
	}

	async fn get(&self, id: UserId) -> Result<Option<User>> {
		let raw = self
			.run(move |c| {
				c.query_row(
					&format!("SELECT {COLUMNS} FROM users WHERE id = ?1"),
					[id.to_string()],
					read,
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		Ok(raw.map(to_stored).transpose()?.map(|s| s.user))
	}

	async fn list(&self) -> Result<Vec<User>> {
		let rows = self
			.run(|c| {
				let mut stmt = c
					.prepare(&format!("SELECT {COLUMNS} FROM users ORDER BY username"))
					.map_err(storage)?;
				let rows = stmt
					.query_map([], read)
					.map_err(storage)?
					.collect::<rusqlite::Result<Vec<_>>>();
				rows.map_err(storage)
			})
			.await?;
		rows.into_iter().map(|r| to_stored(r).map(|s| s.user)).collect()
	}

	async fn update(&self, user: &User) -> Result<()> {
		let user = user.clone();
		let changed = self
			.run(move |c| {
				c.execute(
					"UPDATE users SET display_name = ?2, role = ?3, disabled = ?4 WHERE id = ?1",
					params![
						user.id.to_string(),
						user.display_name,
						role_text(user.role),
						user.disabled
					],
				)
				.map_err(storage)
			})
			.await?;
		if changed == 0 { Err(Error::NotFound) } else { Ok(()) }
	}

	async fn rename(&self, id: UserId, username: &Username) -> Result<()> {
		let name = username.as_str().to_owned();
		let changed = self
			.run(move |c| {
				c.execute(
					"UPDATE users SET username = ?2 WHERE id = ?1",
					params![id.to_string(), name],
				)
				.map_err(storage)
				.map_err(|e| {
					if matches!(e, Error::Conflict(_)) {
						Error::Conflict("user name is taken".into())
					} else {
						e
					}
				})
			})
			.await?;
		if changed == 0 { Err(Error::NotFound) } else { Ok(()) }
	}

	async fn set_password_hash(&self, id: UserId, password_hash: &str) -> Result<()> {
		let hash = password_hash.to_owned();
		let changed = self
			.run(move |c| {
				c.execute(
					"UPDATE users SET password_hash = ?2 WHERE id = ?1",
					params![id.to_string(), hash],
				)
				.map_err(storage)
			})
			.await?;
		if changed == 0 { Err(Error::NotFound) } else { Ok(()) }
	}

	async fn remove(&self, id: UserId) -> Result<()> {
		let changed = self
			.run(move |c| {
				c.execute("DELETE FROM users WHERE id = ?1", [id.to_string()])
					.map_err(storage)
			})
			.await?;
		if changed == 0 { Err(Error::NotFound) } else { Ok(()) }
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Id;

	use super::*;

	pub(crate) fn user(n: u128, name: &str, role: Role) -> User {
		User {
			id: UserId(Id::from_u128(n)),
			username: Username::new(name).expect("username"),
			display_name: name.to_uppercase(),
			role,
			disabled: false,
		}
	}

	#[tokio::test]
	async fn create_find_update() {
		let store = SqliteStore::open_in_memory().expect("open");
		assert_eq!(store.count().await.expect("count"), 0);
		let alice = user(1, "alice", Role::Admin);
		store
			.create(&alice, "$argon2id$hash", Timestamp(1))
			.await
			.expect("create");
		assert!(matches!(
			store.create(&user(2, "ALICE", Role::Reader), "h", Timestamp(1)).await,
			Err(Error::Conflict(_))
		));

		let found = store
			.find_by_username(&Username::new("Alice").expect("u"))
			.await
			.expect("find")
			.expect("some");
		assert_eq!(found.user, alice);
		assert_eq!(found.password_hash, "$argon2id$hash");

		let mut changed = alice.clone();
		changed.role = Role::Operator;
		changed.disabled = true;
		store.update(&changed).await.expect("update");
		store.set_password_hash(alice.id, "new").await.expect("password");
		assert_eq!(store.get(alice.id).await.expect("get"), Some(changed));
		assert_eq!(store.list().await.expect("list").len(), 1);
		assert!(matches!(
			store.update(&user(9, "ghost", Role::Reader)).await,
			Err(Error::NotFound)
		));
	}

	#[tokio::test]
	async fn removing_a_user_takes_their_sessions() {
		use ssmw_application::ports::{Session, SessionStore};
		let store = SqliteStore::open_in_memory().expect("open");
		let bob = user(3, "bob", Role::Reader);
		UserStore::create(&store, &bob, "h", Timestamp(1))
			.await
			.expect("create");
		let token = [7_u8; 32];
		SessionStore::create(
			&store,
			&Session {
				token_hash: token,
				user: bob.id,
				created_at: Timestamp(1),
				last_seen_at: Timestamp(1),
				expires_at: Timestamp(i64::MAX),
			},
		)
		.await
		.expect("session");
		store.remove(bob.id).await.expect("remove");
		assert_eq!(UserStore::get(&store, bob.id).await.expect("get"), None);
		assert_eq!(SessionStore::get(&store, &token).await.expect("session"), None);
		assert!(matches!(store.remove(bob.id).await, Err(Error::NotFound)));
	}
}
