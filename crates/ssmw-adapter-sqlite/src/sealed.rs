//! Every sealed value, for a vault key rotation, and the key check.

use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use ssmw_application::Result;
use ssmw_application::ports::{SealedKind, SealedRecord, SealedSecret, SealedStore};

use crate::{SqliteStore, storage};

/// Where each kind lives: table, key column, owner (a login's owner is its server registration's).
const SOURCES: [(SealedKind, &str); 4] = [
	(
		SealedKind::LoginSecret,
		"SELECT r.owner_id, s.login_id, s.sealed FROM login_secrets AS s
			JOIN login_profiles AS l ON l.id = s.login_id
			JOIN server_registrations AS r ON r.id = l.registration_id",
	),
	(
		SealedKind::SavedScript,
		"SELECT user_id, id, sealed_text FROM saved_scripts",
	),
	(
		SealedKind::QueryHistory,
		"SELECT user_id, id, sealed_text FROM query_history",
	),
	(
		SealedKind::AuditStatement,
		"SELECT '', id, sealed_statement FROM audit_log WHERE sealed_statement IS NOT NULL",
	),
];

fn update_sql(kind: SealedKind) -> &'static str {
	match kind {
		SealedKind::LoginSecret => "UPDATE login_secrets SET sealed = ?2 WHERE login_id = ?1",
		SealedKind::SavedScript => "UPDATE saved_scripts SET sealed_text = ?2 WHERE id = ?1",
		SealedKind::QueryHistory => "UPDATE query_history SET sealed_text = ?2 WHERE id = ?1",
		SealedKind::AuditStatement => "UPDATE audit_log SET sealed_statement = ?2 WHERE id = ?1",
	}
}

fn reseal_now(c: &mut rusqlite::Connection, records: &[SealedRecord], check: SealedSecret) -> Result<()> {
	let tx = c
		.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
		.map_err(storage)?;
	// Every value must be in `records`: one added since they were read would stay sealed with the old key.
	for (kind, table, only) in [
		(SealedKind::LoginSecret, "login_secrets", ""),
		(SealedKind::SavedScript, "saved_scripts", ""),
		(SealedKind::QueryHistory, "query_history", ""),
		(
			SealedKind::AuditStatement,
			"audit_log",
			" WHERE sealed_statement IS NOT NULL",
		),
	] {
		let stored: i64 = tx
			.query_row(&format!("SELECT COUNT(*) FROM {table}{only}"), [], |r| r.get(0))
			.map_err(storage)?;
		let given = records.iter().filter(|r| r.kind == kind).count();
		if usize::try_from(stored).ok() != Some(given) {
			return Err(ssmw_application::Error::Storage(format!(
				"{table} changed during the rotation (is another SSMW running on this data?)"
			)));
		}
	}
	for record in records {
		let changed = tx
			.execute(update_sql(record.kind), params![record.id, record.sealed.0])
			.map_err(storage)?;
		if changed != 1 {
			return Err(ssmw_application::Error::Storage(format!(
				"a sealed value went missing during the rotation ({})",
				record.id
			)));
		}
	}
	tx.execute(
		"INSERT INTO vault_check (id, sealed) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET sealed = excluded.sealed",
		[check.0],
	)
	.map_err(storage)?;
	tx.commit().map_err(storage)
}

#[async_trait]
impl SealedStore for SqliteStore {
	async fn sealed_records(&self) -> Result<Vec<SealedRecord>> {
		self
			.run(|c| {
				let mut out = Vec::new();
				for (kind, sql) in SOURCES {
					let mut stmt = c.prepare(sql).map_err(storage)?;
					let rows = stmt
						.query_map([], |r| {
							Ok(SealedRecord {
								kind,
								owner: r.get(0)?,
								id: r.get(1)?,
								sealed: SealedSecret(r.get(2)?),
							})
						})
						.map_err(storage)?;
					for row in rows {
						out.push(row.map_err(storage)?);
					}
				}
				Ok(out)
			})
			.await
	}

	async fn reseal(&self, records: Vec<SealedRecord>, check: SealedSecret) -> Result<()> {
		self
			.run(move |c| {
				// A power cut after the key file is replaced must not roll this back: the commit is flushed (WAL
				// commits are not with `synchronous = NORMAL`), and nothing else writes in between.
				c.pragma_update(None, "synchronous", "FULL").map_err(storage)?;
				let result = reseal_now(c, &records, check);
				let _ = c.pragma_update(None, "synchronous", "NORMAL");
				result?;
				// Old ciphertext leaves the write-ahead log. Best effort: the commit above already holds.
				let _ = c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0));
				Ok(())
			})
			.await
	}

	async fn key_check(&self) -> Result<Option<SealedSecret>> {
		self
			.run(|c| {
				c.query_row("SELECT sealed FROM vault_check WHERE id = 1", [], |r| {
					r.get::<_, Vec<u8>>(0)
				})
				.optional()
				.map(|v| v.map(SealedSecret))
				.map_err(storage)
			})
			.await
	}

	async fn set_key_check(&self, check: SealedSecret) -> Result<()> {
		self
			.run(move |c| {
				c.execute(
					"INSERT INTO vault_check (id, sealed) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET sealed = excluded.sealed",
					[check.0],
				)
				.map(|_| ())
				.map_err(storage)
			})
			.await
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn sealed_values_are_listed_and_replaced_together() {
		let store = SqliteStore::open_in_memory().expect("open");
		store
			.run(|c| {
				c.execute_batch(
					"INSERT INTO users (id, username, display_name, role, password_hash, created_at)
						VALUES ('u1', 'a', 'A', 'admin', 'x', 0);
					INSERT INTO saved_scripts (id, user_id, path, path_key, sealed_text, size, updated_at)
						VALUES ('s1', 'u1', 'a.sql', 'a.sql', x'01', 1, 0);",
				)
				.map_err(storage)
			})
			.await
			.expect("rows");
		let records = store.sealed_records().await.expect("records");
		assert_eq!(records.len(), 1);
		assert_eq!(
			(records[0].kind, records[0].owner.as_str(), records[0].id.as_str()),
			(SealedKind::SavedScript, "u1", "s1")
		);
		assert_eq!(store.key_check().await.expect("check"), None);
		let resealed = vec![SealedRecord {
			sealed: SealedSecret(vec![2]),
			..records[0].clone()
		}];
		store.reseal(resealed, SealedSecret(vec![9])).await.expect("reseal");
		assert_eq!(
			store.sealed_records().await.expect("records")[0].sealed,
			SealedSecret(vec![2])
		);
		assert_eq!(store.key_check().await.expect("check"), Some(SealedSecret(vec![9])));
		// One that went missing: nothing is replaced.
		let gone = vec![
			SealedRecord {
				sealed: SealedSecret(vec![3]),
				..records[0].clone()
			},
			SealedRecord {
				id: "nope".into(),
				..records[0].clone()
			},
		];
		assert!(store.reseal(gone, SealedSecret(vec![8])).await.is_err());
		// One added since the values were read: refused too.
		assert!(store.reseal(Vec::new(), SealedSecret(vec![8])).await.is_err());
		assert_eq!(
			store.sealed_records().await.expect("records")[0].sealed,
			SealedSecret(vec![2])
		);
		assert_eq!(store.key_check().await.expect("check"), Some(SealedSecret(vec![9])));
	}
}
