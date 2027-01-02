//! Brute-force protection for sign-in: per key (user name, client address), failures lock the key with an
//! exponential delay. In memory: a restart clears it, which is acceptable for a self-hosted tool.

use std::collections::HashMap;

use ssmw_domain::Timestamp;

const FREE_ATTEMPTS: u32 = 5;
const BASE_LOCK_MS: i64 = 30_000;
const MAX_LOCK_MS: i64 = 15 * 60_000;
const MAX_KEYS: usize = 10_000;

#[derive(Debug, Default)]
pub(crate) struct LoginLimiter {
	entries: HashMap<String, Entry>,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
	failures: u32,
	locked_until: Timestamp,
}

impl LoginLimiter {
	/// Milliseconds until `key` may try again, if it is locked.
	pub(crate) fn retry_after(&self, key: &str, now: Timestamp) -> Option<i64> {
		self
			.entries
			.get(key)
			.filter(|e| e.locked_until > now)
			.map(|e| e.locked_until.0 - now.0)
	}

	pub(crate) fn failure(&mut self, key: &str, now: Timestamp) {
		if self.entries.len() >= MAX_KEYS {
			self.entries.retain(|_, e| e.locked_until > now);
		}
		let entry = self.entries.entry(key.to_owned()).or_insert(Entry {
			failures: 0,
			locked_until: Timestamp(0),
		});
		entry.failures += 1;
		if entry.failures >= FREE_ATTEMPTS {
			let exponent = (entry.failures - FREE_ATTEMPTS).min(10);
			let lock = (BASE_LOCK_MS << exponent).min(MAX_LOCK_MS);
			entry.locked_until = Timestamp(now.0 + lock);
		}
	}

	pub(crate) fn success(&mut self, key: &str) {
		self.entries.remove(key);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn locks_after_free_attempts_with_backoff() {
		let mut l = LoginLimiter::default();
		let t = Timestamp(1_000_000);
		for _ in 0..4 {
			l.failure("u", t);
			assert_eq!(l.retry_after("u", t), None);
		}
		l.failure("u", t);
		assert_eq!(l.retry_after("u", t), Some(30_000));
		l.failure("u", t);
		assert_eq!(l.retry_after("u", t), Some(60_000));
		assert_eq!(l.retry_after("u", Timestamp(t.0 + 60_000)), None);
		for _ in 0..20 {
			l.failure("u", t);
		}
		assert_eq!(l.retry_after("u", t), Some(MAX_LOCK_MS));
		l.success("u");
		assert_eq!(l.retry_after("u", t), None);
		assert_eq!(l.retry_after("other", t), None);
	}
}
