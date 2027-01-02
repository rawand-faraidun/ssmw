use async_trait::async_trait;
use rusqlite::{OptionalExtension, Row, params};
use ssmw_application::ports::{HISTORY_LIMIT, QueryHistory, SealedSecret, StoredHistory};
use ssmw_application::{Error, Result};
use ssmw_domain::{Id, RegistrationId, Timestamp, UserId};

use crate::{SqliteStore, storage};

const COLUMNS: &str =
	"id, server_id, server_name, database_name, sealed_text, started_at, elapsed_ms, errors, cancelled";

type Raw = (String, String, String, String, Vec<u8>, i64, i64, u32, bool);

fn raw(r: &Row<'_>) -> rusqlite::Result<Raw> {
	Ok((
		r.get(0)?,
		r.get(1)?,
		r.get(2)?,
		r.get(3)?,
		r.get(4)?,
		r.get(5)?,
		r.get(6)?,
		r.get(7)?,
		r.get(8)?,
	))
}

fn entry(
	(id, server, server_name, database, sealed, started, elapsed, errors, cancelled): Raw,
) -> Result<StoredHistory> {
	let bad = |what: &str| Error::Storage(format!("bad {what} in query history"));
	Ok(StoredHistory {
		id: id.parse::<Id>().map_err(|_| bad("id"))?,
		server: server.parse::<RegistrationId>().map_err(|_| bad("server id"))?,
		server_name,
		database,
		sealed_text: SealedSecret(sealed),
		started_at: Timestamp(started),
		elapsed_ms: u64::try_from(elapsed).unwrap_or(0),
		errors,
		cancelled,
	})
}

#[async_trait]
impl QueryHistory for SqliteStore {
	async fn record(&self, user: UserId, e: &StoredHistory) -> Result<()> {
		let e = e.clone();
		self
			.run(move |c| {
				let tx = c.transaction().map_err(storage)?;
				tx.execute(
					&format!("INSERT INTO query_history (user_id, {COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"),
					params![
						user.to_string(),
						e.id.to_string(),
						e.server.to_string(),
						e.server_name,
						e.database,
						e.sealed_text.0,
						e.started_at.0,
						i64::try_from(e.elapsed_ms).unwrap_or(i64::MAX),
						e.errors,
						e.cancelled,
					],
				)
				.map_err(storage)?;
				tx.execute(
					"DELETE FROM query_history WHERE user_id = ?1 AND seq <= (SELECT seq FROM query_history WHERE user_id = ?1 \
				 ORDER BY seq DESC LIMIT 1 OFFSET ?2)",
					params![user.to_string(), HISTORY_LIMIT],
				)
				.map_err(storage)?;
				tx.commit().map_err(storage)
			})
			.await
	}

	async fn all(&self, user: UserId) -> Result<Vec<StoredHistory>> {
		let rows = self
			.run(move |c| {
				let mut stmt = c
					.prepare(&format!(
						"SELECT {COLUMNS} FROM query_history WHERE user_id = ?1 ORDER BY seq DESC LIMIT ?2"
					))
					.map_err(storage)?;
				let rows = stmt
					.query_map(params![user.to_string(), HISTORY_LIMIT], raw)
					.map_err(storage)?
					.collect::<Result<Vec<_>, _>>()
					.map_err(storage)?;
				Ok(rows)
			})
			.await?;
		rows.into_iter().map(entry).collect()
	}

	async fn get(&self, user: UserId, id: Id) -> Result<Option<StoredHistory>> {
		let row = self
			.run(move |c| {
				c.query_row(
					&format!("SELECT {COLUMNS} FROM query_history WHERE user_id = ?1 AND id = ?2"),
					params![user.to_string(), id.to_string()],
					raw,
				)
				.optional()
				.map_err(storage)
			})
			.await?;
		row.map(entry).transpose()
	}

	async fn clear(&self, user: UserId) -> Result<()> {
		self
			.run(move |c| {
				c.execute("DELETE FROM query_history WHERE user_id = ?1", [user.to_string()])
					.map_err(storage)?;
				// Also overwrite the copies in the write-ahead log.
				c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
					.optional()
					.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn purge(&self) -> Result<()> {
		self
			.run(move |c| {
				c.execute("DELETE FROM query_history", []).map_err(storage)?;
				c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
					.optional()
					.map_err(storage)?;
				Ok(())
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

	fn stored(n: u128, sealed: &[u8]) -> StoredHistory {
		StoredHistory {
			id: Id::from_u128(n),
			server: RegistrationId(Id::from_u128(7)),
			server_name: "sql01".into(),
			database: "master".into(),
			sealed_text: SealedSecret(sealed.to_vec()),
			started_at: Timestamp(1),
			elapsed_ms: 12,
			errors: 0,
			cancelled: false,
		}
	}

	#[tokio::test]
	async fn newest_first_private_and_clearable() {
		let store = SqliteStore::open_in_memory().expect("open");
		let alice = add_user(&store, 1, "alice").await;
		let bob = add_user(&store, 2, "bob").await;
		store.record(alice, &stored(10, b"one")).await.expect("record");
		store.record(alice, &stored(11, b"two")).await.expect("record");
		store.record(bob, &stored(12, b"bob's")).await.expect("record");

		let all = QueryHistory::all(&store, alice).await.expect("all");
		assert_eq!(all, vec![stored(11, b"two"), stored(10, b"one")]);
		assert_eq!(
			QueryHistory::get(&store, alice, Id::from_u128(11)).await.expect("get"),
			Some(stored(11, b"two"))
		);
		assert_eq!(
			QueryHistory::get(&store, alice, Id::from_u128(12))
				.await
				.expect("other user's"),
			None
		);

		store.clear(alice).await.expect("clear");
		assert_eq!(QueryHistory::all(&store, alice).await.expect("all"), []);
		assert_eq!(QueryHistory::all(&store, bob).await.expect("all").len(), 1);
		store.purge().await.expect("purge");
		assert_eq!(QueryHistory::all(&store, bob).await.expect("all"), []);
	}

	#[tokio::test]
	async fn keeps_only_the_newest_entries() {
		let store = SqliteStore::open_in_memory().expect("open");
		let alice = add_user(&store, 1, "alice").await;
		for i in 0..u128::from(HISTORY_LIMIT + 3) {
			store.record(alice, &stored(100 + i, b"x")).await.expect("record");
		}
		let all = QueryHistory::all(&store, alice).await.expect("all");
		assert_eq!(all.len(), HISTORY_LIMIT as usize);
		assert_eq!(all[0].id, Id::from_u128(100 + u128::from(HISTORY_LIMIT) + 2));
	}
}
