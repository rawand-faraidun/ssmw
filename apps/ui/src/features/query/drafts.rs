//! Unsaved scripts kept in this browser, or by the app (like SSMS's AutoRecover): a query window's text is saved a second after
//! typing stops and removed when the window is closed. Drafts left by a reload or crash are offered on Connections.

use std::sync::OnceLock;

use crate::platform::{forget, keep, recall};

const INDEX: &str = "ssmw.drafts.v1";
/// Drafts kept; the oldest go first.
const MAX_DRAFTS: usize = 30;
/// Longest draft kept (characters).
const MAX_TEXT: usize = 256 * 1024;

/// Identifies this page load, so drafts of windows that are still open aren't offered for recovery.
fn page() -> &'static str {
	static PAGE: OnceLock<String> = OnceLock::new();
	// Time of the page load plus randomness, as text; only compared for equality.
	PAGE.get_or_init(|| format!("{}{}", js_sys::Date::now(), js_sys::Math::random()).replace(['.', '-'], ""))
}

fn field(key: &str, name: &str) -> String {
	format!("ssmw.draft.{key}.{name}")
}

/// The keys of the drafts, newest first.
fn index() -> Vec<String> {
	let list = recall(INDEX).unwrap_or_default();
	list.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect()
}

/// A recovered script.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Draft {
	pub(crate) key: String,
	/// Saved server (`RegistrationId` text) the window was connected to.
	pub(crate) server: String,
	pub(crate) server_name: String,
	pub(crate) title: String,
	pub(crate) text: String,
	/// The place of the script's file (`DiskFile::place`); empty without one.
	pub(crate) file: String,
	/// Marks what that file said when the script was last read from it or saved to it.
	pub(crate) base: String,
	/// Milliseconds since 1970.
	pub(crate) saved_at: f64,
}

/// The draft key of a query window in this page.
pub(crate) fn key_for(doc: u32) -> String {
	format!("{}-{doc}", page())
}

/// What a window's draft says about the window.
#[derive(Debug)]
pub(crate) struct About<'a> {
	pub(crate) server: &'a str,
	pub(crate) server_name: &'a str,
	pub(crate) title: &'a str,
	pub(crate) file: &'a str,
	pub(crate) base: &'a str,
}

/// A short mark of a text, to see later whether it is still the same.
pub(crate) fn mark(text: &str) -> String {
	// FNV-1a.
	let hash = text.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
		(hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
	});
	hash.to_string()
}

/// Saves (or replaces) a window's draft. Without room for it the oldest ones go; without storage (private mode)
/// nothing is kept: drafts are a convenience.
pub(crate) fn save(key: &str, about: &About<'_>, text: &str) {
	if text.trim().is_empty() {
		remove(key);
		return;
	}
	let text: String = text.chars().take(MAX_TEXT).collect();
	let mut keys = index();
	keys.retain(|k| k != key);
	keys.insert(0, key.to_owned());
	for old in keys.split_off(MAX_DRAFTS.min(keys.len())) {
		forget_fields(&old);
	}
	let fields = [
		("text", text.as_str()),
		("server", about.server),
		("name", about.server_name),
		("title", about.title),
		("file", about.file),
		("base", about.base),
		("at", &js_sys::Date::now().to_string()),
	];
	while !fields.iter().all(|(name, value)| keep(&field(key, name), value)) {
		if keys.len() == 1 {
			forget_fields(key);
			keys.clear();
			break;
		}
		if let Some(oldest) = keys.pop() {
			forget_fields(&oldest);
		}
	}
	keep(INDEX, &keys.join("\n"));
}

fn forget_fields(key: &str) {
	for name in ["server", "name", "title", "file", "base", "text", "at"] {
		forget(&field(key, name));
	}
}

pub(crate) fn remove(key: &str) {
	let mut keys = index();
	if keys.iter().any(|k| k == key) {
		forget_fields(key);
		keys.retain(|k| k != key);
		keep(INDEX, &keys.join("\n"));
	}
}

/// Whether earlier page loads left any.
pub(crate) fn left() -> bool {
	let own = format!("{}-", page());
	index().iter().any(|k| !k.starts_with(&own))
}

/// Drafts left by earlier page loads, newest first.
pub(crate) fn recoverable() -> Vec<Draft> {
	let get = |key: &str, name: &str| recall(&field(key, name)).unwrap_or_default();
	index()
		.into_iter()
		.filter(|k| !k.starts_with(&format!("{}-", page())))
		.map(|key| Draft {
			server: get(&key, "server"),
			server_name: get(&key, "name"),
			title: get(&key, "title"),
			text: get(&key, "text"),
			file: get(&key, "file"),
			base: get(&key, "base"),
			saved_at: get(&key, "at").parse().unwrap_or(0.0),
			key,
		})
		.filter(|d| !d.text.is_empty())
		.collect()
}
