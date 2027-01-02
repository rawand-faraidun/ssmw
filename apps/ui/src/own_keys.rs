//! Keys the user gave to commands: how they are written, which can't be had, and what runs when they are pressed.
//! They go before everything else, so that a key does what its owner said, also in the editor.

use leptos::prelude::*;
use ssmw_domain::settings::Commands;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// Names of the user's own queries, as commands.
pub(crate) const OWN: [&str; Commands::MOST_QUERIES] = [
	"own-1", "own-2", "own-3", "own-4", "own-5", "own-6", "own-7", "own-8", "own-9", "own-10",
];

/// The key itself, whatever the keyboard types with it: a letter as it is written on it, the rest by their place.
fn named(code: &str, key: &str) -> Option<String> {
	if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() {
		return Some(key.to_ascii_uppercase());
	}
	if let Some(one) = code.strip_prefix("Key").or_else(|| code.strip_prefix("Digit")) {
		return Some(one.to_owned());
	}
	let name = match code {
		"Comma" => ",",
		"Period" => ".",
		"Slash" => "/",
		"Semicolon" => ";",
		"Quote" => "'",
		"BracketLeft" => "[",
		"BracketRight" => "]",
		"Backslash" => "\\",
		"Minus" => "-",
		"Equal" => "=",
		"Backquote" => "`",
		"ArrowUp" => "↑",
		"ArrowDown" => "↓",
		"ArrowLeft" => "←",
		"ArrowRight" => "→",
		"Enter" | "Space" | "Insert" | "Delete" | "Home" | "End" | "PageUp" | "PageDown" => code,
		_ => {
			let number: u8 = code.strip_prefix('F')?.parse().ok()?;
			return (1..=24).contains(&number).then(|| code.to_owned());
		}
	};
	Some(name.to_owned())
}

/// What is pressed, as it is written: `Ctrl Alt G`. ⌘ is Ctrl, as everywhere in SSMW. `None`: only Shift and the like.
pub(crate) fn pressed(ev: &web_sys::KeyboardEvent) -> Option<String> {
	let key = named(&ev.code(), &ev.key())?;
	let mut out = String::new();
	for (down, name) in [
		(ev.ctrl_key() || ev.meta_key(), "Ctrl "),
		(ev.alt_key(), "Alt "),
		(ev.shift_key(), "Shift "),
	] {
		if down {
			out.push_str(name);
		}
	}
	out.push_str(&key);
	Some(out)
}

/// Listens while the shell lives. `catching`: the settings page is waiting for keys, which then do nothing else.
pub(crate) fn listen(commands: RwSignal<Commands>, chosen: RwSignal<Option<String>>, catching: RwSignal<bool>) {
	let on_key = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
		if catching.get_untracked() || commands.with_untracked(|c| c.keys.is_empty()) {
			return;
		}
		// AltGr types a character, though it comes as Ctrl and Alt. A dialog has the keyboard for itself.
		let dialog = || {
			document()
				.query_selector("[aria-modal=true]")
				.is_ok_and(|d| d.is_some())
		};
		let Some(keys) = pressed(&ev).filter(|_| !ev.get_modifier_state("AltGraph") && !dialog()) else {
			return;
		};
		if let Some(command) = commands.with_untracked(|c| c.of_keys(&keys).map(str::to_owned)) {
			ev.prevent_default();
			ev.stop_propagation();
			if !ev.repeat() {
				chosen.set(Some(command));
			}
		}
	});
	let window = window();
	// On the way down, before the editor and the rest of the page hear of it.
	let _ = window.add_event_listener_with_callback_and_bool("keydown", on_key.as_ref().unchecked_ref(), true);
	let kept = StoredValue::new_local(Some(on_key));
	on_cleanup(move || {
		if let Some(on_key) = kept.try_update_value(Option::take).flatten() {
			let _ = leptos::prelude::window().remove_event_listener_with_callback_and_bool(
				"keydown",
				on_key.as_ref().unchecked_ref(),
				true,
			);
		}
	});
}

/// Why keys can't be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
	Browser,
	/// They type something.
	Typing,
	/// Copy, paste, undo and the like.
	Editing,
	/// `Ctrl K` begins others.
	Begins,
	/// In the app, the stand-ins for the browser's keys.
	StandIn,
}

/// Whether these keys can't belong to a command. `app`: SSMW has its own window, and with it every key.
pub(crate) fn refused(keys: &str, app: bool) -> Option<Why> {
	const EDITING: [&str; 8] = [
		"Ctrl C",
		"Ctrl V",
		"Ctrl X",
		"Ctrl A",
		"Ctrl Z",
		"Ctrl Y",
		"Ctrl Shift Z",
		"Ctrl Shift V",
	];
	const BROWSER: [&str; 10] = [
		"Ctrl N",
		"Ctrl T",
		"Ctrl W",
		"Ctrl Shift N",
		"Ctrl Shift T",
		"Ctrl Shift W",
		"Ctrl Q",
		"Ctrl PageUp",
		"Ctrl PageDown",
		"Alt F4",
	];
	let (before, last) = keys.rsplit_once(' ').unwrap_or(("", keys));
	let function_key = last.len() > 1 && last.starts_with('F') && last[1..].bytes().all(|b| b.is_ascii_digit());
	let with = |name: &str| before.split(' ').any(|part| part == name);
	if !function_key && !with("Ctrl") && !with("Alt") {
		return Some(Why::Typing);
	}
	if EDITING.contains(&keys) {
		return Some(Why::Editing);
	}
	if keys == "Ctrl K" {
		return Some(Why::Begins);
	}
	if app {
		return matches!(keys, "Ctrl Alt N" | "Ctrl Alt T").then_some(Why::StandIn);
	}
	let tab = before == "Ctrl" && last.len() == 1 && last.as_bytes()[0].is_ascii_digit();
	(tab || BROWSER.contains(&keys)).then_some(Why::Browser)
}

/// Between the shell and the Keyboard page of the settings (a context).
#[derive(Clone, Copy)]
pub(crate) struct Catching {
	/// The page waits for keys: they do nothing else.
	pub(crate) now: RwSignal<bool>,
	/// The settings are opened for this page.
	pub(crate) asked: RwSignal<bool>,
}

#[cfg(test)]
mod tests {
	use super::{Why, named, refused};

	#[test]
	fn some_keys_stay_what_they_are() {
		for (keys, web, app) in [
			("G", Some(Why::Typing), Some(Why::Typing)),
			("Shift G", Some(Why::Typing), Some(Why::Typing)),
			("Enter", Some(Why::Typing), Some(Why::Typing)),
			("Ctrl C", Some(Why::Editing), Some(Why::Editing)),
			("Ctrl K", Some(Why::Begins), Some(Why::Begins)),
			("Ctrl T", Some(Why::Browser), None),
			("Ctrl 3", Some(Why::Browser), None),
			("Ctrl Alt N", None, Some(Why::StandIn)),
			("F9", None, None),
			("Shift F9", None, None),
			("Alt G", None, None),
			("Ctrl Alt 3", None, None),
			("Ctrl Shift G", None, None),
		] {
			assert_eq!((refused(keys, false), refused(keys, true)), (web, app), "{keys}");
		}
	}

	#[test]
	fn keys_are_named_as_they_are_written_on_the_keyboard() {
		let name = |code, key| named(code, key);
		assert_eq!(name("KeyG", "g").as_deref(), Some("G"));
		assert_eq!(name("KeyQ", "a").as_deref(), Some("A"), "a French keyboard");
		assert_eq!(name("KeyG", "گ").as_deref(), Some("G"), "a Kurdish one");
		assert_eq!(name("KeyG", "©").as_deref(), Some("G"), "Option on a Mac");
		assert_eq!(name("Digit3", "#").as_deref(), Some("3"), "with Shift");
		assert_eq!(name("F12", "F12").as_deref(), Some("F12"));
		assert_eq!(name("Space", " ").as_deref(), Some("Space"));
		assert_eq!(name("ArrowUp", "ArrowUp").as_deref(), Some("↑"));
		for only in ["ShiftLeft", "ControlLeft", "Escape", "Tab", "Fn", "F99"] {
			assert_eq!(name(only, only), None, "{only}");
		}
	}
}
