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

/// Numbers of one list. The next list has others, so a choice from an old one does nothing.
const MOST: u32 = 10_000;

#[component]
pub(crate) fn SystemMenu(actions: ShellActions) -> impl IntoView {
	let docs = use_documents();
	let open = use_open_servers();
	let files = crate::open_files::use_open_files();
	let selection = use_context::<Selection>();
	let chosen = StoredValue::new((0_u32, Vec::<Callback<()>>::new()));
	platform::on_menu(move |number| {
		let (list, at) = (number / MOST, number % MOST);
		let run = chosen.with_value(|(now, runs)| (*now == list).then(|| runs.get(at as usize).copied()).flatten());
		if let Some(run) = run {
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
		let list = chosen.with_value(|(list, _)| list % 1000 + 1);
		let mut runs = Vec::new();
		let menu = untrack(|| lists(list, &mut runs, actions));
		chosen.set_value((list, runs));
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
fn lists(list: u32, runs: &mut Vec<Callback<()>>, actions: ShellActions) -> JsValue {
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
		let lines = lines(entries, list, runs);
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
	let settings = number(list, runs, Callback::new(move |()| docs.open_settings()));
	object(&[("words", words), ("settings", settings), ("menus", menus.into())])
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

fn lines(items: Vec<MenuItem>, list: u32, runs: &mut Vec<Callback<()>>) -> Array {
	let all = Array::new();
	for item in items {
		all.push(&match item {
			MenuItem::Rule => JsValue::NULL,
			MenuItem::Sub { label, items, .. } => {
				object(&[("name", label.into()), ("items", lines(items, list, runs).into())])
			}
			MenuItem::Action {
				label,
				keys,
				run,
				disabled,
				checked,
				..
			} => object(&[
				("name", label.into()),
				("number", number(list, runs, run)),
				("keys", crate::features::shell::shortcuts::accelerator(&keys).into()),
				("enabled", (!disabled).into()),
				("checked", checked.into()),
			]),
		});
	}
	all
}

fn number(list: u32, runs: &mut Vec<Callback<()>>, run: Callback<()>) -> JsValue {
	let at = u32::try_from(runs.len()).unwrap_or(MOST - 1);
	runs.push(run);
	(list * MOST + at).into()
}

fn object(parts: &[(&str, JsValue)]) -> JsValue {
	let object = Object::new();
	for (name, value) in parts {
		let _ = Reflect::set(&object, &(*name).into(), value);
	}
	object.unchecked_into()
}
