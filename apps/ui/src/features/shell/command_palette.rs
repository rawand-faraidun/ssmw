//! Search everything (F1 or Ctrl+Shift+P): the database objects of the server in front, the app's commands, open
//! windows, saved scripts and servers by name. Typing narrows the list (every word must appear), ↑/↓ choose, Enter
//! opens, Alt+Enter shows what else an object can do, `>` keeps to commands, Escape closes and gives focus back.
//!
//! Loaded on first use (see `lazy.rs`); the list is built when it opens, for the workspace in front.

use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::Role;
use ssmw_domain::logs::LogKind;
use ssmw_domain::objects::{ObjectKind, ObjectNode};
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, ExplorerCall, QueryCall, Reply};
use ssmw_ui_kit::{icon, start_edge, tr};

use crate::connection::{Api, use_link};
use crate::documents::{DocKind, Documents, use_documents};
use crate::features::explorer::menu::{MenuRequest, is_row_source, open_rows, use_explorer_menu};
use crate::features::explorer::properties::Selection;
use crate::features::explorer::tree::kind_icon;
use crate::layout::Layout;
use crate::workspace::use_open_servers;

/// Objects listed at most; more letters find the rest.
const OBJECTS: usize = 50;

/// What an entry is: the groups of the list, in this order, and its tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
	Objects,
	Commands,
	/// Open windows and saved scripts.
	Queries,
	Servers,
}

impl Group {
	const ALL: [Self; 4] = [Self::Objects, Self::Commands, Self::Queries, Self::Servers];

	fn name(self) -> &'static str {
		match self {
			Self::Objects => t!("Objects"),
			Self::Commands => t!("Commands"),
			Self::Queries => t!("Queries"),
			Self::Servers => t!("Servers"),
		}
	}
}

/// One entry: what it says, where it is, its shortcut or kind at the end of the line, and what it does.
#[derive(Clone)]
struct Command {
	group: Group,
	icon: &'static str,
	label: String,
	place: String,
	keys: &'static str,
	run: Callback<()>,
	/// The object behind it (previewed beside the list).
	object: Option<ObjectNode>,
}

/// Shell actions the palette and the menu bar can't reach through contexts.
#[derive(Clone, Copy)]
pub(crate) struct ShellActions {
	/// Opens the palette.
	pub(crate) palette: RwSignal<bool>,
	pub(crate) layout: Layout,
	pub(crate) theme: RwSignal<ssmw_domain::settings::Theme>,
	pub(crate) look: RwSignal<ssmw_domain::settings::Look>,
	/// Changes the language (a tag).
	pub(crate) speak: Callback<&'static str>,
	pub(crate) new_query: Callback<()>,
	pub(crate) open_details: Callback<()>,
	/// `None`: signing out isn't possible (sign-in is off).
	pub(crate) sign_out: Option<Callback<()>>,
}

/// The entries that match `query`, best first: every word must appear in the label (any case); labels that start
/// with the first word come first, then those with a word starting with it, then the rest — each group in list order.
pub(crate) fn rank<'a>(labels: impl Iterator<Item = &'a str>, query: &str) -> Vec<usize> {
	let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
	let mut hits: Vec<(u8, usize)> = labels
		.enumerate()
		.filter_map(|(i, label)| {
			let label = label.to_lowercase();
			if !words.iter().all(|w| label.contains(w.as_str())) {
				return None;
			}
			let score = match words.first() {
				None => 0,
				Some(w) if label.starts_with(w.as_str()) => 0,
				Some(w)
					if label
						.split(|c: char| !c.is_alphanumeric())
						.any(|part| part.starts_with(w.as_str())) =>
				{
					1
				}
				Some(_) => 2,
			};
			Some((score, i))
		})
		.collect();
	hits.sort_unstable();
	hits.into_iter().map(|(_, i)| i).collect()
}

fn command(label: impl Into<String>, keys: &'static str, run: impl Fn() + Send + Sync + 'static) -> Command {
	entry(Group::Commands, "arrow-right", label, String::new(), keys, run)
}

fn entry(
	group: Group,
	icon: &'static str,
	label: impl Into<String>,
	place: String,
	keys: &'static str,
	run: impl Fn() + Send + Sync + 'static,
) -> Command {
	Command {
		group,
		icon,
		label: label.into(),
		place,
		keys,
		run: Callback::new(move |()| run()),
		object: None,
	}
}

/// What the palette offers right now: the workspace in front decides the server commands, the database selected in
/// its Object Explorer the database ones; the role and engine hide what can't run (like the explorer's menus).
fn commands(actions: ShellActions) -> Vec<Command> {
	let docs = use_documents();
	let open = use_open_servers();
	let selection = use_context::<Selection>();
	let can_write = use_context::<Role>().is_some_and(Role::can_write);
	let can_query = use_context::<Role>().is_some_and(Role::can_open_query_windows);
	let mut list = Vec::new();

	let current = docs.current.get_untracked();
	let server = current.and_then(|c| open.with_untracked(|o| o.iter().find(|s| s.connection == c).cloned()));
	if let Some(server) = server {
		let connection = server.connection;
		let name = server.name.clone();
		let azure_db = server.info.engine == Engine::AzureSqlDatabase;
		if can_query {
			let new_query = actions.new_query;
			list.push(command(t!("New Query"), "Ctrl Alt N", move || new_query.run(())));
		}
		let details = actions.open_details;
		list.push(command(t!("Object Explorer Details"), "F7", move || details.run(())));
		list.push(command(t!("Find Object"), "Ctrl Alt F", move || {
			docs.open_find(connection);
		}));
		if can_write {
			let n = name.clone();
			list.push(command(t!("Activity Monitor"), "", move || {
				docs.open_activity_monitor(connection, &n);
			}));
			let n = name.clone();
			list.push(command(t!("Server reports"), "", move || {
				docs.open_server_reports(connection, &n);
			}));
			list.push(command(t!("New Database…"), "", move || {
				docs.open_new_database(connection);
			}));
			if !azure_db {
				let n = name.clone();
				list.push(command(t!("Server Configuration"), "", move || {
					docs.open_server_config(connection, &n);
				}));
				list.push(command(t!("Restore Database…"), "", move || {
					docs.open_restore(connection, None);
				}));
				list.push(command(t!("Back Up Databases…"), "", move || {
					docs.open_multi_backup(connection);
				}));
				list.push(command(t!("Backup History"), "", move || {
					docs.open_backup_history(connection, None);
				}));
				let n = name.clone();
				list.push(command(t!("Job Activity Monitor"), "", move || {
					docs.open_job_activity(connection, &n);
				}));
				list.push(command(t!("View SQL Server Log"), "", move || {
					docs.open_log(connection, LogKind::SqlServer, 0);
				}));
				list.push(command(t!("View Agent Log"), "", move || {
					docs.open_log(connection, LogKind::Agent, 0);
				}));
			}
			let database = selection
				.and_then(|s| s.get_untracked())
				.filter(|(c, _)| *c == connection)
				.and_then(|(_, node)| node.reference.database);
			if let Some(db) = database {
				let d = db.clone();
				list.push(command(t!("Query Store · {db}", db = db), "", move || {
					docs.open_query_store(connection, d.clone());
				}));
				let d = db.clone();
				list.push(command(t!("Reports · {db}", db = db), "", move || {
					docs.open_reports(connection, d.clone());
				}));
				if !azure_db {
					let d = db.clone();
					list.push(command(t!("Back Up {db}…", db = db), "", move || {
						docs.open_backup(connection, d.clone());
					}));
					let d = db.clone();
					list.push(command(t!("Restore {db}…", db = db), "", move || {
						docs.open_restore(connection, Some(d.clone()));
					}));
					let d = db.clone();
					list.push(command(t!("Backup History · {db}", db = db), "", move || {
						docs.open_backup_history(connection, Some(d.clone()));
					}));
				}
			}
		}
		let layout = actions.layout;
		list.push(command(t!("View: Object Explorer"), "F8", move || {
			layout.toggle_explorer();
		}));
		if crate::layout::Layout::properties_fit() {
			list.push(command(t!("View: Properties"), "F4", move || {
				layout.toggle_properties();
			}));
		}
		list.push(command(t!("Refresh"), "F5", move || docs.request_refresh()));
	}

	list.push(command(t!("Saved servers"), "Alt 1", move || docs.switch(None)));
	for &(t, name) in &crate::settings::THEMES {
		let theme = actions.theme;
		list.push(command(t!("Theme: {name}", name = tr(name)), "", move || theme.set(t)));
	}
	for language in crate::language::LANGUAGES {
		let speak = actions.speak;
		list.push(command(t!("Language: {name}", name = language.name), "", move || {
			speak.run(language.tag);
		}));
	}
	for (name, keys, change) in crate::settings::ZOOMS {
		let look = actions.look;
		list.push(command(t!("View: {name}", name = tr(name)), keys, move || {
			look.update(|l| *l = change(*l));
		}));
	}
	list.push(command(t!("Query History"), "", move || docs.open_history()));
	list.push(command(t!("Settings"), "", move || docs.open_settings()));
	if can_query {
		list.push(command(t!("New Query on Several Servers"), "", move || {
			docs.open_many_servers(Vec::new());
		}));
		list.push(command(t!("Scripts"), "", move || docs.open_scripts()));
	}
	if can_write {
		list.push(command(t!("Template Browser"), "", move || docs.open_templates()));
	}
	let servers = open.get_untracked();
	for (i, s) in servers.iter().enumerate() {
		let connection = s.connection;
		let keys = ["Alt 2", "Alt 3", "Alt 4", "Alt 5", "Alt 6", "Alt 7", "Alt 8", "Alt 9"]
			.get(i)
			.copied()
			.unwrap_or("");
		list.push(entry(
			Group::Servers,
			"server",
			s.name.clone(),
			format!("{} · {}", s.info.product_name(), s.login),
			keys,
			move || docs.switch(Some(connection)),
		));
	}
	// Every open window, on whichever server; the home's "Saved servers" tab is already listed above.
	for doc in docs.docs.get_untracked() {
		if doc.kind == DocKind::Home {
			continue;
		}
		let place = doc
			.owner
			.and_then(|c| servers.iter().find(|s| s.connection == c))
			.map(|s| s.name.clone())
			.unwrap_or_default();
		let (id, owner) = (doc.id, doc.owner);
		list.push(entry(
			Group::Queries,
			doc.kind.icon(),
			doc.title,
			place,
			t!("Open now"),
			move || {
				docs.switch(owner);
				docs.active.set(id);
			},
		));
	}
	if let Some(sign_out) = actions.sign_out {
		list.push(command(t!("Sign Out"), "", move || sign_out.run(())));
	}
	list
}

/// An object found on the server in front.
fn found(
	node: ObjectNode,
	connection: ConnectionId,
	server: String,
	can_query: bool,
	api: Api,
	docs: Documents,
) -> Command {
	let rows = can_query && is_row_source(node.reference.kind);
	let it = StoredValue::new(node.clone());
	let mut command = entry(
		Group::Objects,
		kind_icon(node.reference.kind),
		node.label.clone(),
		crate::features::explorer::tree::about(&node),
		tr(node.reference.kind.kind_label()),
		move || {
			let node = it.get_value();
			if rows {
				open_rows(api, docs, connection, server.clone(), node.reference, true);
			} else {
				docs.open_details(connection, node);
			}
		},
	);
	command.object = Some(node);
	command
}

/// The palette itself: mounted while `open` is set.
#[component]
pub(crate) fn CommandPalette(open: RwSignal<bool>, actions: ShellActions) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let servers = use_open_servers();
	let explorer_menu = use_explorer_menu();
	let can_query = use_context::<Role>().is_some_and(Role::can_open_query_windows);
	let commands = StoredValue::new(commands(actions));
	let query = RwSignal::new(String::new());
	let only = RwSignal::new(None::<Group>);
	let selected = RwSignal::new(0_usize);
	let objects = RwSignal::new(Vec::<Command>::new());
	let searching = RwSignal::new(false);
	let here = docs
		.current
		.get_untracked()
		.and_then(|c| servers.with_untracked(|o| o.iter().find(|s| s.connection == c).map(|s| (c, s.name.clone()))));
	let here = StoredValue::new(here);

	// The user's saved scripts join the list once they are read.
	let scripts = RwSignal::new(Vec::<Command>::new());
	spawn_local(async move {
		let Ok(Reply::Scripts(list)) = api.call(QueryCall::Scripts).await else {
			return;
		};
		let Some((connection, server)) = here.try_get_value().flatten() else {
			return;
		};
		let _ = scripts.try_set(
			list
				.into_iter()
				.map(|script| {
					let (id, server) = (script.id, server.clone());
					let path = script.path.to_string();
					entry(
						Group::Queries,
						"file-stack",
						path,
						String::new(),
						t!("Script"),
						move || {
							let server = server.clone();
							spawn_local(async move {
								if let Ok(Reply::Script(s)) = api.call(QueryCall::OpenScript { id }).await {
									docs.open_script(connection, server, s.info.path, s.text);
								}
							});
						},
					)
				})
				.collect(),
		);
	});

	// Objects are looked up on the server a moment after typing stops.
	let round = StoredValue::new(0_u32);
	Effect::new(move |_| {
		let text = query.with(|q| q.trim().to_owned());
		round.update_value(|r| *r = r.wrapping_add(1));
		let mine = round.get_value();
		let Some((connection, server)) = here.get_value() else {
			return;
		};
		if text.chars().count() < 2 || text.starts_with('>') {
			objects.set(Vec::new());
			searching.set(false);
			return;
		}
		searching.set(true);
		set_timeout(
			move || {
				if round.try_get_value() != Some(mine) {
					return;
				}
				spawn_local(async move {
					let reply = api.call(ExplorerCall::Find { connection, text }).await;
					if round.try_get_value() != Some(mine) {
						return;
					}
					if let Ok(Reply::Found(list, _)) = reply {
						objects.set(
							list
								.into_iter()
								.take(OBJECTS)
								.map(|n| found(n, connection, server.clone(), can_query, api, docs))
								.collect(),
						);
					}
					searching.set(false);
				});
			},
			std::time::Duration::from_millis(250),
		);
	});

	// Everything that matches, by group; the tabs count it, the list shows the chosen tab.
	let matches = Memo::new_with_compare(
		move |_| {
			let text = query.get();
			let (text, commands_only) = match text.strip_prefix('>') {
				Some(rest) => (rest.to_owned(), true),
				None => (text, false),
			};
			let mut all: Vec<Command> = commands.get_value();
			all.extend(scripts.get());
			let hits = rank(all.iter().map(|c| c.label.as_str()), &text);
			let mut out: Vec<Command> = if commands_only { Vec::new() } else { objects.get() };
			for group in Group::ALL {
				if commands_only && group != Group::Commands {
					continue;
				}
				out.extend(hits.iter().map(|i| &all[*i]).filter(|c| c.group == group).cloned());
			}
			out
		},
		|_, _| true,
	);
	let shown = move || {
		let only = only.get();
		matches
			.get()
			.into_iter()
			.filter(|c| only.is_none_or(|g| c.group == g))
			.collect::<Vec<_>>()
	};
	let current = move || shown().into_iter().nth(selected.get());

	// Focus goes back where it was when the palette closes without running anything.
	let before = StoredValue::new_local(ssmw_ui_kit::focused());
	let input = NodeRef::<html::Input>::new();
	Effect::new(move |_| {
		if let Some(i) = input.get() {
			let _ = i.focus();
		}
	});
	// Keep the chosen entry in view while arrowing through a long list.
	Effect::new(move |_| {
		let at = selected.get();
		if let Some(el) = document().get_element_by_id(&format!("palette-{at}")) {
			el.scroll_into_view_with_bool(false);
		}
	});
	let dismiss = move || {
		open.set(false);
		ssmw_ui_kit::refocus(before.get_value());
	};
	let run = move |at: usize| {
		let action = untrack(shown).get(at).map(|c| c.run);
		let before = before.get_value();
		if let Some(action) = action {
			open.set(false);
			action.run(());
			// Unless what ran took the focus itself.
			request_animation_frame(move || {
				let nowhere = ssmw_ui_kit::focused().is_none_or(|el| el.tag_name() == "BODY");
				if nowhere {
					ssmw_ui_kit::refocus(before);
				}
			});
		}
	};
	// What else the chosen object can do: Object Explorer's menu for it.
	let more = move |at: (f64, f64)| {
		let node = untrack(current).and_then(|c| c.object);
		if let (Some(node), Some((connection, _))) = (node, here.get_value()) {
			open.set(false);
			explorer_menu.set(Some(MenuRequest {
				x: at.0,
				y: at.1,
				connection,
				node,
			}));
		}
	};
	let keys = move |ev: leptos::ev::KeyboardEvent| {
		let n = untrack(shown).len();
		match ev.key().as_str() {
			"Escape" => {
				ev.prevent_default();
				ev.stop_propagation();
				dismiss();
			}
			"ArrowDown" if n > 0 => {
				ev.prevent_default();
				selected.update(|s| *s = (*s + 1) % n);
			}
			"ArrowUp" if n > 0 => {
				ev.prevent_default();
				selected.update(|s| *s = (*s + n - 1) % n);
			}
			"Enter" if ev.alt_key() => {
				ev.prevent_default();
				let at = document()
					.get_element_by_id(&format!("palette-{}", selected.get_untracked()))
					.map_or((200.0, 120.0), |el| {
						let rect = el.get_bounding_client_rect();
						(start_edge(&rect, 40.0), rect.bottom())
					});
				more(at);
			}
			"Enter" => {
				ev.prevent_default();
				run(selected.get_untracked());
			}
			// Tab goes through the kinds, like the tabs above the list.
			"Tab" => {
				ev.prevent_default();
				let order = [
					None,
					Some(Group::Objects),
					Some(Group::Commands),
					Some(Group::Queries),
					Some(Group::Servers),
				];
				let at = order.iter().position(|o| *o == only.get_untracked()).unwrap_or(0);
				let step = if ev.shift_key() { order.len() - 1 } else { 1 };
				only.set(order[(at + step) % order.len()]);
				selected.set(0);
			}
			_ => {}
		}
	};
	let tab = move |group: Option<Group>| {
		let count = move || matches.with(|m| m.iter().filter(|c| group.is_none_or(|g| c.group == g)).count());
		view! {
			<button
				tabindex="-1"
				aria-pressed=move || (only.get() == group).to_string()
				on:click=move |_| {
					only.set(group);
					selected.set(0);
					if let Some(i) = input.get_untracked() {
						let _ = i.focus();
					}
				}
			>
				{group.map_or(t!("All"), Group::name)}
				<span class="count">{count}</span>
			</button>
		}
	};

	view! {
		<div class="modal-backdrop palette-backdrop" on:click=move |_| dismiss()>
			<div
				class="palette"
				class:with-preview=move || current().is_some_and(|c| c.object.is_some())
				role="dialog"
				aria-modal="true"
				aria-label=t!("Command palette")
				// A press on its text focuses the palette, not the page behind it.
				tabindex="-1"
				on:click=|ev| ev.stop_propagation()
				on:keydown=move |ev| {
					if !matches!(ev.key().as_str(), "F1" | "p" | "P") {
						ev.stop_propagation();
					}
					if ev.key() == "Escape" {
						dismiss();
					}
				}
			>
				<div class="palette-input">
					{icon("search")}
					<input
						node_ref=input
						type="text"
						role="combobox"
						aria-expanded="true"
						aria-controls="palette-list"
						aria-activedescendant=move || format!("palette-{}", selected.get())
						aria-label=t!("Type a command")
						placeholder=t!("Find an object, command, query or server")
						autocomplete="off"
						spellcheck="false"
						prop:value=move || query.get()
						on:input=move |ev| {
							query.set(event_target_value(&ev));
							selected.set(0);
						}
						on:keydown=keys
					/> <Show when=move || searching.get()>{icon("loader-circle spin")}</Show> <span>{t!("Esc closes")}</span>
				</div>
				<div class="palette-tabs" role="group" aria-label=t!("Show")>
					{tab(None)}
					{Group::ALL.map(|g| tab(Some(g))).collect_view()}
				</div>
				<ul id="palette-list" class="palette-list" role="listbox" aria-label=t!("Commands")>
					{move || {
						let at = selected.get();
						let entries = shown();
						if entries.is_empty() {
							let text = query.get();
							return view! {
								<li class="palette-empty">
									{icon("search-x")}
									{if searching.get() {
										t!("Searching…").to_owned()
									} else {
										t!("Nothing is called “{0}”", 0 = text.trim())
									}}
								</li>
							}
								.into_any();
						}
						let mut last = None;
						entries
							.into_iter()
							.enumerate()
							.map(|(row, c)| {
								let heading = (last != Some(c.group))
									.then(|| {
										last = Some(c.group);
										view! {
											<li class="palette-group" role="presentation">
												{c.group.name()}
											</li>
										}
									});
								view! {
									{heading}
									<li
										id=format!("palette-{row}")
										role="option"
										aria-selected=(row == at).to_string()
										class:selected=row == at
										on:mousemove=move |_| {
											if selected.get_untracked() != row {
												selected.set(row);
											}
										}
										on:click=move |_| run(row)
									>
										{icon(c.icon)}
										<span class="palette-label">{c.label}</span>
										<span class="palette-where">{c.place}</span>
										{(!c.keys.is_empty())
											.then(|| view! { <span class="palette-keys">{ssmw_ui_kit::key_label(c.keys)}</span> })}
									</li>
								}
							})
							.collect_view()
							.into_any()
					}}
				</ul>
				{move || {
					let object = current().and_then(|c| c.object)?;
					let (connection, _) = here.get_value()?;
					Some(
						view! {
							<Preview
								node=object
								connection=connection
								can_query=can_query
								on_open=Callback::new(move |()| {
									run(selected.get_untracked());
								})
								on_more=Callback::new(more)
							/>
						},
					)
				}}
				<div class="palette-foot" aria-hidden="true">
					<span>
						<kbd>"↑ ↓"</kbd>
						" "
						{t!("move")}
					</span>
					<span>
						<kbd>"Enter"</kbd>
						" "
						{t!("open")}
					</span>
					<span>
						<kbd>"Alt Enter"</kbd>
						" "
						{t!("more actions")}
					</span>
					<span>
						<kbd>"Tab"</kbd>
						" "
						{t!("next kind")}
					</span>
					<span>
						<kbd>">"</kbd>
						" "
						{t!("only commands")}
					</span>
				</div>
			</div>
		</div>
	}
}

/// The chosen object: what it is, its columns, and what can be done with it.
#[component]
fn Preview(
	node: ObjectNode,
	connection: ConnectionId,
	can_query: bool,
	on_open: Callback<()>,
	on_more: Callback<(f64, f64)>,
) -> impl IntoView {
	let api = use_link();
	let kind = node.reference.kind;
	let columns = RwSignal::new(Vec::<ObjectNode>::new());
	if is_row_source(kind) {
		let parent = node.reference.with_kind(ObjectKind::ColumnsFolder);
		// Not for every line the arrows pass.
		let timer = set_timeout_with_handle(
			move || {
				spawn_local(async move {
					let call = ExplorerCall::Children {
						connection,
						node: parent,
					};
					if let Ok(Reply::Children(list)) = api.call(call).await {
						let _ = columns.try_set(list);
					}
				});
			},
			std::time::Duration::from_millis(150),
		);
		if let Ok(timer) = timer {
			on_cleanup(move || timer.clear());
		}
	}
	let place = node.reference.database.as_deref().map_or_else(
		|| tr(kind.kind_label()).to_owned(),
		|d| t!("{0} in {d}", 0 = tr(kind.kind_label()), d = d),
	);
	view! {
		<aside class="palette-preview" aria-label=t!("Preview")>
			<h2>{node.label}</h2>
			<p>{place}</p>
			<ul>
				<For each=move || columns.get() key=|c| c.label.clone() let:column>
					<li>
						<strong>{column.label}</strong>
						<code>{column.detail}</code>
					</li>
				</For>
			</ul>
			<button class="primary" tabindex="-1" on:click=move |_| on_open.run(())>
				{if can_query && is_row_source(kind) { t!("Select top 1000 rows") } else { t!("Show details") }}
			</button>
			<button
				tabindex="-1"
				on:click=move |ev| {
					on_more.run((f64::from(ev.client_x()), f64::from(ev.client_y())));
				}
			>
				{t!("More actions")}
			</button>
		</aside>
	}
}

#[cfg(test)]
mod tests {
	use super::rank;

	const LABELS: [&str; 5] = [
		"New Query",
		"Activity Monitor",
		"Job Activity Monitor",
		"View: Object Explorer",
		"Query Store · Sales",
	];

	fn ranked(query: &str) -> Vec<&'static str> {
		rank(LABELS.iter().copied(), query)
			.into_iter()
			.map(|i| LABELS[i])
			.collect()
	}

	#[test]
	fn empty_query_keeps_the_list() {
		assert_eq!(ranked("  "), LABELS);
	}

	#[test]
	fn every_word_must_match_any_case() {
		assert_eq!(ranked("activity JOB"), ["Job Activity Monitor"]);
		assert_eq!(ranked("backup"), Vec::<&str>::new());
	}

	#[test]
	fn label_starts_first_then_word_starts_then_inside() {
		assert_eq!(ranked("query"), ["Query Store · Sales", "New Query"]);
		assert_eq!(ranked("activi"), ["Activity Monitor", "Job Activity Monitor"]);
		assert_eq!(ranked("nitor"), ["Activity Monitor", "Job Activity Monitor"]);
		assert_eq!(ranked("expl"), ["View: Object Explorer"]);
	}
}
