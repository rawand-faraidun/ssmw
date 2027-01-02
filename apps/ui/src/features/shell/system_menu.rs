//! The menu bar where the system shows it, at the top of a Mac's screen: the same lists as the page's own
//! (`menubar.rs`), sent again whenever something in them changed (lazy chunk).

use js_sys::{Array, Object, Reflect};
use leptos::prelude::*;
use ssmw_ui_kit::{MenuItem, tr};
use wasm_bindgen::{JsCast, JsValue};

use crate::documents::use_documents;
use crate::features::explorer::properties::Selection;
use crate::features::shell::command_palette::ShellActions;
use crate::features::shell::menubar::{NAMES, Top, items, with_own_keys};
use crate::platform;
use crate::settings::use_settings;
use crate::window_handle::{Action, WindowHandle};
use crate::workspace::use_open_servers;

/// Numbers of one list. The next list has others.
const MOST: u32 = 10_000;

/// Lists that are remembered. The menu bar shows a new one a moment after the page made it: what somebody chooses until
/// then comes with a number of the list before.
const REMEMBERED: usize = 4;

/// The entries of a list, in the order of their numbers.
#[derive(Default)]
struct Entries {
	list: u32,
	/// The menus an entry is in, and its name.
	names: Vec<String>,
	/// Nothing for what can't be chosen.
	runs: Vec<Option<Callback<()>>>,
}

impl Entries {
	fn number(&mut self, name: String, run: Option<Callback<()>>) -> u32 {
		let at = u32::try_from(self.runs.len()).unwrap_or(MOST - 1);
		self.names.push(name);
		self.runs.push(run);
		self.list * MOST + at
	}
}

/// What the entry with this number does now. In a newer list than its own it is the one with its name.
fn chosen(lists: &[Entries], number: u32) -> Option<Callback<()>> {
	let at = (number % MOST) as usize;
	let from = lists.iter().find(|l| l.list == number / MOST)?;
	let now = lists.last()?;
	let at = if from.list == now.list {
		at
	} else {
		let name = from.names.get(at)?;
		now.names.iter().position(|n| n == name)?
	};
	now.runs.get(at).copied().flatten()
}

#[component]
pub(crate) fn SystemMenu(actions: ShellActions) -> impl IntoView {
	let docs = use_documents();
	let open = use_open_servers();
	let files = crate::open_files::use_open_files();
	let selection = use_context::<Selection>();
	let sent = StoredValue::new(Vec::<Entries>::new());
	platform::on_menu(move |number| {
		if let Some(run) = sent.with_value(|lists| chosen(lists, number)) {
			run.run(());
		}
	});
	Effect::new(move |_| {
		docs.current.track();
		docs.active.track();
		docs.docs.track();
		open.track();
		files.recent.track();
		actions.theme.track();
		actions.look.track();
		actions.layout.results_beside.track();
		use_settings().commands.track();
		docs.aside.track();
		docs.below.track();
		if let Some(selection) = selection {
			selection.track();
		}
		let _ = (actions.layout.explorer_shown(), actions.layout.properties_shown());
		if let Some(window) = docs.window() {
			window.track();
		}
		let mut entries = Entries {
			list: sent.with_value(|lists| lists.last().map_or(0, |l| l.list)) % 1000 + 1,
			..Entries::default()
		};
		let menu = untrack(|| lists(&mut entries, actions));
		sent.update_value(|lists| {
			if lists.len() == REMEMBERED {
				lists.remove(0);
			}
			lists.push(entries);
		});
		platform::show_menu(&menu);
	});
}

impl WindowHandle {
	fn track(self) {
		self.ready.track();
		self.running.track();
		self.output.track();
		for switch in [
			self.actual_plan,
			self.live_stats,
			self.client_stats,
			self.sqlcmd,
			self.split,
			self.results_hidden,
		] {
			switch.track();
		}
	}
}

/// `{ words, settings, menus: [{ name, items }] }`, as `apps/desktop/src/menu.rs` reads it.
fn lists(all: &mut Entries, actions: ShellActions) -> JsValue {
	let menus = Array::new();
	for (top, name) in NAMES {
		let mut entries = items(top, actions);
		entries = with_own_keys(entries, &use_settings().commands.get_untracked());
		if top == Top::Edit {
			// The editor's three; here they are for text boxes too.
			let window = use_documents().window();
			for entry in &mut entries {
				if let MenuItem::Action {
					keys, run, disabled, ..
				} = entry
					&& let Some(what) = in_text(keys.as_ref())
				{
					*run = Callback::new(move |()| edit(what, window));
					*disabled = false;
				}
			}
		}
		let lines = lines(entries, name, all);
		match top {
			Top::Edit => {
				let own = [
					JsValue::NULL,
					own("cut", t!("Cut")),
					own("copy", t!("Copy")),
					own("paste", t!("Paste")),
				];
				for (at, line) in (2..).zip(own) {
					lines.splice(at, 0, &line);
				}
			}
			Top::View => {
				lines.push(&JsValue::NULL);
				lines.push(&own("fullscreen", t!("Full screen")));
			}
			Top::Window => {
				lines.unshift(&JsValue::NULL);
				lines.unshift(&own("minimize", t!("Minimize")));
			}
			_ => {}
		}
		menus.push(&object(&[("name", tr(name).into()), ("items", lines.into())]));
	}
	let words = object(&[
		("about", t!("About SSMW").into()),
		("settings", t!("Settings…").into()),
		("services", t!("Services").into()),
		("hide", t!("Hide SSMW").into()),
		("hideOthers", t!("Hide others").into()),
		("showAll", t!("Show all").into()),
		("quit", t!("Quit SSMW").into()),
	]);
	let docs = use_documents();
	let settings = all.number(
		"Settings".to_owned(),
		Some(Callback::new(move |()| docs.open_settings())),
	);
	object(&[("words", words), ("settings", settings.into()), ("menus", menus.into())])
}

/// What an entry of the Edit menu does in a text box, by its keys.
fn in_text(keys: &str) -> Option<&'static str> {
	Some(match keys {
		"Ctrl Z" => "undo",
		"Ctrl Y" => "redo",
		"Ctrl A" => "selectAll",
		_ => return None,
	})
}

/// In the text box with the focus, else in the editor of the query window in front.
fn edit(what: &'static str, window: Option<WindowHandle>) {
	let box_with_focus = document()
		.active_element()
		.is_some_and(|e| matches!(e.tag_name().as_str(), "INPUT" | "TEXTAREA"));
	if box_with_focus {
		if let Some(page) = document().dyn_ref::<web_sys::HtmlDocument>() {
			let _ = page.exec_command(what);
		}
	} else if let Some(window) = window {
		window.act.run(Action::Editor(what));
	}
}

/// An entry macOS does itself.
fn own(what: &str, name: &str) -> JsValue {
	object(&[("own", what.into()), ("name", name.into())])
}

/// `inside`: the names of the menus around these.
fn lines(items: Vec<MenuItem>, inside: &str, all: &mut Entries) -> Array {
	let lines = Array::new();
	for item in items {
		lines.push(&match item {
			MenuItem::Rule => JsValue::NULL,
			MenuItem::Sub { label, items, .. } => {
				let items = self::lines(items, &format!("{inside}\n{label}"), all);
				object(&[("name", label.into()), ("items", items.into())])
			}
			MenuItem::Action {
				label,
				keys,
				run,
				disabled,
				checked,
				..
			} => {
				let number = all.number(format!("{inside}\n{label}"), (!disabled).then_some(run));
				object(&[
					("name", label.into()),
					("number", number.into()),
					("keys", crate::features::shell::shortcuts::accelerator(&keys).into()),
					("enabled", (!disabled).into()),
					("checked", checked.into()),
				])
			}
		});
	}
	lines
}

fn object(parts: &[(&str, JsValue)]) -> JsValue {
	let object = Object::new();
	for (name, value) in parts {
		let _ = Reflect::set(&object, &(*name).into(), value);
	}
	object.unchecked_into()
}

#[cfg(test)]
mod tests {
	use leptos::prelude::*;

	use super::{Entries, MOST, chosen};

	#[test]
	fn a_choice_from_the_list_before_finds_its_entry_in_the_new_one() {
		Owner::new().with(|| {
			let did = StoredValue::new("");
			let list = |list, names: &[(&'static str, bool)]| {
				let mut all = Entries {
					list,
					..Entries::default()
				};
				for &(name, enabled) in names {
					all.number(
						name.to_owned(),
						enabled.then_some(Callback::new(move |()| did.set_value(name))),
					);
				}
				all
			};
			let lists = [
				list(1, &[("New", true), ("Run", true), ("Old file", true)]),
				list(2, &[("New", true), ("New file", true), ("Run", true), ("Stop", false)]),
			];
			let choose = |list: u32, at: u32| {
				did.set_value("nothing");
				if let Some(run) = chosen(&lists, list * MOST + at) {
					run.run(());
				}
				did.get_value()
			};
			assert_eq!(choose(2, 1), "New file");
			assert_eq!(choose(1, 1), "Run");
			assert_eq!(choose(1, 2), "nothing", "it is gone");
			assert_eq!(choose(2, 3), "nothing", "it can't be chosen");
			assert_eq!(choose(3, 0), "nothing", "nobody knows this list");
		});
	}
}
