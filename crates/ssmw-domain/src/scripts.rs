//! Scripts saved in SSMW: each user's own scripts folder on the server, reachable from any browser.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Id, Timestamp};

/// Longest saved script (bytes).
pub const MAX_SCRIPT_TEXT: usize = 1024 * 1024;
/// Most scripts one user keeps.
pub const MAX_SCRIPTS: usize = 1000;
/// Most bytes of script text one user keeps, all scripts together.
pub const MAX_SCRIPTS_BYTES: u64 = 64 * 1024 * 1024;

/// Where a script sits in the user's folder: `Folder/Sub/name.sql`. Segments are trimmed and separated by `/` (a `\`
/// counts as one); a name without `.sql` gets it. Two paths name the same script when their [`key`](Self::key)s are
/// equal (`Daily.sql` and `daily.sql`); `==` compares the exact spelling. Only a label — never a path on the
/// server's disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ScriptPath(String);

/// Why a script path was rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScriptPathError {
	#[error("the script needs a name")]
	Empty,
	#[error("a folder or script name is empty, \".\" or \"..\"")]
	BadSegment,
	#[error("a folder or script name is longer than {} characters", ScriptPath::MAX_SEGMENT)]
	SegmentTooLong,
	#[error("scripts can be at most {} folders deep", ScriptPath::MAX_DEPTH - 1)]
	TooDeep,
	#[error("the path is longer than {} characters", ScriptPath::MAX_CHARS)]
	TooLong,
	#[error("the name contains control characters")]
	ControlChars,
}

impl ScriptPath {
	pub const MAX_CHARS: usize = 400;
	pub const MAX_SEGMENT: usize = 128;
	/// Folders plus the name.
	pub const MAX_DEPTH: usize = 8;

	pub fn new(raw: &str) -> Result<Self, ScriptPathError> {
		let raw = raw.trim();
		if raw.is_empty() {
			return Err(ScriptPathError::Empty);
		}
		if raw.chars().any(char::is_control) {
			return Err(ScriptPathError::ControlChars);
		}
		let mut segments = Vec::new();
		for segment in raw.split(['/', '\\']).map(str::trim) {
			if segment.is_empty() || segment == "." || segment == ".." {
				return Err(ScriptPathError::BadSegment);
			}
			if segment.chars().count() > Self::MAX_SEGMENT {
				return Err(ScriptPathError::SegmentTooLong);
			}
			segments.push(segment);
		}
		if segments.len() > Self::MAX_DEPTH {
			return Err(ScriptPathError::TooDeep);
		}
		let mut path = segments.join("/");
		if !path.to_ascii_lowercase().ends_with(".sql") {
			path.push_str(".sql");
		}
		if path.chars().count() > Self::MAX_CHARS {
			return Err(ScriptPathError::TooLong);
		}
		Ok(Self(path))
	}

	pub fn as_str(&self) -> &str {
		&self.0
	}

	/// What makes a script unique for its user, and orders the list: the path with ASCII letters lower-cased.
	pub fn key(&self) -> String {
		self.0.to_ascii_lowercase()
	}

	/// The script's own name (the last segment).
	pub fn name(&self) -> &str {
		self.0.rsplit('/').next().unwrap_or(&self.0)
	}

	/// The folders it sits in, `/`-separated (empty at the top).
	pub fn folder(&self) -> &str {
		self.0.rsplit_once('/').map_or("", |(folder, _)| folder)
	}
}

impl TryFrom<String> for ScriptPath {
	type Error = ScriptPathError;

	fn try_from(value: String) -> Result<Self, Self::Error> {
		Self::new(&value)
	}
}

impl From<ScriptPath> for String {
	fn from(value: ScriptPath) -> Self {
		value.0
	}
}

impl fmt::Display for ScriptPath {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

/// A saved script without its text (folder listings).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptInfo {
	pub id: Id,
	pub path: ScriptPath,
	/// Size of the text in bytes.
	pub size: u32,
	pub updated_at: Timestamp,
}

/// A template from the Template Browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
	pub folder: String,
	pub name: String,
	pub text: String,
}

/// A saved script with its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedScript {
	pub info: ScriptInfo,
	pub text: String,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn paths_are_normalised() {
		let p = ScriptPath::new(" Daily \\ checks / blocking ").expect("valid");
		assert_eq!(p.as_str(), "Daily/checks/blocking.sql");
		assert_eq!(p.name(), "blocking.sql");
		assert_eq!(p.folder(), "Daily/checks");
		assert_eq!(ScriptPath::new("top.SQL").expect("valid").as_str(), "top.SQL");
		assert_eq!(ScriptPath::new("top.sql").expect("valid").folder(), "");
		assert_eq!(
			p.key(),
			ScriptPath::new("daily/CHECKS/Blocking.SQL").expect("valid").key()
		);
	}

	#[test]
	fn bad_paths_are_refused() {
		assert_eq!(ScriptPath::new("  "), Err(ScriptPathError::Empty));
		assert_eq!(ScriptPath::new("a//b"), Err(ScriptPathError::BadSegment));
		assert_eq!(ScriptPath::new("../etc/passwd"), Err(ScriptPathError::BadSegment));
		assert_eq!(ScriptPath::new("a/./b"), Err(ScriptPathError::BadSegment));
		assert_eq!(ScriptPath::new("/rooted"), Err(ScriptPathError::BadSegment));
		assert_eq!(ScriptPath::new("a\u{0}b"), Err(ScriptPathError::ControlChars));
		assert_eq!(ScriptPath::new(&"x".repeat(129)), Err(ScriptPathError::SegmentTooLong));
		assert_eq!(ScriptPath::new("a/b/c/d/e/f/g/h/i"), Err(ScriptPathError::TooDeep));
		let long = vec!["x".repeat(100); 5].join("/");
		assert_eq!(ScriptPath::new(&long), Err(ScriptPathError::TooLong));
	}

	#[test]
	fn deserialization_validates() {
		let bytes = postcard::to_allocvec(&"../x".to_owned()).expect("encode");
		assert!(postcard::from_bytes::<ScriptPath>(&bytes).is_err());
		let bytes = postcard::to_allocvec(&"ok".to_owned()).expect("encode");
		assert_eq!(
			postcard::from_bytes::<ScriptPath>(&bytes).map(String::from),
			Ok("ok.sql".to_owned())
		);
	}
}
