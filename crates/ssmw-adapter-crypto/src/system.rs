//! Platform implementations of the `Clock` and `IdGenerator` ports.

use std::time::{SystemTime, UNIX_EPOCH};

use ssmw_application::ports::{Clock, IdGenerator};
use ssmw_domain::{Id, Timestamp};

/// Wall-clock time.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
	fn now(&self) -> Timestamp {
		let ms = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or(0, |d| d.as_millis());
		Timestamp(i64::try_from(ms).unwrap_or(i64::MAX))
	}
}

/// 128-bit identifiers from the operating system's CSPRNG.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsIds;

impl IdGenerator for OsIds {
	fn new_id(&self) -> Id {
		let mut bytes = [0u8; 16];
		// The OS RNG failing is unrecoverable; ids must never repeat.
		getrandom::fill(&mut bytes).expect("operating system random number generator failed");
		Id::from_u128(u128::from_le_bytes(bytes))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ids_are_unique_and_clock_moves() {
		assert_ne!(OsIds.new_id(), OsIds.new_id());
		assert!(SystemClock.now().0 > 1_700_000_000_000);
	}
}
