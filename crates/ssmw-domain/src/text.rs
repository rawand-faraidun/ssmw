//! Validated display names.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A trimmed, non-empty, single-line name of at most [`Name::MAX_CHARS`] characters (server tiles, folders,
/// login labels).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Name(String);

/// Why a name was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
	#[error("name is empty")]
	Empty,
	#[error("name is longer than {} characters", Name::MAX_CHARS)]
	TooLong,
	#[error("name contains control characters")]
	ControlChars,
}

impl Name {
	pub const MAX_CHARS: usize = 128;

	pub fn new(text: &str) -> Result<Self, NameError> {
		let text = text.trim();
		if text.is_empty() {
			return Err(NameError::Empty);
		}
		if text.chars().count() > Self::MAX_CHARS {
			return Err(NameError::TooLong);
		}
		if text.chars().any(char::is_control) {
			return Err(NameError::ControlChars);
		}
		Ok(Self(text.to_owned()))
	}

	pub fn as_str(&self) -> &str {
		&self.0
	}
}

impl TryFrom<String> for Name {
	type Error = NameError;

	fn try_from(value: String) -> Result<Self, Self::Error> {
		Self::new(&value)
	}
}

impl From<Name> for String {
	fn from(value: Name) -> Self {
		value.0
	}
}

impl fmt::Display for Name {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn trims_and_validates() {
		assert_eq!(Name::new("  Orders DB ").map(|n| n.to_string()), Ok("Orders DB".into()));
		assert_eq!(Name::new("   "), Err(NameError::Empty));
		assert_eq!(Name::new("a\nb"), Err(NameError::ControlChars));
		assert_eq!(Name::new(&"x".repeat(129)), Err(NameError::TooLong));
	}

	#[test]
	fn deserialization_validates() {
		let bytes = postcard::to_allocvec(&"  \t ".to_owned()).expect("encode");
		assert!(postcard::from_bytes::<Name>(&bytes).is_err());
	}
}
