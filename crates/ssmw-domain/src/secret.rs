use std::fmt;

use serde::{Deserialize, Serialize};

/// A password, client secret or token in transit. `Debug` never shows it, so logging a frame can't leak it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Secret(pub String);

impl Secret {
	pub fn expose(&self) -> &str {
		&self.0
	}

	/// The text, taken out (this `Secret` is left empty); the caller is responsible for it from here.
	pub fn into_inner(mut self) -> String {
		std::mem::take(&mut self.0)
	}
}

/// Wiped when dropped, so decoded requests don't leave secrets in freed memory (best effort: copies made by
/// serializers, drivers and TLS buffers are out of reach).
impl Drop for Secret {
	fn drop(&mut self) {
		zeroize::Zeroize::zeroize(&mut self.0);
	}
}

impl fmt::Debug for Secret {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("Secret(***)")
	}
}

#[cfg(test)]
mod tests {
	use super::Secret;

	#[test]
	fn debug_is_redacted() {
		assert_eq!(format!("{:?}", Secret("hunter2".into())), "Secret(***)");
	}
}
