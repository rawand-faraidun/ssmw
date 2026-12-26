//! Unsaved scripts kept in this browser (like SSMS's AutoRecover): a query window's text is saved a second after
//! typing stops and removed when the window is closed. Drafts left by a reload or crash are offered on Connections.

use std::sync::OnceLock;

use leptos::prelude::*;

const INDEX: &str = "ssmw.drafts.v1";
/// Drafts kept; the oldest go first.
const MAX_DRAFTS: usize = 10;
/// Longest draft kept (characters).
const MAX_TEXT: usize = 256 * 1024;

fn storage() -> Option<web_sys::Storage> {
	window().local_storage().ok().flatten()
}

/// Identifies this page load, so drafts of windows that are still open aren't offered for recovery.
fn page() -> &'static str {
	static PAGE: OnceLock<String> = OnceLock::new();
	// Time of the page load plus randomness, as text; only compared for equality.
	PAGE.get_or_init(|| format!("{}{}", js_sys::Date::now(), js_sys::Math::random()).replace(['.', '-'], ""))
}

fn field(key: &str, name: &str) -> String {
	format!("ssmw.draft.{key}.{name}")
}

fn index(s: &web_sys::Storage) -> Vec<String> {
	s.get_item(INDEX)
		.ok()
		.flatten()
		.map(|v| v.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
		.unwrap_or_default()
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
	/// Milliseconds since 1970.
	pub(crate) saved_at: f64,
}

/// The draft key of a query window in this page.
pub(crate) fn key_for(doc: u32) -> String {
	format!("{}-{doc}", page())
}

/// Saves (or replaces) a window's draft. Storage errors (full, private mode) are ignored: drafts are a convenience.
pub(crate) fn save(key: &str, server: &str, server_name: &str, title: &str, text: &str) {
	let Some(s) = storage() else {
		return;
	};
	if text.trim().is_empty() {
		remove(key);
		return;
	}
	let text: String = text.chars().take(MAX_TEXT).collect();
	let mut keys = index(&s);
	keys.retain(|k| k != key);
	keys.insert(0, key.to_owned());
	for old in keys.split_off(MAX_DRAFTS.min(keys.len())) {
		clear_fields(&s, &old);
	}
	for (name, value) in [
		("server", server),
		("name", server_name),
		("title", title),
		("text", text.as_str()),
		("at", &js_sys::Date::now().to_string()),
	] {
		let _ = s.set_item(&field(key, name), value);
	}
	let _ = s.set_item(INDEX, &keys.join("\n"));
}

fn clear_fields(s: &web_sys::Storage, key: &str) {
	for name in ["server", "name", "title", "text", "at"] {
		let _ = s.remove_item(&field(key, name));
	}
}

pub(crate) fn remove(key: &str) {
	let Some(s) = storage() else {
		return;
	};
	clear_fields(&s, key);
	let mut keys = index(&s);
	keys.retain(|k| k != key);
	let _ = s.set_item(INDEX, &keys.join("\n"));
}

/// Drafts left by earlier page loads, newest first.
pub(crate) fn recoverable() -> Vec<Draft> {
	let Some(s) = storage() else {
		return Vec::new();
	};
	let get = |key: &str, name: &str| s.get_item(&field(key, name)).ok().flatten().unwrap_or_default();
	index(&s)
		.into_iter()
		.filter(|k| !k.starts_with(&format!("{}-", page())))
		.map(|key| Draft {
			server: get(&key, "server"),
			server_name: get(&key, "name"),
			title: get(&key, "title"),
			text: get(&key, "text"),
			saved_at: get(&key, "at").parse().unwrap_or(0.0),
			key,
		})
		.filter(|d| !d.text.is_empty())
		.collect()
}
