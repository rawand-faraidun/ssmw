use async_trait::async_trait;
use rusqlite::{OptionalExtension, Row, params};
use ssmw_application::ports::{ScriptQuota, ScriptStore, SealedSecret, StoredScript};
use ssmw_application::{Error, Result};
use ssmw_domain::scripts::{ScriptInfo, ScriptPath};
use ssmw_domain::{Id, Timestamp, UserId};

use crate::{SqliteStore, storage};

type Raw = (String, String, i64, i64);

fn raw(r: &Row<'_>) -> rusqlite::Result<Raw> {
	Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
}

fn info((id, path, size, updated): Raw) -> Result<ScriptInfo> {
	let bad = |what: &str| Error::Storage(format!("bad {what} in saved scripts"));
	Ok(ScriptInfo {
		id: id.parse::<Id>().map_err(|_| bad("id"))?,
		path: ScriptPath::new(&path).map_err(|_| bad("path"))?,
		size: u32::try_from(size).unwrap_or(u32::MAX),
		updated_at: Timestamp(updated),
	})
}

/// A unique-path violation, said in the user's terms.
fn taken(path: &ScriptPath) -> impl Fn(rusqlite::Error) -> Error + '_ {
	move |e| match storage(e) {
		Error::Conflict(_) => Error::Conflict(format!("a script named {path} already exists")),
		other => other,
	}
}

#[async_trait]
impl ScriptStore for SqliteStore {
	async fn list(&self, user: UserId) -> Result<Vec<ScriptInfo>> {
		let rows = self
			.run(move |c| {
				let mut stmt = c
					.prepare("SELECT id, path, size, updated_at FROM saved_scripts WHERE user_id = ?1 ORDER BY path_key")
					.map_err(storage)?;
				let rows = stmt
					.query_map([user.to_string()], raw)
					.map_err(storage)?
					.collect::<Result<Vec<_>, _>>()
					.map_err(storage)?;
				Ok(rows)
			})
			.await?;
		rows.into_iter().map(info).collect()
	}

	async fn get(&self, user: UserId, id: Id) -> Result<Option<StoredScript>> {
		let row = self
			.run(move |c| {
				c.query_row(
					"SELECT id, path, size, updated_at, sealed_text FROM saved_scripts WHERE user_id = ?1 AND id = ?2",
					params![user.to_string(), id.to_string()],
					|r| Ok((raw(r)?, r.get::<_, Vec<u8>>(4)?)),
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		row
			.map(|(r, sealed)| {
				Ok(StoredScript {
					info: info(r)?,
					sealed_text: SealedSecret(sealed),
				})
			})
			.transpose()
	}

	async fn find(&self, user: UserId, path: &ScriptPath) -> Result<Option<ScriptInfo>> {
		let key = path.key();
		let row = self
			.run(move |c| {
				c.query_row(
					"SELECT id, path, size, updated_at FROM saved_scripts WHERE user_id = ?1 AND path_key = ?2",
					params![user.to_string(), key],
					raw,
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		row.map(info).transpose()
	}

	async fn put(&self, user: UserId, script: &StoredScript, quota: ScriptQuota) -> Result<bool> {
		let script = script.clone();
		self
			.run(move |c| {
				// One statement: the quota is checked against the user's other scripts as the row goes in, so saves at
				// the same moment can't overshoot it. The update only takes the user's own row.
				let changed = c
					.execute(
						"INSERT INTO saved_scripts (id, user_id, path, path_key, sealed_text, size, updated_at) \
						 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7 \
						 WHERE (SELECT COUNT(*) FROM saved_scripts WHERE user_id = ?2 AND id <> ?1) < ?8 \
						 AND (SELECT COALESCE(SUM(size), 0) FROM saved_scripts WHERE user_id = ?2 AND id <> ?1) + ?6 <= ?9 \
						 ON CONFLICT (id) DO UPDATE SET path = excluded.path, path_key = excluded.path_key, \
						 sealed_text = excluded.sealed_text, size = excluded.size, updated_at = excluded.updated_at \
						 WHERE saved_scripts.user_id = excluded.user_id",
						params![
							script.info.id.to_string(),
							user.to_string(),
							script.info.path.as_str(),
							script.info.path.key(),
							script.sealed_text.0,
							script.info.size,
							script.info.updated_at.0,
							i64::try_from(quota.scripts).unwrap_or(i64::MAX),
							i64::try_from(quota.bytes).unwrap_or(i64::MAX),
						],
					)
					.map_err(taken(&script.info.path))?;
				// Nothing written: over the quota (or the id is another user's: ids are random, never in practice).
				Ok(changed > 0)
			})
			.await
	}

	async fn rename(&self, user: UserId, id: Id, path: &ScriptPath, at: Timestamp) -> Result<()> {
		let path = path.clone();
		self
			.run(move |c| {
				let changed = c
					.execute(
						"UPDATE saved_scripts SET path = ?3, path_key = ?4, updated_at = ?5 WHERE user_id = ?1 AND id = ?2",
						params![user.to_string(), id.to_string(), path.as_str(), path.key(), at.0],
					)
					.map_err(taken(&path))?;
				if changed == 0 { Err(Error::NotFound) } else { Ok(()) }
			})
			.await
	}

	async fn delete(&self, user: UserId, id: Id) -> Result<()> {
		self
			.run(move |c| {
				let changed = c
					.execute(
						"DELETE FROM saved_scripts WHERE user_id = ?1 AND id = ?2",
						params![user.to_string(), id.to_string()],
					)
					.map_err(storage)?;
				if changed == 0 { Err(Error::NotFound) } else { Ok(()) }
			})
			.await
	}
}

#[cfg(test)]
mod tests {
	use ssmw_application::ports::UserStore;
	use ssmw_domain::identity::{Role, User, Username};

	use super::*;

	async fn add_user(store: &SqliteStore, n: u128, name: &str) -> UserId {
		let user = User {
			id: UserId(Id::from_u128(n)),
			username: Username::new(name).expect("username"),
			display_name: name.into(),
			role: Role::Operator,
			disabled: false,
		};
		store.create(&user, "h", Timestamp(1)).await.expect("user");
		user.id
	}

	fn script(n: u128, path: &str, sealed: &[u8]) -> StoredScript {
		StoredScript {
			info: ScriptInfo {
				id: Id::from_u128(n),
				path: ScriptPath::new(path).expect("path"),
				size: u32::try_from(sealed.len()).expect("size"),
				updated_at: Timestamp(5),
			},
			sealed_text: SealedSecret(sealed.to_vec()),
		}
	}

	#[tokio::test]
	async fn private_unique_without_case_and_renamable() {
		let store = SqliteStore::open_in_memory().expect("open");
		let alice = add_user(&store, 1, "alice").await;
		let bob = add_user(&store, 2, "bob").await;
		store
			.put(alice, &script(10, "b/two", b"2"), ScriptQuota::default())
			.await
			.expect("put");
		store
			.put(alice, &script(11, "A/one", b"1"), ScriptQuota::default())
			.await
			.expect("put");
		store
			.put(bob, &script(12, "a/one", b"bob's"), ScriptQuota::default())
			.await
			.expect("other user, same path");

		let listed: Vec<String> = ScriptStore::list(&store, alice)
			.await
			.expect("list")
			.into_iter()
			.map(|i| i.path.into())
			.collect();
		assert_eq!(listed, ["A/one.sql", "b/two.sql"]);
		assert_eq!(ScriptStore::list(&store, alice).await.expect("list").len(), 2);
		assert_eq!(
			ScriptStore::get(&store, alice, Id::from_u128(11)).await.expect("get"),
			Some(script(11, "A/one", b"1"))
		);
		assert_eq!(
			ScriptStore::get(&store, alice, Id::from_u128(12)).await.expect("get"),
			None
		);
		let found = store
			.find(alice, &ScriptPath::new("a/ONE").expect("p"))
			.await
			.expect("find");
		assert_eq!(found.map(|i| i.id), Some(Id::from_u128(11)));

		// Same path in another case: refused; replacing by id: fine.
		let clash = store
			.put(alice, &script(13, "a/one", b"x"), ScriptQuota::default())
			.await;
		assert!(
			matches!(clash, Err(Error::Conflict(ref m)) if m.contains("a/one.sql")),
			"{clash:?}"
		);
		store
			.put(alice, &script(11, "A/one", b"new"), ScriptQuota::default())
			.await
			.expect("replace");
		// Another user's id can't be taken over.
		assert!(
			!store
				.put(alice, &script(12, "mine", b"x"), ScriptQuota::default())
				.await
				.expect("put")
		);

		let to = ScriptPath::new("B/TWO").expect("p");
		assert!(matches!(
			ScriptStore::rename(&store, alice, Id::from_u128(11), &to, Timestamp(9)).await,
			Err(Error::Conflict(_))
		));
		let to = ScriptPath::new("c/one").expect("p");
		ScriptStore::rename(&store, alice, Id::from_u128(11), &to, Timestamp(9))
			.await
			.expect("rename");
		assert!(matches!(
			ScriptStore::rename(&store, bob, Id::from_u128(11), &to, Timestamp(9)).await,
			Err(Error::NotFound)
		));

		assert!(matches!(
			store.delete(bob, Id::from_u128(11)).await,
			Err(Error::NotFound)
		));
		store.delete(alice, Id::from_u128(11)).await.expect("delete");
		assert_eq!(ScriptStore::list(&store, alice).await.expect("list").len(), 1);
		assert_eq!(ScriptStore::list(&store, bob).await.expect("list").len(), 1);
	}

	#[tokio::test]
	async fn quota_counts_the_other_scripts() {
		let store = SqliteStore::open_in_memory().expect("open");
		let alice = add_user(&store, 1, "alice").await;
		let quota = ScriptQuota { scripts: 2, bytes: 10 };
		assert!(store.put(alice, &script(1, "a", b"12345"), quota).await.expect("put"));
		assert!(store.put(alice, &script(2, "b", b"1234"), quota).await.expect("put"));
		// A third script, or more bytes than allowed: refused, nothing written.
		assert!(!store.put(alice, &script(3, "c", b"1"), quota).await.expect("put"));
		assert!(!store.put(alice, &script(2, "b", b"123456"), quota).await.expect("put"));
		assert_eq!(ScriptStore::list(&store, alice).await.expect("list").len(), 2);
		// Replacing within the quota is fine.
		assert!(store.put(alice, &script(2, "b", b"12345"), quota).await.expect("put"));
	}
}
