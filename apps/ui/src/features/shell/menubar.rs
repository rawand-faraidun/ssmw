//! The menu bar: File, Edit, View, Query, Tools, Window, Help. The names are here at first paint; what is in a menu
//! is built when it opens (in a lazy chunk), for the workspace and the query window in front.

use leptos::prelude::*;
use ssmw_domain::identity::Role;
use ssmw_domain::logs::LogKind;
use ssmw_domain::server::Engine;
use ssmw_domain::settings::Look;
use ssmw_ui_kit::{Menu, MenuItem, start_edge, toward, tr};
use wasm_bindgen::JsCast;

use crate::documents::use_documents;
use crate::features::explorer::properties::Selection;
use crate::features::shell::command_palette::ShellActions;
use crate::platform::Picked;
use crate::window_handle::{Action, Output, WindowHandle};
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
	format!("menu-{top:?}")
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
						if open.with_untracked(|o| { o.is_some_and(|o| o.top != top && !matches!(o.top, Top::Theme | Top::All)) }) {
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
	let label = NAMES.iter().find(|(t, _)| *t == top).map_or(t!("Menu"), |(_, n)| tr(n));
	let on_side = Callback::new(move |step| open_beside(open, top, step));
	view! {
		<Menu
			items=untrack(|| items(top, actions))
			at=at
			label=label
			button=button_id(top)
			on_side=on_side
			on_close=Callback::new(move |()| open.set(None))
		/>
	}
	.into_any()
}

fn zooms(actions: ShellActions) -> Vec<MenuItem> {
	let look = actions.look;
	let now = look.get_untracked();
	let steps = crate::settings::ZOOMS
		.into_iter()
		.zip(["zoom-in", "zoom-out", "rotate-ccw"])
		.map(move |((name, keys, change), glyph)| {
			MenuItem::new(glyph, tr(name), move || look.update(|l| *l = change(*l)))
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
		Top::All => NAMES
			.into_iter()
			.map(|(top, name)| MenuItem::sub("", tr(name), items(top, actions)))
			.collect(),
		Top::File => {
			let link = crate::connection::use_link();
			let new_query = actions.new_query;
			let mut list = vec![
				MenuItem::new("plug", t!("Connect to server…"), move || docs.switch(None)),
				MenuItem::new("unplug", t!("Disconnect"), move || {
					if let Some(c) = connection {
						crate::workspace::disconnect(link, open, docs, c);
					}
				})
				.enabled(on_server),
				MenuItem::Rule,
			];
			if can_query {
				let files = crate::open_files::use_open_files();
				list.extend([
					MenuItem::new("file-code", t!("New query"), move || new_query.run(()))
						.keys("Ctrl Alt N")
						.enabled(on_server),
					MenuItem::new("folder-open", t!("Open file…"), move || files.ask()).keys("Ctrl O"),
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
				list.push(act("save", t!("Save"), Action::Save).keys("Ctrl S"));
				if crate::platform::files_stay() {
					list.push(act("file-pen", t!("Save as…"), Action::SaveAs).keys("Ctrl Shift S"));
				}
				list.extend([
					act("file-stack", t!("Save to Scripts…"), Action::SaveToScripts),
					MenuItem::Rule,
				]);
			}
			list.push(MenuItem::new("settings", t!("Settings"), move || docs.open_settings()));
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
				edit("search", t!("Find and replace…"), "find").keys("Ctrl F"),
				edit("arrow-right", t!("Go to line…"), "goToLine").keys("Ctrl G"),
				MenuItem::Rule,
				act("text-align-start", t!("Format"), Action::Format),
				edit("hash", t!("Comment lines"), "comment").keys("Ctrl K Ctrl C"),
				edit("eraser", t!("Uncomment lines"), "uncomment").keys("Ctrl K Ctrl U"),
				edit("arrow-up", t!("Upper case"), "upperCase").keys("Ctrl Shift U"),
				edit("arrow-down", t!("Lower case"), "lowerCase").keys("Ctrl Shift L"),
				MenuItem::Rule,
				edit("bookmark", t!("Toggle bookmark"), "bookmark").keys("Ctrl K Ctrl K"),
				edit("chevron-down", t!("Next bookmark"), "nextBookmark").keys("F2"),
				MenuItem::Rule,
				edit("list", t!("List members"), "complete").keys("Ctrl J"),
				act(
					"text-cursor-input",
					t!("Fill in template values…"),
					Action::TemplateValues,
				)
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
				.checked(untrack(|| layout.explorer_shown()))
				.keys("F8")
				.enabled(on_server),
				MenuItem::new("settings-2", t!("Properties"), move || {
					layout.toggle_properties();
				})
				.checked(untrack(|| layout.properties_shown()))
				.keys("F4")
				.enabled(on_server),
				MenuItem::new("list", t!("Object Explorer Details"), move || details.run(()))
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
					.checked(hidden.is_some_and(|h| !h.get_untracked()))
					.keys("Ctrl R")
					.enabled(in_query)
				},
				toggle("rows-3", t!("Split editor"), |w| w.split),
				MenuItem::Rule,
				MenuItem::sub("sun-moon", t!("Theme"), themes(actions)),
				MenuItem::sub("languages", t!("Language"), languages(actions)),
				MenuItem::sub("zoom-in", t!("Zoom"), zooms(actions)),
				MenuItem::new("search", t!("Search everything…"), move || palette.set(true)).keys("F1"),
				MenuItem::new("refresh-cw", t!("Refresh"), move || docs.request_refresh())
					.keys("F5")
					.enabled(on_server),
			];
			// Narrower, the layout hides the Properties pane.
			if !crate::layout::Layout::properties_fit() {
				items.retain(|i| !matches!(i, MenuItem::Action { keys: "F4", .. }));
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
			vec![
				act("play", t!("Execute"), Action::Execute)
					// The system's menu bar can't show F5 (`shortcuts::accelerator`).
					.keys(if crate::platform::menu_of_the_system() { "Ctrl E" } else { "F5" })
					.enabled(ready),
				act("square", t!("Stop"), Action::Stop)
					.keys("Alt Break")
					.enabled(window.is_some_and(|w| w.running.get_untracked())),
				act("check", t!("Parse"), Action::Parse).keys("Ctrl F5").enabled(ready),
				MenuItem::Rule,
				act("route", t!("Estimated plan"), Action::EstimatedPlan)
					.keys("Ctrl L")
					.enabled(ready),
				toggle("map", t!("Include actual plan"), |w| w.actual_plan).keys("Ctrl M"),
				toggle("activity", t!("Include live statistics"), |w| w.live_stats),
				toggle("chart-no-axes-column", t!("Include client statistics"), |w| {
					w.client_stats
				})
				.keys("Shift Alt S"),
				MenuItem::Rule,
				MenuItem::sub(
					"table-2",
					t!("Results to"),
					vec![
						results_to("", t!("Grid"), Output::Grid)
							.keys("Ctrl D")
							.enabled(in_query),
						results_to("", t!("Text"), Output::Text)
							.keys("Ctrl Alt T")
							.enabled(in_query),
						results_to("", t!("File"), Output::File)
							.keys("Ctrl Shift F")
							.enabled(in_query),
					],
				),
				toggle("variable", t!("SQLCMD mode"), |w| w.sqlcmd),
				act("plug-zap", t!("Change connection…"), Action::ChangeConnection)
					.keys("Ctrl Alt C")
					.enabled(in_query && !window.is_some_and(|w| w.running.get_untracked())),
				act("settings-2", t!("Query options…"), Action::Options).enabled(ready),
				MenuItem::Rule,
				MenuItem::new("server-cog", t!("New Query on Several Servers"), move || {
					docs.open_many_servers(Vec::new());
				})
				.enabled(can_query),
			]
		}
		Top::Tools => tools(can_write, can_query, on_prem),
		Top::Window => {
			let current = docs.active.get_untracked();
			let mut list: Vec<MenuItem> = vec![
				MenuItem::new("server", t!("Servers"), move || docs.switch(None))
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
			list.push(
				MenuItem::new("x", t!("Close"), move || docs.request_close(current))
					.keys(if crate::platform::every_key() { "Ctrl F4" } else { "" })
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
					let page = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/user-guide.md");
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

fn tools(can_write: bool, can_query: bool, on_prem: bool) -> Vec<MenuItem> {
	let docs = use_documents();
	let open = use_open_servers();
	let connection = docs.current.get_untracked();
	let server = connection.and_then(|c| open.with_untracked(|o| o.iter().find(|s| s.connection == c).cloned()));
	let database = use_context::<Selection>()
		.and_then(|s| s.get_untracked())
		.filter(|(c, _)| Some(*c) == connection)
		.and_then(|(_, node)| node.reference.database);
	let mut list = Vec::new();
	if let (Some(connection), Some(server)) = (connection, server) {
		let name = StoredValue::new(server.name);
		list.push(MenuItem::new("search", t!("Find object…"), move || docs.open_find(connection)).keys("Ctrl Alt F"));
		if can_write {
			list.push(MenuItem::new("activity", t!("Activity Monitor"), move || {
				name.with_value(|n| docs.open_activity_monitor(connection, n));
			}));
			list.push(MenuItem::new("chart-column", t!("Server reports"), move || {
				name.with_value(|n| docs.open_server_reports(connection, n));
			}));
			if on_prem {
				list.push(MenuItem::new("calendar-clock", t!("Job Activity Monitor"), move || {
					name.with_value(|n| docs.open_job_activity(connection, n));
				}));
			}
			if let Some(db) = database {
				let db = StoredValue::new(db);
				let title = |what: &str| format!("{what} · {}", db.get_value());
				list.extend([
					MenuItem::Rule,
					MenuItem::new("chart-column", title(t!("Reports")), move || {
						docs.open_reports(connection, db.get_value());
					}),
					MenuItem::new("gauge", title(t!("Query Store")), move || {
						docs.open_query_store(connection, db.get_value());
					}),
				]);
				if on_prem {
					list.push(MenuItem::new("archive", title(t!("Back up")), move || {
						docs.open_backup(connection, db.get_value());
					}));
				}
			}
			list.push(MenuItem::Rule);
			list.push(MenuItem::new("database", t!("New database…"), move || {
				docs.open_new_database(connection);
			}));
			if on_prem {
				list.extend([
					MenuItem::new("archive", t!("Back up databases…"), move || {
						docs.open_multi_backup(connection);
					}),
					MenuItem::new("archive-restore", t!("Restore database…"), move || {
						docs.open_restore(connection, None);
					}),
					MenuItem::new("history", t!("Backup history"), move || {
						docs.open_backup_history(connection, None);
					}),
					MenuItem::Rule,
					MenuItem::new("sliders-horizontal", t!("Server configuration"), move || {
						name.with_value(|n| docs.open_server_config(connection, n));
					}),
					MenuItem::new("file-text", t!("SQL Server log"), move || {
						docs.open_log(connection, LogKind::SqlServer, 0);
					}),
					MenuItem::new("file-text", t!("Agent log"), move || {
						docs.open_log(connection, LogKind::Agent, 0);
					}),
				]);
			}
			list.push(MenuItem::Rule);
		}
	}
	if can_query {
		list.push(MenuItem::new("file-stack", t!("Scripts"), move || docs.open_scripts()));
	}
	if can_write {
		list.push(MenuItem::new("braces", t!("Template Browser"), move || {
			docs.open_templates();
		}));
	}
	list.push(MenuItem::new("history", t!("Query history"), move || {
		docs.open_history();
	}));
	list.push(MenuItem::new("settings", t!("Settings"), move || docs.open_settings()));
	list
}
