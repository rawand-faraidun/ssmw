//! How shortcuts are written. The code names them one way (`Ctrl Alt N`); where a key does something else or has
//! another sign, the app says how to write it.

use std::sync::OnceLock;

static WRITE: OnceLock<fn(&str) -> String> = OnceLock::new();

/// Writes every shortcut with `write` from now on. Once, before anything is drawn.
pub fn write_keys_with(write: fn(&str) -> String) {
	let _ = WRITE.set(write);
}

/// A shortcut as the user finds it on their keyboard.
#[must_use]
pub fn key_label(keys: &str) -> String {
	WRITE.get().map_or_else(|| keys.to_owned(), |write| write(keys))
}
