//! The menu bar: File, Edit, View, Query, Tools, Window, Help. The names are here at first paint; what is in a menu
//! is built when it opens (in a lazy chunk), for the workspace and the query window in front.

use leptos::prelude::*;
use ssmw_domain::identity::Role;
use ssmw_domain::logs::LogKind;
use ssmw_domain::server::Engine;
use ssmw_domain::settings::{Commands, Look};
use ssmw_ui_kit::{Menu, MenuItem, start_edge, toward, tr};
use wasm_bindgen::JsCast;

use crate::documents::{Documents, HOME, InHand, use_documents};
use crate::features::explorer::properties::Selection;
use crate::features::shell::command_palette::ShellActions;
use crate::own_keys::OWN;
use crate::platform::Picked;
use crate::settings::use_settings;
use crate::window_handle::{Action, Output, TOOLS, WindowHandle};
use crate::workspace::use_open_servers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Top {
	File,
	Edit,
	View,
	Query,
	Tools,
	Window,
	Help,
	/// The theme button's.
	Theme,
	/// All of them, behind one button where there is no room for the names.
	All,
	/// A window's tab.
	Tab(u32),
	/// The buttons of the query windows' toolbar.
	Toolbar,
}

pub(crate) const NAMES: [(Top, &str); 7] = [
	(Top::File, n!("File")),
	(Top::Edit, n!("Edit")),
	(Top::View, n!("View")),
	(Top::Query, n!("Query")),
	(Top::Tools, n!("Tools")),
	(Top::Window, n!("Window")),
	(Top::Help, n!("Help")),
];

/// The open menu and where it hangs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Opened {
	pub(crate) top: Top,
	pub(crate) at: (f64, f64),
}

/// The id of a menu's button.
fn button_id(top: Top) -> String {
	match top {
		Top::Tab(id) => format!("doc-tab-{id}"),
		_ => format!("menu-{top:?}"),
	}
}

/// The open menu of the shell, for what opens one elsewhere.
#[derive(Clone, Copy)]
pub(crate) struct OpenMenu(pub(crate) RwSignal<Option<Opened>>);

impl OpenMenu {
	/// A context menu, where the pointer is.
	pub(crate) fn at(self, top: Top, ev: &leptos::ev::MouseEvent) {
		ev.prevent_default();
		self.0.set(Some(Opened {
			top,
			at: (f64::from(ev.client_x()), f64::from(ev.client_y())),
		}));
	}
}

/// Opens the menu `step` names after `top` (before it when negative), around the ends.
fn open_beside(open: RwSignal<Option<Opened>>, top: Top, step: i32) {
	let Some(here) = NAMES.iter().position(|(t, _)| *t == top) else {
		return;
	};
	let count = NAMES.len();
	let next = if step < 0 { here + count - 1 } else { here + 1 } % count;
	let top = NAMES[next].0;
	open_under(open, top, document().get_element_by_id(&button_id(top)).map(Into::into));
}

/// Opens `top` under the button `target`.
pub(crate) fn open_under(open: RwSignal<Option<Opened>>, top: Top, target: Option<web_sys::EventTarget>) {
	if let Some(el) = target.and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
		let rect = el.get_bounding_client_rect();
		open.set(Some(Opened {
			top,
			at: (start_edge(&rect, 0.0), rect.bottom() + 2.0),
		}));
	}
}

/// The names; the open menu itself is rendered by the shell.
#[component]
pub(crate) fn MenuNames(open: RwSignal<Option<Opened>>) -> impl IntoView {
	// One stop for Tab; the arrows go from name to name.
	let current = RwSignal::new(Top::File);
	let keys = move |ev: leptos::ev::KeyboardEvent| {
		let here = NAMES
			.iter()
			.position(|(t, _)| *t == current.get_untracked())
			.unwrap_or(0);
		let count = NAMES.len();
		let next = match toward(&ev.key()) {
			"ArrowRight" => (here + 1) % count,
			"ArrowLeft" => (here + count - 1) % count,
			"Home" => 0,
			"End" => count - 1,
			"ArrowDown" => {
				ev.prevent_default();
				open_under(open, NAMES[here].0, ev.target());
				return;
			}
			_ => return,
		};
		ev.prevent_default();
		focus_name(NAMES[next].0);
	};
	let names = NAMES
		.into_iter()
		.map(|(top, name)| {
			let is_open = move || open.get().is_some_and(|o| o.top == top);
			view! {
				<button
					id=button_id(top)
					class="menubar-menu"
					role="menuitem"
					aria-haspopup="menu"
					tabindex=move || if current.get() == top { "0" } else { "-1" }
					on:focus=move |_| current.set(top)
					aria-expanded=move || is_open().to_string()
					on:click=move |ev| {
						if is_open() {
							open.set(None);
						} else {
							open_under(open, top, ev.current_target());
						}
					}
					// With one menu open, the others open as the pointer passes.
					on:mouseenter=move |ev| {
						if open.with_untracked(|o| { o.is_some_and(|o| o.top != top && NAMES.iter().any(|(t, _)| *t == o.top)) }) {
							open_under(open, top, ev.current_target());
						}
					}
				>
					{tr(name)}
				</button>
			}
		})
		.collect_view();
	// F10 goes to the names, Alt and a first letter opens one (Option types characters on a Mac, so it stays out there).
	let shortcuts = window_event_listener(leptos::ev::keydown, move |ev| {
		if ev.ctrl_key() || ev.meta_key() || ev.shift_key() || ev.default_prevented() {
			return;
		}
		// By the key's place where the keyboard types other letters, as a Kurdish one does.
		let key = match ev.key() {
			key if key.is_ascii() => key,
			_ => ev.code().trim_start_matches("Key").to_owned(),
		};
		if key == "F10" && !ev.alt_key() {
			ev.prevent_default();
			focus_name(current.get_untracked());
		} else if ev.alt_key()
			&& let Some((top, _)) = NAMES.iter().find(|(_, name)| name[..1].eq_ignore_ascii_case(&key))
		{
			ev.prevent_default();
			open_under(
				open,
				*top,
				document().get_element_by_id(&button_id(*top)).map(Into::into),
			);
		}
	});
	on_cleanup(move || shortcuts.remove());
	view! {
		<div class="menubar-names" role="menubar" aria-label=t!("Menu") on:keydown=keys>
			{names}
		</div>
		<button
			id=button_id(Top::All)
			class="menubar-all"
			aria-haspopup="menu"
			on:click=move |ev| open_under(open, Top::All, ev.current_target())
		>
			{t!("Menu")}
		</button>
	}
}

fn focus_name(top: Top) {
	let name = document().get_element_by_id(&button_id(top));
	ssmw_ui_kit::refocus(name.and_then(|n| n.dyn_into().ok()));
}

/// The open menu (lazy chunk).
pub(crate) fn menu(open: RwSignal<Option<Opened>>, actions: ShellActions) -> AnyView {
	let Some(Opened { top, at }) = open.get() else {
		return ().into_any();
	};
	let label = match top {
		Top::Toolbar => t!("Buttons of the toolbar"),
		_ => NAMES.iter().find(|(t, _)| *t == top).map_or(t!("Menu"), |(_, n)| tr(n)),
	};
	let on_side = Callback::new(move |step| open_beside(open, top, step));
	view! {
		<Menu
			items=untrack(|| with_own_keys(items(top, actions), &use_settings().commands.get_untracked()))
			at=at
			label=label
			button=button_id(top)
			on_side=on_side
			on_close=Callback::new(move |()| open.set(None))
		/>
	}
	.into_any()
}

/// The lists with the keys the user gave to commands.
pub(crate) fn with_own_keys(mut items: Vec<MenuItem>, own: &Commands) -> Vec<MenuItem> {
	if own.keys.is_empty() {
		return items;
	}
	for item in &mut items {
		match item {
			MenuItem::Action { id, keys, .. } if !id.is_empty() => {
				if let Some(own) = own.keys_of(id) {
					*keys = own.to_owned().into();
				} else if own.of_keys(keys).is_some() {
					// Another command has them now.
					*keys = "".into();
				}
			}
			MenuItem::Sub { items, .. } => *items = with_own_keys(std::mem::take(items), own),
			_ => {}
		}
	}
	items
}

/// Runs a command by its name, if it can run now (lazy chunk).
pub(crate) fn run_command(name: &str, actions: ShellActions) {
	fn find(items: Vec<MenuItem>, name: &str) -> Option<Callback<()>> {
		items.into_iter().find_map(|item| match item {
			MenuItem::Action { id, run, disabled, .. } if id == name && !disabled => Some(run),
			MenuItem::Sub { items, .. } => find(items, name),
			_ => None,
		})
	}
	untrack(|| {
		if let Some(run) = NAMES.iter().find_map(|(top, _)| find(items(*top, actions), name)) {
			run.run(());
		}
	});
}

/// A command as the settings list it: its name, its text and its usual keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Command {
	pub(crate) id: &'static str,
	pub(crate) label: String,
	pub(crate) keys: String,
}

/// Every command that can have keys, by menu.
pub(crate) fn commands(actions: ShellActions) -> Vec<(&'static str, Vec<Command>)> {
	fn collect(items: Vec<MenuItem>, all: &mut Vec<Command>) {
		for item in items {
			match item {
				MenuItem::Action { id, label, keys, .. } if !id.is_empty() => {
					// "Save" and the like stand in one menu only, but the tools depend on the server.
					if all.iter().all(|c| c.id != id) {
						all.push(Command {
							id,
							label,
							keys: keys.into_owned(),
						});
					}
				}
				MenuItem::Sub { label, items, .. } => {
					let from = all.len();
					collect(items, all);
					for command in &mut all[from..] {
						command.label = format!("{label} › {}", command.label);
					}
				}
				_ => {}
			}
		}
	}
	untrack(|| {
		NAMES
			.iter()
			.map(|(top, name)| {
				let mut all = Vec::new();
				let list = match top {
					// All of them, also those the server in front doesn't have. None of these is ever run.
					Top::Tools => tools(true, true, true, Some((0, String::new())), Some(String::new())),
					_ => items(*top, actions),
				};
				collect(list, &mut all);
				(*name, all)
			})
			.filter(|(_, all)| !all.is_empty())
			.collect()
	})
}

fn zooms(actions: ShellActions) -> Vec<MenuItem> {
	let look = actions.look;
	let now = look.get_untracked();
	let steps = crate::settings::ZOOMS
		.into_iter()
		.zip([
			("zoom-in", "zoom-in"),
			("zoom-out", "zoom-out"),
			("rotate-ccw", "zoom-normal"),
		])
		.map(move |((name, keys, change), (glyph, id))| {
			MenuItem::new(glyph, tr(name), move || look.update(|l| *l = change(*l)))
				.id(id)
				.keys(keys)
				.enabled(change(now) != now)
		});
	let sizes = Look::SCALES.into_iter().map(move |scale| {
		MenuItem::new("", format!("{scale}%"), move || look.update(|l| l.scale = scale)).checked(now.scale == scale)
	});
	steps.chain([MenuItem::Rule]).chain(sizes).collect()
}

fn themes(actions: ShellActions) -> Vec<MenuItem> {
	crate::settings::THEMES
		.iter()
		.map(|&(t, name)| {
			let theme = actions.theme;
			MenuItem::new("", tr(name), move || theme.set(t)).checked(theme.get_untracked() == t)
		})
		.collect()
}

fn languages(actions: ShellActions) -> Vec<MenuItem> {
	let now = crate::language::current();
	crate::language::LANGUAGES
		.into_iter()
		.map(|l| MenuItem::new("", l.name, move || actions.speak.run(l.tag)).checked(l == now))
		.collect()
}

#[allow(clippy::too_many_lines, reason = "one list per menu, read top to bottom")]
pub(crate) fn items(top: Top, actions: ShellActions) -> Vec<MenuItem> {
	let docs = use_documents();
	let open = use_open_servers();
	let can_write = use_context::<Role>().is_some_and(Role::can_write);
	let can_query = use_context::<Role>().is_some_and(Role::can_open_query_windows);
	let connection = docs.current.get_untracked();
	let server = connection.and_then(|c| open.with_untracked(|o| o.iter().find(|s| s.connection == c).cloned()));
	let on_server = server.is_some();
	let on_prem = server
		.as_ref()
		.is_some_and(|s| s.info.engine != Engine::AzureSqlDatabase);
	let window = docs.window();
	let in_query = window.is_some();
	// An action of the query window in front.
	let act = |icon: &'static str, label: &str, action: Action| {
		MenuItem::new(icon, label, move || {
			if let Some(w) = window {
				w.act.run(action);
			}
		})
		.enabled(in_query)
	};
	let toggle = |icon: &'static str, label: &str, pick: fn(WindowHandle) -> RwSignal<bool>| {
		let signal = window.map(pick);
		MenuItem::new(icon, label, move || {
			if let Some(s) = signal {
				s.update(|on| *on = !*on);
			}
		})
		.checked(signal.is_some_and(|s| s.get_untracked()))
		.enabled(in_query)
	};
	let ready = window.is_some_and(|w| w.ready.get_untracked());
	let layout = actions.layout;
	match top {
		Top::Theme => themes(actions),
		Top::Tab(id) => of_tab(docs, id),
		Top::Toolbar => of_toolbar(docs),
		Top::All => NAMES
			.into_iter()
			.map(|(top, name)| MenuItem::sub("", tr(name), items(top, actions)))
			.collect(),
		Top::File => {
			let link = crate::connection::use_link();
			let new_query = actions.new_query;
			let mut list = vec![
				MenuItem::new("plug", t!("Connect to server…"), move || docs.switch(None)).id("connect"),
				MenuItem::new("unplug", t!("Disconnect"), move || {
					if let Some(c) = connection {
						crate::workspace::disconnect(link, open, docs, c);
					}
				})
				.id("disconnect")
				.enabled(on_server),
				MenuItem::Rule,
			];
			if can_query {
				let files = crate::open_files::use_open_files();
				list.extend([
					MenuItem::new("file-code", t!("New query"), move || new_query.run(()))
						.id("new-query")
						.keys("Ctrl Alt N")
						.enabled(on_server),
					MenuItem::new("folder-open", t!("Open file…"), move || files.ask())
						.id("open-file")
						.keys("Ctrl O"),
				]);
				let recent = files.recent.get_untracked();
				if !recent.is_empty() {
					let open = recent
						.into_iter()
						.map(|file| MenuItem::new("", file.place(), move || files.open(vec![Picked::Place(file.clone())])));
					let clear = MenuItem::new("eraser", t!("Clear this list"), move || files.forget_recent());
					list.push(MenuItem::sub(
						"history",
						t!("Recent files"),
						open.chain([MenuItem::Rule, clear]).collect(),
					));
				}
				list.push(MenuItem::Rule);
				list.push(act("save", t!("Save"), Action::Save).id("save").keys("Ctrl S"));
				if crate::platform::files_stay() {
					list.push(
						act("file-pen", t!("Save as…"), Action::SaveAs)
							.id("save-as")
							.keys("Ctrl Shift S"),
					);
				}
				list.extend([
					act("file-stack", t!("Save to Scripts…"), Action::SaveToScripts).id("save-to-scripts"),
					MenuItem::Rule,
				]);
			}
			list.push(MenuItem::new("settings", t!("Settings"), move || docs.open_settings()).id("settings"));
			if let Some(sign_out) = actions.sign_out {
				list.push(MenuItem::new("log-out", t!("Sign out"), move || sign_out.run(())));
			}
			list
		}
		Top::Edit => {
			let edit = |icon: &'static str, label: &str, name: &'static str| act(icon, label, Action::Editor(name));
			vec![
				edit("undo-2", t!("Undo"), "undo").keys("Ctrl Z"),
				edit("rotate-ccw", t!("Redo"), "redo").keys("Ctrl Y"),
				MenuItem::Rule,
				edit("square-terminal", t!("Select all"), "selectAll").keys("Ctrl A"),
				edit("search", t!("Find and replace…"), "find")
					.id("find")
					.keys("Ctrl F"),
				edit("arrow-right", t!("Go to line…"), "goToLine")
					.id("go-to-line")
					.keys("Ctrl G"),
				MenuItem::Rule,
				act("text-align-start", t!("Format"), Action::Format).id("format"),
				edit("hash", t!("Comment lines"), "comment")
					.id("comment")
					.keys("Ctrl K Ctrl C"),
				edit("eraser", t!("Uncomment lines"), "uncomment")
					.id("uncomment")
					.keys("Ctrl K Ctrl U"),
				edit("arrow-up", t!("Upper case"), "upperCase")
					.id("upper-case")
					.keys("Ctrl Shift U"),
				edit("arrow-down", t!("Lower case"), "lowerCase")
					.id("lower-case")
					.keys("Ctrl Shift L"),
				MenuItem::Rule,
				edit("bookmark", t!("Toggle bookmark"), "bookmark")
					.id("bookmark")
					.keys("Ctrl K Ctrl K"),
				edit("chevron-down", t!("Next bookmark"), "nextBookmark")
					.id("next-bookmark")
					.keys("F2"),
				MenuItem::Rule,
				edit("list", t!("List members"), "complete")
					.id("list-members")
					.keys("Ctrl J"),
				act(
					"text-cursor-input",
					t!("Fill in template values…"),
					Action::TemplateValues,
				)
				.id("template-values")
				.keys("Ctrl Shift M"),
			]
		}
		Top::View => {
			let details = actions.open_details;
			let palette = actions.palette;
			let mut items = vec![
				MenuItem::new("folder-tree", t!("Object Explorer"), move || {
					layout.toggle_explorer();
				})
				.id("object-explorer")
				.checked(untrack(|| layout.explorer_shown()))
				.keys("F8")
				.enabled(on_server),
				MenuItem::new("settings-2", t!("Properties"), move || {
					layout.toggle_properties();
				})
				.id("properties")
				.checked(untrack(|| layout.properties_shown()))
				.keys("F4")
				.enabled(on_server),
				MenuItem::new("list", t!("Object Explorer Details"), move || details.run(()))
					.id("object-details")
					.keys("F7")
					.enabled(on_server),
				MenuItem::Rule,
				{
					let hidden = window.map(|w| w.results_hidden);
					MenuItem::new("panels-top-left", t!("Results"), move || {
						if let Some(h) = hidden {
							h.update(|h| *h = !*h);
						}
					})
					.id("results")
					.checked(hidden.is_some_and(|h| !h.get_untracked()))
					.keys("Ctrl R")
					.enabled(in_query)
				},
				{
					let beside = layout.results_beside;
					MenuItem::new("panel-right", t!("Results beside the script"), move || {
						beside.update(|b| *b = !*b);
					})
					.id("results-beside")
					.checked(beside.get_untracked())
				},
				toggle("rows-3", t!("Split editor"), |w| w.split).id("split-editor"),
				MenuItem::Rule,
				MenuItem::sub("sun-moon", t!("Theme"), themes(actions)),
				MenuItem::sub("languages", t!("Language"), languages(actions)),
				MenuItem::sub("zoom-in", t!("Zoom"), zooms(actions)),
				MenuItem::new("search", t!("Search everything…"), move || palette.set(true))
					.id("search")
					.keys("F1"),
				MenuItem::new("refresh-cw", t!("Refresh"), move || docs.request_refresh())
					.id("refresh")
					.keys("F5")
					.enabled(on_server),
			];
			// Narrower, the layout hides the Properties pane.
			if !crate::layout::Layout::properties_fit() {
				items.retain(|i| !matches!(i, MenuItem::Action { id: "properties", .. }));
			}
			items
		}
		Top::Query => {
			let output = window.map(|w| w.output);
			let results_to = |icon: &'static str, label: &str, to: Output| {
				MenuItem::new(icon, label, move || {
					if let Some(o) = output {
						o.set(to);
					}
				})
				.checked(output.is_some_and(|o| o.get_untracked() == to))
			};
			let own = own_queries(window);
			let mut list = vec![
				act("play", t!("Execute"), Action::Execute)
					.id("execute")
					// The system's menu bar can't show F5 (`shortcuts::accelerator`).
					.keys(if crate::platform::menu_of_the_system() { "Ctrl E" } else { "F5" })
					.enabled(ready),
				act("square", t!("Stop"), Action::Stop)
					.id("stop")
					.keys("Alt Break")
					.enabled(window.is_some_and(|w| w.running.get_untracked())),
				act("check", t!("Parse"), Action::Parse)
					.id("parse")
					.keys("Ctrl F5")
					.enabled(ready),
				MenuItem::Rule,
				act("route", t!("Estimated plan"), Action::EstimatedPlan)
					.id("estimated-plan")
					.keys("Ctrl L")
					.enabled(ready),
				toggle("map", t!("Include actual plan"), |w| w.actual_plan)
					.id("actual-plan")
					.keys("Ctrl M"),
				toggle("activity", t!("Include live statistics"), |w| w.live_stats).id("live-statistics"),
				toggle("chart-no-axes-column", t!("Include client statistics"), |w| {
					w.client_stats
				})
				.id("client-statistics")
				.keys("Shift Alt S"),
				MenuItem::Rule,
				MenuItem::sub(
					"table-2",
					t!("Results to"),
					vec![
						results_to("", t!("Grid"), Output::Grid)
							.id("results-to-grid")
							.keys("Ctrl D")
							.enabled(in_query),
						results_to("", t!("Text"), Output::Text)
							.id("results-to-text")
							.keys("Ctrl Alt T")
							.enabled(in_query),
						results_to("", t!("File"), Output::File)
							.id("results-to-file")
							.keys("Ctrl Shift F")
							.enabled(in_query),
					],
				),
				toggle("variable", t!("SQLCMD mode"), |w| w.sqlcmd).id("sqlcmd"),
				act("plug-zap", t!("Change connection…"), Action::ChangeConnection)
					.id("change-connection")
					.keys("Ctrl Alt C")
					.enabled(in_query && !window.is_some_and(|w| w.running.get_untracked())),
				act("settings-2", t!("Query options…"), Action::Options)
					.id("query-options")
					.enabled(ready),
				MenuItem::sub("panels-top-left", t!("Toolbar"), of_toolbar(docs)),
				MenuItem::Rule,
				MenuItem::new("server-cog", t!("New Query on Several Servers"), move || {
					docs.open_many_servers(Vec::new());
				})
				.id("several-servers")
				.enabled(can_query),
			];
			if !own.is_empty() {
				list.push(MenuItem::sub("star", t!("Own queries"), own));
			}
			list
		}
		Top::Tools => {
			let database = use_context::<Selection>()
				.and_then(|s| s.get_untracked())
				.filter(|(c, _)| Some(*c) == connection)
				.and_then(|(_, node)| node.reference.database);
			tools(
				can_write,
				can_query,
				on_prem,
				server.map(|s| (s.connection, s.name)),
				database,
			)
		}
		Top::Window => {
			let current = docs.active.get_untracked();
			let mut list: Vec<MenuItem> = vec![
				MenuItem::new("server", t!("Servers"), move || docs.switch(None))
					.id("servers")
					.keys("Alt 1")
					.checked(connection.is_none()),
			];
			for s in open.get_untracked() {
				let c = s.connection;
				list.push(MenuItem::new("server", s.name, move || docs.switch(Some(c))).checked(connection == Some(c)));
			}
			list.push(MenuItem::Rule);
			let here: Vec<_> = docs
				.docs
				.get_untracked()
				.into_iter()
				.filter(|d| d.owner == connection && d.closable)
				.collect();
			for d in &here {
				let id = d.id;
				list.push(MenuItem::new(d.kind.icon(), d.title.clone(), move || docs.active.set(id)).checked(id == current));
			}
			list.push(MenuItem::Rule);
			let app = crate::platform::every_key();
			let several = docs
				.docs
				.with_untracked(|d| d.iter().filter(|d| d.owner == connection).count() > 1);
			let step = |by| move || crate::features::shell::shortcuts::step(docs, by);
			list.extend([
				MenuItem::new("arrow-right", t!("Next window"), step(1))
					.id("next-window")
					.keys(if app { "Ctrl Tab" } else { "" })
					.enabled(several),
				MenuItem::new("arrow-left", t!("Previous window"), step(-1))
					.id("previous-window")
					.keys(if app { "Ctrl Shift Tab" } else { "" })
					.enabled(several),
				MenuItem::Rule,
			]);
			list.extend(moving(docs, current));
			list.push(MenuItem::Rule);
			list.push(
				MenuItem::new("x", t!("Close"), move || docs.request_close(current))
					.id("close-window")
					.keys(if app { "Ctrl F4" } else { "" })
					.enabled(here.iter().any(|d| d.id == current)),
			);
			list
		}
		Top::Help => {
			let palette = actions.palette;
			let docs = use_documents();
			let updates = use_context::<crate::updates::Updates>()
				.filter(|u| u.state.with_untracked(|s| *s != crate::updates::State::Off))
				.map(|updates| {
					MenuItem::new("refresh-cw", t!("Look for a newer version…"), move || {
						updates.asked.set(true);
						updates.look();
						docs.open_settings();
					})
				});
			let mut list = vec![
				MenuItem::new("search", t!("Search everything…"), move || palette.set(true)).keys("F1"),
				MenuItem::new("external-link", t!("User guide"), move || {
					// The one of this version.
					let page = concat!(
						env!("CARGO_PKG_REPOSITORY"),
						"/blob/v",
						env!("CARGO_PKG_VERSION"),
						"/docs/guide/README.md"
					);
					crate::platform::open_link(page);
				}),
				MenuItem::new("external-link", t!("Report a problem"), move || {
					crate::platform::open_link(concat!(env!("CARGO_PKG_REPOSITORY"), "/issues"));
				}),
				MenuItem::Rule,
			];
			list.extend(updates);
			list.push(MenuItem::new("info", concat!("SSMW ", env!("CARGO_PKG_VERSION")), || ()).enabled(false));
			list
		}
	}
}

/// Where a window can go: beside the others, below them, back.
fn moving(docs: Documents, id: u32) -> [MenuItem; 3] {
	let owner = docs
		.docs
		.with_untracked(|d| d.iter().find(|d| d.id == id).map(|d| d.owner));
	let company = docs
		.docs
		.with_untracked(|d| d.iter().filter(|d| Some(d.owner) == owner).count() > 1);
	let aside = docs.aside.with_untracked(|a| a.contains(&id));
	let below = docs.below.get_untracked();
	let can = company && id != HOME;
	[
		MenuItem::new("columns-2", t!("Move to the side"), move || docs.put_aside(id, false))
			.id("move-beside")
			.enabled(can && (!aside || below)),
		MenuItem::new("rows-3", t!("Move below"), move || docs.put_aside(id, true))
			.id("move-below")
			.enabled(can && (!aside || !below)),
		MenuItem::new("undo-2", t!("Move back"), move || docs.put_back(id))
			.id("move-back")
			.enabled(aside),
	]
}

/// The menu of a window's tab.
fn of_tab(docs: Documents, id: u32) -> Vec<MenuItem> {
	let window = docs.windows.with_untracked(|w| w.get(&id).copied());
	let closable = docs.docs.with_untracked(|d| d.iter().any(|d| d.id == id && d.closable));
	let act = move |icon: &'static str, label: &str, action: Action| {
		window.map(|w| MenuItem::new(icon, label, move || w.act.run(action)))
	};
	let mut list = Vec::new();
	list.extend(act("save", t!("Save"), Action::Save));
	list.extend(act("copy-plus", t!("Duplicate"), Action::Duplicate));
	if closable {
		let pinned = docs.pinned.with_untracked(|p| p.contains(&id));
		list.extend([
			MenuItem::new("pencil", t!("Rename the tab"), move || {
				docs.in_hand.set(Some((InHand::Renamed, id)));
			}),
			MenuItem::new("pin", t!("Pin the tab"), move || docs.toggle_pin(id)).checked(pinned),
			MenuItem::Rule,
		]);
	}
	list.extend(moving(docs, id));
	list.push(MenuItem::Rule);
	if closable {
		list.push(MenuItem::new("x", t!("Close"), move || docs.request_close(id)));
	}
	list.extend([
		MenuItem::new("", t!("Close the others"), move || docs.close_all(|other| other != id)),
		MenuItem::new("", t!("Close what is saved"), move || {
			let unsaved = docs.unsaved.get_untracked();
			docs.close_all(|other| !unsaved.contains(&other));
		}),
		MenuItem::new("", t!("Close all"), move || docs.close_all(|_| true)),
	]);
	list
}

/// What the toolbar of query windows can have, ticked where it has it.
fn of_toolbar(docs: Documents) -> Vec<MenuItem> {
	let commands = use_settings().commands;
	let now = commands.get_untracked();
	let mut list: Vec<MenuItem> = TOOLS
		.iter()
		.map(|tool| {
			let id = tool.id;
			let on = now.toolbar.iter().any(|t| t == id);
			MenuItem::new(tool.icon, tr(tool.name).trim_end_matches('…'), move || {
				commands.update(|c| {
					if c.toolbar.iter().any(|t| t == id) {
						c.toolbar.retain(|t| t != id);
					} else {
						c.toolbar.push(id.to_owned());
					}
				});
			})
			.checked(on)
		})
		.collect();
	list.push(MenuItem::Rule);
	for (at, query) in now.queries.iter().enumerate() {
		if !query.text.is_empty() {
			list.push(
				MenuItem::new("star", query.label(at), move || {
					commands.update(|c| {
						if let Some(q) = c.queries.get_mut(at) {
							q.in_toolbar = !q.in_toolbar;
						}
					});
				})
				.checked(query.in_toolbar),
			);
		}
	}
	list.push(MenuItem::Rule);
	let show = use_context::<crate::own_keys::Catching>();
	list.push(MenuItem::new("keyboard", t!("Own queries and keys…"), move || {
		if let Some(show) = show {
			show.asked.set(true);
		}
		docs.open_settings();
	}));
	list
}

/// The user's own queries, for the window in front.
fn own_queries(window: Option<WindowHandle>) -> Vec<MenuItem> {
	let ready = window.is_some_and(|w| w.ready.get_untracked());
	use_settings().commands.with_untracked(|c| {
		c.queries
			.iter()
			.enumerate()
			.zip(OWN)
			.filter(|((_, query), _)| !query.text.is_empty())
			.map(|((at, query), id)| {
				MenuItem::new("star", query.label(at), move || {
					if let Some(w) = window {
						w.act.run(Action::Own(at));
					}
				})
				.id(id)
				.enabled(ready)
			})
			.collect()
	})
}

fn tools(
	can_write: bool,
	can_query: bool,
	on_prem: bool,
	server: Option<(ssmw_protocol::ConnectionId, String)>,
	database: Option<String>,
) -> Vec<MenuItem> {
	let docs = use_documents();
	let mut list = Vec::new();
	if let Some((connection, name)) = server {
		let name = StoredValue::new(name);
		list.push(
			MenuItem::new("search", t!("Find object…"), move || docs.open_find(connection))
				.id("find-object")
				.keys("Ctrl Alt F"),
		);
		if can_write {
			list.push(
				MenuItem::new("activity", t!("Activity Monitor"), move || {
					name.with_value(|n| docs.open_activity_monitor(connection, n));
				})
				.id("activity-monitor"),
			);
			list.push(
				MenuItem::new("chart-column", t!("Server reports"), move || {
					name.with_value(|n| docs.open_server_reports(connection, n));
				})
				.id("server-reports"),
			);
			if on_prem {
				list.push(
					MenuItem::new("calendar-clock", t!("Job Activity Monitor"), move || {
						name.with_value(|n| docs.open_job_activity(connection, n));
					})
					.id("job-activity"),
				);
			}
			if let Some(db) = database {
				let db = StoredValue::new(db);
				let title = |what: &str| match db.get_value() {
					db if db.is_empty() => what.to_owned(),
					db => format!("{what} · {db}"),
				};
				list.extend([
					MenuItem::Rule,
					MenuItem::new("chart-column", title(t!("Reports")), move || {
						docs.open_reports(connection, db.get_value());
					})
					.id("reports"),
					MenuItem::new("gauge", title(t!("Query Store")), move || {
						docs.open_query_store(connection, db.get_value());
					})
					.id("query-store"),
				]);
				if on_prem {
					list.push(
						MenuItem::new("archive", title(t!("Back up")), move || {
							docs.open_backup(connection, db.get_value());
						})
						.id("back-up"),
					);
				}
			}
			list.push(MenuItem::Rule);
			list.push(
				MenuItem::new("database", t!("New database…"), move || {
					docs.open_new_database(connection);
				})
				.id("new-database"),
			);
			if on_prem {
				list.extend([
					MenuItem::new("archive", t!("Back up databases…"), move || {
						docs.open_multi_backup(connection);
					})
					.id("back-up-several"),
					MenuItem::new("archive-restore", t!("Restore database…"), move || {
						docs.open_restore(connection, None);
					})
					.id("restore"),
					MenuItem::new("history", t!("Backup history"), move || {
						docs.open_backup_history(connection, None);
					})
					.id("backup-history"),
					MenuItem::Rule,
					MenuItem::new("sliders-horizontal", t!("Server configuration"), move || {
						name.with_value(|n| docs.open_server_config(connection, n));
					})
					.id("server-configuration"),
					MenuItem::new("file-text", t!("SQL Server log"), move || {
						docs.open_log(connection, LogKind::SqlServer, 0);
					})
					.id("server-log"),
					MenuItem::new("file-text", t!("Agent log"), move || {
						docs.open_log(connection, LogKind::Agent, 0);
					})
					.id("agent-log"),
				]);
			}
			list.push(MenuItem::Rule);
		}
	}
	if can_query {
		list.push(MenuItem::new("file-stack", t!("Scripts"), move || docs.open_scripts()).id("scripts"));
	}
	if can_write {
		list.push(
			MenuItem::new("braces", t!("Template Browser"), move || {
				docs.open_templates();
			})
			.id("templates"),
		);
	}
	list.push(
		MenuItem::new("history", t!("Query history"), move || {
			docs.open_history();
		})
		.id("history"),
	);
	list.push(MenuItem::new("settings", t!("Settings"), move || docs.open_settings()));
	list
}
