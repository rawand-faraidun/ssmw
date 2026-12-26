//! The vault key: which one the stored data was sealed with, and changing it (`ssmw admin rotate-key`).
//!
//! A key check (a known text sealed with the key) is kept next to the data. The server compares its key with it at
//! start, so a wrong `SSMW_SECRET_KEY` is refused at once instead of failing on each saved password later; a rotation
//! re-seals every value and the check together, so the check always names the key the data needs.

use crate::ports::{SealedKind, SealedRecord, SealedStore, SecretVault};
use crate::{Error, Result};

const CHECK_TEXT: &str = "ssmw-key-check";
const CHECK_CONTEXT: &[u8] = b"ssmw/key-check";

/// The vault context of a sealed value: binds it to its kind, owner and record, so a sealed value copied to another
/// row doesn't open.
pub fn context(kind: SealedKind, owner: &str, id: &str) -> Vec<u8> {
	match kind {
		SealedKind::LoginSecret => format!("ssmw/login-secret/{owner}/{id}"),
		SealedKind::SavedScript => format!("saved_script|{owner}|{id}"),
		SealedKind::QueryHistory => format!("query_history|{owner}|{id}"),
		SealedKind::AuditStatement => format!("audit_statement|{owner}|{id}"),
	}
	.into_bytes()
}

/// Whether a key is the one the data was sealed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCheck {
	Matches,
	/// No check was kept yet (data from an older build, or none at all): it is now, for this key.
	Recorded,
	/// Another key sealed this data.
	Wrong,
}

/// `vault`'s key is the one the kept check names (`false` while there is no check).
pub async fn is_key(store: &dyn SealedStore, vault: &dyn SecretVault) -> Result<bool> {
	Ok(
		store
			.key_check()
			.await?
			.is_some_and(|sealed| vault.open(&sealed, CHECK_CONTEXT).is_ok_and(|t| t == CHECK_TEXT)),
	)
}

/// Compares `vault`'s key with the data's.
pub async fn check(store: &dyn SealedStore, vault: &dyn SecretVault) -> Result<KeyCheck> {
	if let Some(sealed) = store.key_check().await? {
		return Ok(match vault.open(&sealed, CHECK_CONTEXT) {
			Ok(text) if text == CHECK_TEXT => KeyCheck::Matches,
			_ => KeyCheck::Wrong,
		});
	}
	// Before there was a check: the key must open what is there. One value that opens is proof enough; one stray
	// value that doesn't (left from an earlier key) must not lock everyone out — a rotation names it.
	let records = store.sealed_records().await?;
	if !records.is_empty()
		&& !records
			.iter()
			.any(|r| vault.open(&r.sealed, &context(r.kind, &r.owner, &r.id)).is_ok())
	{
		return Ok(KeyCheck::Wrong);
	}
	store.set_key_check(vault.seal(CHECK_TEXT, CHECK_CONTEXT)?).await?;
	Ok(KeyCheck::Recorded)
}

const fn kind_name(kind: SealedKind) -> &'static str {
	match kind {
		SealedKind::LoginSecret => "saved password of login",
		SealedKind::SavedScript => "saved script",
		SealedKind::QueryHistory => "history entry",
		SealedKind::AuditStatement => "audited script",
	}
}

/// How many values a rotation sealed again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resealed {
	pub logins: usize,
	pub scripts: usize,
	pub history: usize,
	pub audit: usize,
}

/// Seals every stored value with `new` instead of `old`, all or nothing. Refused when `old` isn't the data's key or
/// a value doesn't open with it (nothing is changed then).
pub async fn rotate(store: &dyn SealedStore, old: &dyn SecretVault, new: &dyn SecretVault) -> Result<Resealed> {
	if check(store, old).await? == KeyCheck::Wrong {
		return Err(Error::Invalid("the current key doesn't open this data".into()));
	}
	let records = store.sealed_records().await?;
	let mut done = Resealed::default();
	let mut unreadable = Vec::new();
	let mut resealed = Vec::with_capacity(records.len());
	for record in records {
		let context = context(record.kind, &record.owner, &record.id);
		let Ok(plain) = old.open(&record.sealed, &context) else {
			unreadable.push(format!("{} {}", kind_name(record.kind), record.id));
			continue;
		};
		let plain = zeroize::Zeroizing::new(plain);
		match record.kind {
			SealedKind::LoginSecret => done.logins += 1,
			SealedKind::SavedScript => done.scripts += 1,
			SealedKind::QueryHistory => done.history += 1,
			SealedKind::AuditStatement => done.audit += 1,
		}
		resealed.push(SealedRecord {
			sealed: new.seal(&plain, &context)?,
			..record
		});
	}
	if !unreadable.is_empty() {
		let shown = unreadable.iter().take(10).cloned().collect::<Vec<_>>().join(", ");
		let more = unreadable.len().saturating_sub(10);
		return Err(Error::Invalid(format!(
			"{} stored value(s) don't open with the current key ({shown}{}): nothing was changed",
			unreadable.len(),
			if more > 0 {
				format!(" and {more} more")
			} else {
				String::new()
			}
		)));
	}
	store.reseal(resealed, new.seal(CHECK_TEXT, CHECK_CONTEXT)?).await?;
	Ok(done)
}

#[cfg(test)]
mod tests {
	use std::sync::Mutex;

	use super::*;
	use crate::ports::SealedSecret;

	/// Seals as `tag|context|text`: opens only with the same tag and context.
	struct Tagged(&'static str);

	impl SecretVault for Tagged {
		fn seal(&self, plaintext: &str, context: &[u8]) -> Result<SealedSecret> {
			Ok(SealedSecret(
				[self.0.as_bytes(), b"|", context, b"|", plaintext.as_bytes()].concat(),
			))
		}

		fn open(&self, sealed: &SealedSecret, context: &[u8]) -> Result<String> {
			let prefix = [self.0.as_bytes(), b"|", context, b"|"].concat();
			sealed
				.0
				.strip_prefix(prefix.as_slice())
				.and_then(|rest| String::from_utf8(rest.to_vec()).ok())
				.ok_or(Error::Crypto)
		}
	}

	#[derive(Default)]
	struct Store {
		records: Mutex<Vec<SealedRecord>>,
		check: Mutex<Option<SealedSecret>>,
	}

	#[async_trait::async_trait]
	impl SealedStore for Store {
		async fn sealed_records(&self) -> Result<Vec<SealedRecord>> {
			Ok(self.records.lock().expect("lock").clone())
		}

		async fn reseal(&self, records: Vec<SealedRecord>, check: SealedSecret) -> Result<()> {
			*self.records.lock().expect("lock") = records;
			*self.check.lock().expect("lock") = Some(check);
			Ok(())
		}

		async fn key_check(&self) -> Result<Option<SealedSecret>> {
			Ok(self.check.lock().expect("lock").clone())
		}

		async fn set_key_check(&self, check: SealedSecret) -> Result<()> {
			*self.check.lock().expect("lock") = Some(check);
			Ok(())
		}
	}

	fn record(vault: &Tagged, kind: SealedKind, id: &str, text: &str) -> SealedRecord {
		SealedRecord {
			kind,
			owner: "u1".into(),
			id: id.into(),
			sealed: vault.seal(text, &context(kind, "u1", id)).expect("seal"),
		}
	}

	#[tokio::test]
	async fn a_rotation_seals_everything_with_the_new_key() {
		let (old, new) = (Tagged("old"), Tagged("new"));
		let store = Store::default();
		*store.records.lock().expect("lock") = vec![
			record(&old, SealedKind::LoginSecret, "l1", "pw"),
			record(&old, SealedKind::SavedScript, "s1", "SELECT 1"),
			record(&old, SealedKind::QueryHistory, "h1", "SELECT 2"),
		];
		assert_eq!(check(&store, &old).await.expect("check"), KeyCheck::Recorded);
		assert_eq!(check(&store, &new).await.expect("check"), KeyCheck::Wrong);
		let done = rotate(&store, &old, &new).await.expect("rotate");
		assert_eq!((done.logins, done.scripts, done.history), (1, 1, 1));
		assert_eq!(check(&store, &new).await.expect("check"), KeyCheck::Matches);
		assert_eq!(check(&store, &old).await.expect("check"), KeyCheck::Wrong);
		let texts: Vec<String> = store
			.sealed_records()
			.await
			.expect("records")
			.iter()
			.map(|r| new.open(&r.sealed, &context(r.kind, &r.owner, &r.id)).expect("opens"))
			.collect();
		assert_eq!(texts, ["pw", "SELECT 1", "SELECT 2"]);
		// The old key is refused now: nothing changes.
		assert!(rotate(&store, &old, &Tagged("other")).await.is_err());
	}

	#[tokio::test]
	async fn a_value_the_key_cant_open_stops_the_rotation() {
		let (old, new) = (Tagged("old"), Tagged("new"));
		let store = Store::default();
		*store.records.lock().expect("lock") = vec![
			record(&old, SealedKind::LoginSecret, "l1", "pw"),
			record(&Tagged("stray"), SealedKind::SavedScript, "s1", "SELECT 1"),
		];
		let before = store.sealed_records().await.expect("records");
		let err = rotate(&store, &old, &new).await.expect_err("refused").to_string();
		assert!(err.contains("saved script s1"), "{err}");
		assert_eq!(store.sealed_records().await.expect("records"), before);
	}

	#[tokio::test]
	async fn data_from_before_the_check_must_open_with_the_key() {
		let store = Store::default();
		*store.records.lock().expect("lock") = vec![record(&Tagged("old"), SealedKind::LoginSecret, "l1", "pw")];
		assert_eq!(check(&store, &Tagged("new")).await.expect("check"), KeyCheck::Wrong);
		assert_eq!(
			store.key_check().await.expect("check"),
			None,
			"nothing recorded for a wrong key"
		);
		// One stray value among good ones doesn't make the right key look wrong.
		let mixed = Store::default();
		*mixed.records.lock().expect("lock") = vec![
			record(&Tagged("stray"), SealedKind::SavedScript, "s1", "x"),
			record(&Tagged("old"), SealedKind::LoginSecret, "l1", "pw"),
		];
		assert_eq!(check(&mixed, &Tagged("old")).await.expect("check"), KeyCheck::Recorded);
		let empty = Store::default();
		assert_eq!(check(&empty, &Tagged("any")).await.expect("check"), KeyCheck::Recorded);
	}
}
