use async_trait::async_trait;
use rusqlite::{Row, params};
use ssmw_application::ports::{AuditEntry, AuditQuery, AuditTrail, SealedSecret, StoredAudit};
use ssmw_application::{Error, Result};
use ssmw_domain::{Id, Timestamp};

use crate::{SqliteStore, storage};

type Raw = (i64, String, i64, String, String, bool, String, Option<Vec<u8>>);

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
	))
}

fn stored((seq, id, at, user, action, refused, details, statement): Raw) -> Result<StoredAudit> {
	Ok(StoredAudit {
		seq: u64::try_from(seq).map_err(|_| Error::Storage("bad seq in audit log".into()))?,
		entry: AuditEntry {
			id: id
				.parse::<Id>()
				.map_err(|_| Error::Storage("bad id in audit log".into()))?,
			at: Timestamp(at),
			user,
			action,
			refused,
			details,
			statement: statement.map(SealedSecret),
		},
	})
}

/// `text` for a `LIKE … ESCAPE '\'` that finds it anywhere.
fn contains(text: &str) -> String {
	let mut pattern = String::with_capacity(text.len() + 2);
	pattern.push('%');
	for c in text.chars() {
		if matches!(c, '%' | '_' | '\\') {
			pattern.push('\\');
		}
		pattern.push(c);
	}
	pattern.push('%');
	pattern
}

#[async_trait]
impl AuditTrail for SqliteStore {
	async fn append(&self, entries: Vec<AuditEntry>) -> Result<()> {
		self
			.run(move |c| {
				let tx = c.transaction().map_err(storage)?;
				{
					let mut insert = tx
						.prepare(
							"INSERT INTO audit_log (id, at, user_name, action, refused, details, sealed_statement) \
							 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
						)
						.map_err(storage)?;
					for e in &entries {
						insert
							.execute(params![
								e.id.to_string(),
								e.at.0,
								e.user,
								e.action,
								e.refused,
								e.details,
								e.statement.as_ref().map(|s| &s.0),
							])
							.map_err(storage)?;
					}
				}
				tx.commit().map_err(storage)
			})
			.await
	}

	async fn page(&self, query: AuditQuery) -> Result<Vec<StoredAudit>> {
		let rows = self
			.run(move |c| {
				let before = query.before.map_or(i64::MAX, |b| i64::try_from(b).unwrap_or(i64::MAX));
				let mut stmt = c
					.prepare(
						"SELECT seq, id, at, user_name, action, refused, details, sealed_statement FROM audit_log \
						 WHERE seq < ?1 AND (?2 = '' OR user_name LIKE ?3 ESCAPE '\\' OR action LIKE ?3 ESCAPE '\\' \
						 OR details LIKE ?3 ESCAPE '\\') ORDER BY seq DESC LIMIT ?4",
					)
					.map_err(storage)?;
				let rows = stmt
					.query_map(params![before, query.text, contains(&query.text), query.limit], raw)
					.map_err(storage)?
					.collect::<Result<Vec<_>, _>>()
					.map_err(storage)?;
				Ok(rows)
			})
			.await?;
		rows.into_iter().map(stored).collect()
	}

	async fn prune(&self, before: Timestamp, keep: u64) -> Result<u64> {
		let keep = i64::try_from(keep).unwrap_or(i64::MAX);
		self
			.run(move |c| {
				let n = c
					.execute(
						"DELETE FROM audit_log WHERE at < ?1 \
						 OR seq <= (SELECT seq FROM audit_log ORDER BY seq DESC LIMIT 1 OFFSET ?2)",
						params![before.0, keep],
					)
					.map_err(storage)?;
				Ok(u64::try_from(n).unwrap_or(u64::MAX))
			})
			.await
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn entry(n: u128, at: i64, action: &str, statement: Option<&[u8]>) -> AuditEntry {
		AuditEntry {
			id: Id::from_u128(n),
			at: Timestamp(at),
			user: "ann".into(),
			action: action.into(),
			refused: n.is_multiple_of(2),
			details: format!("server=sql0{n}"),
			statement: statement.map(|s| SealedSecret(s.to_vec())),
		}
	}

	#[tokio::test]
	async fn appends_pages_finds_and_prunes() {
		let store = SqliteStore::open_in_memory().expect("open");
		store
			.append(vec![
				entry(1, 100, "signed in", None),
				entry(2, 200, "account created", None),
				entry(3, 300, "script run", Some(b"sealed")),
				entry(4, 400, "100%_done", None),
			])
			.await
			.expect("append");
		let all = store
			.page(AuditQuery {
				limit: 10,
				..AuditQuery::default()
			})
			.await
			.expect("page");
		assert_eq!(all.len(), 4);
		assert_eq!(all[0].entry, entry(4, 400, "100%_done", None));
		assert_eq!(all[1].entry.statement, Some(SealedSecret(b"sealed".to_vec())));
		let older = store
			.page(AuditQuery {
				before: Some(all[1].seq),
				limit: 1,
				..AuditQuery::default()
			})
			.await
			.expect("page");
		assert_eq!(older.len(), 1);
		assert_eq!(older[0].entry.action, "account created");
		// `%` and `_` are themselves, not wildcards; details are searched too.
		for (text, found) in [
			("0%_", 1),
			("%", 1),
			("_", 1),
			("SQL02", 1),
			("Account", 1),
			("nobody", 0),
		] {
			let page = store
				.page(AuditQuery {
					text: text.into(),
					limit: 10,
					..AuditQuery::default()
				})
				.await
				.expect("page");
			assert_eq!(page.len(), found, "{text}");
		}
		assert_eq!(store.prune(Timestamp(200), 10).await.expect("prune"), 1);
		// And the oldest beyond the newest `keep`.
		assert_eq!(store.prune(Timestamp(0), 2).await.expect("prune"), 1);
		let left = store
			.page(AuditQuery {
				limit: 10,
				..AuditQuery::default()
			})
			.await
			.expect("page");
		assert_eq!(left.len(), 2);
	}
}
