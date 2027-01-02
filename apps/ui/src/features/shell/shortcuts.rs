//! The shortcuts SSMS has and a browser keeps for itself. In a browser they have a stand-in (`Ctrl Alt N` for
//! `Ctrl N`); in the app's own window they do what they do in SSMS, and the stand-ins work too.

use leptos::prelude::*;

use crate::documents::Documents;
use crate::platform;
use crate::window_handle::{Action, Output};

/// What the code calls a shortcut, and what it is in the app.
const IN_THE_APP: [(&str, &str); 2] = [("Ctrl Alt N", "Ctrl N"), ("Ctrl Alt T", "Ctrl T")];

/// And on a Mac, where a few keys are missing, taken by macOS or called something else.
const ON_A_MAC: [(&str, &str); 9] = [
	("Ctrl Shift Tab", "⌃ ⇧ Tab"),
	("Ctrl Tab", "⌃ Tab"),
	("Ctrl F4", "⌘ W"),
	("Alt Break", "⌘ ."),
	("Ctrl Shift M", "⇧ ⌘ M"),
	("Ctrl M", "⌃ M"),
	("Ctrl", "⌘"),
	("Alt", "⌥"),
	("Shift", "⇧"),
];

fn written(keys: &str, mac: bool) -> String {
	let mac: &[(&str, &str)] = if mac { &ON_A_MAC } else { &[] };
	IN_THE_APP
		.iter()
		.chain(mac)
		.fold(keys.to_owned(), |keys, (from, to)| keys.replace(from, to))
}

/// Shortcuts are written as they are where SSMW runs.
pub(crate) fn begin() {
	if platform::every_key() {
		ssmw_ui_kit::write_keys_with(|keys| written(keys, platform::menu_of_the_system()));
	}
}

/// A shortcut for the menu bar of macOS: `Cmd+Shift+U`. macOS gives the page every key with ⌘ first, and the menu bar
/// gets what it doesn't use. A key without ⌘ would never reach the page: F5 means something else in Object Explorer
/// than in a query window. So those are `None`, like two keys one after the other.
pub(crate) fn accelerator(keys: &str) -> Option<String> {
	let keys = written(keys, true);
	let mut parts = Vec::new();
	for key in keys.split(' ') {
		parts.push(match key {
			"⌘" => "Cmd",
			"⌥" => "Alt",
			"⇧" => "Shift",
			"⌃" => "Ctrl",
			"+" => "=",
			key => key,
		});
	}
	let (last, before) = parts.split_last()?;
	let modifier = |key: &str| matches!(key, "Cmd" | "Alt" | "Shift" | "Ctrl");
	let one = before.contains(&"Cmd") && !last.is_empty() && !modifier(last) && before.iter().all(|key| modifier(key));
	one.then(|| parts.join("+"))
}

/// Listens for SSMS's own keys where they reach the page.
pub(crate) fn listen(docs: Documents, new_query: Callback<()>) {
	if !platform::every_key() {
		return;
	}
	let keys = window_event_listener(leptos::ev::keydown, move |ev| {
		// The second key of Ctrl+K Ctrl+N is the editor's.
		if ev.default_prevented() || ev.alt_key() {
			return;
		}
		// Linux has another name for Tab with Shift.
		let key = if ev.code() == "Tab" {
			"tab".to_owned()
		} else {
			ev.key().to_lowercase()
		};
		let command = ev.ctrl_key() || ev.meta_key();
		let window = untrack(move || docs.window());
		match key.as_str() {
			"tab" if ev.ctrl_key() => step(docs, if ev.shift_key() { -1 } else { 1 }),
			"f4" if ev.ctrl_key() => docs.request_close(docs.active.get_untracked()),
			"w" if ev.meta_key() && !ev.shift_key() => docs.request_close(docs.active.get_untracked()),
			"n" if command && !ev.shift_key() => new_query.run(()),
			// Results to text; without a query window in front, Find object.
			"t" if command && !ev.shift_key() => match (window, docs.current.get_untracked()) {
				(Some(window), _) => window.output.set(Output::Text),
				(None, Some(connection)) => docs.open_find(connection),
				(None, None) => return,
			},
			"1" | "2" if command && !ev.shift_key() => {
				let Some(window) = window.filter(|w| w.ready.get_untracked()) else {
					return;
				};
				let sql = if key == "1" { "EXEC sp_who;" } else { "EXEC sp_lock;" };
				window.act.run(Action::Run(sql));
			}
			_ => return,
		}
		ev.prevent_default();
	});
	on_cleanup(move || keys.remove());
}

/// The next window of this server (the one before with -1), around the ends.
pub(crate) fn step(docs: Documents, by: isize) {
	let here = docs.current.get_untracked();
	let active = docs.active.get_untracked();
	let next = docs.docs.with_untracked(|all| {
		let ids: Vec<u32> = all.iter().filter(|d| d.owner == here).map(|d| d.id).collect();
		let at = ids.iter().position(|id| *id == active)?;
		let last = ids.len().checked_sub(1)?;
		let next = match by {
			..0 => at.checked_sub(1).unwrap_or(last),
			_ if at == last => 0,
			_ => at + 1,
		};
		ids.get(next).copied()
	});
	if let Some(id) = next {
		docs.active.set(id);
	}
}

#[cfg(test)]
mod tests {
	use super::{accelerator, written};

	#[test]
	fn shortcuts_are_written_for_the_keyboard() {
		assert_eq!(written("Ctrl Alt N", false), "Ctrl N");
		assert_eq!(written("Ctrl Alt F", false), "Ctrl Alt F");
		assert_eq!(
			written("Ctrl D, Ctrl Alt T, Ctrl Shift F", false),
			"Ctrl D, Ctrl T, Ctrl Shift F"
		);
		assert_eq!(written("Ctrl D, Ctrl Alt T, Ctrl Shift F", true), "⌘ D, ⌘ T, ⌘ ⇧ F");
		assert_eq!(written("Ctrl M", true), "⌃ M", "⌘ M makes the window small");
		assert_eq!(written("Alt Break", true), "⌘ .");
		assert_eq!(written("Ctrl Shift Tab", true), "⌃ ⇧ Tab");
	}

	#[test]
	fn the_menu_bar_of_macos_shows_what_it_can() {
		let shown = |keys| accelerator(keys);
		assert_eq!(shown("Ctrl Alt N").as_deref(), Some("Cmd+N"));
		assert_eq!(shown("Ctrl Shift M").as_deref(), Some("Shift+Cmd+M"));
		assert_eq!(shown("Ctrl Alt +").as_deref(), Some("Cmd+Alt+="));
		assert_eq!(shown("Alt Break").as_deref(), Some("Cmd+."));
		assert_eq!(shown("F5"), None, "the page's");
		assert_eq!(shown("Ctrl M"), None, "⌃ M has no ⌘");
		assert_eq!(shown("Ctrl K Ctrl C"), None, "two after each other");
		assert_eq!(shown(""), None);
	}
}
