//! Application shell: the rail (where you are), the menu bar with search, and inside a server's workspace its Object
//! Explorer, document tabs and Properties; the status bar. With several servers open, a strip of tabs — the servers
//! page and one per server, like MySQL Workbench — switches between them.

use leptos::prelude::*;
use ssmw_domain::identity::User;
use ssmw_domain::objects::{NodeState, ObjectNode, ObjectRef};
use ssmw_ui_kit::{Mark, Question, icon, toward};

use crate::connection::{Api, Link, LinkState};
use crate::documents::{DocKind, Documents};
use crate::features::explorer::menu::ExplorerMenu;
use crate::features::explorer::properties::{PropertiesPane, Selection};
use crate::features::explorer::tree::ObjectExplorer;
use crate::features::servers::Home;
use crate::features::settings::auth::sign_out;
use crate::features::shell::menubar::{MenuNames, Opened, Top};
use crate::layout::Splitter;
use crate::notices::{Bell, Notices, Toasts};
use crate::workspace::{OpenServers, custom_color, environment_class};

#[component]
pub(crate) fn Shell(
	user: User,
	can_sign_out: bool,
	proxy: bool,
	read_only: bool,
	on_sign_out: Callback<()>,
) -> impl IntoView {
	let api = Api::new(Link::start());
	provide_context(api);
	// Leaving the shell (sign-out) ends the socket and with it this tab's SQL Server connections.
	on_cleanup(move || api.shutdown());
	let state = api.state();
	let open: OpenServers = RwSignal::new(Vec::new());
	provide_context(open);
	let selection: Selection = RwSignal::new(None);
	provide_context(selection);
	// One confirm dialog for every screen: it names the server and stays inside the page.
	let confirm = ssmw_ui_kit::Confirm::new();
	provide_context(confirm);
	let docs = Documents::new(confirm);
	provide_context(docs);
	let menu: ExplorerMenu = RwSignal::new(None);
	provide_context(menu);
	let filters: crate::features::explorer::tree::ExplorerFilters = RwSignal::new(std::collections::HashMap::new());
	provide_context(filters);
	let refresh_tree = RwSignal::new(0_u32);
	provide_context(crate::features::explorer::tree::ExplorerRefresh(refresh_tree));
	provide_context(crate::features::explorer::tree::ExplorerReload(RwSignal::new(None)));
	provide_context(Notices::start());
	if let Some(language) = crate::language::missing() {
		crate::notices::tell(
			crate::notices::Kind::Bad,
			&t!("{name} couldn't be loaded", name = language.name),
			t!("The texts are in English until the page is loaded again."),
		);
	}
	// What the user may do (readers browse only: no query windows, backups or restores).
	provide_context(user.role);
	// Signing out is offered exactly when SSMW's own sign-in is on: then accounts have passwords to manage. Behind a
	// sign-in proxy accounts exist too, without passwords.
	provide_context(crate::features::settings::accounts::Me {
		user: user.clone(),
		sign_in: can_sign_out,
		proxy,
	});
	let settings = crate::settings::Settings::start(api, user.id);
	provide_context(settings);
	let layout = settings.layout;

	// The server of the workspace in front.
	let current_server = move || {
		let current = docs.current.get_untracked()?;
		open.with_untracked(|o| o.iter().find(|s| s.connection == current).cloned())
	};
	// What is selected in the current workspace's Object Explorer.
	let current_selection = move || {
		let current = docs.current.get_untracked()?;
		selection.get_untracked().filter(|(c, _)| *c == current)
	};

	// F7: details of the node selected in Object Explorer (the server's root when nothing is selected).
	let open_details = move || {
		let target = current_selection().or_else(|| {
			current_server().map(|s| {
				let node = ObjectNode {
					reference: ObjectRef::server(),
					label: s.name.clone(),
					detail: None,
					measure: None,
					expandable: true,
					state: NodeState::Normal,
				};
				(s.connection, node)
			})
		});
		if let Some((connection, node)) = target {
			docs.open_details(connection, node);
		}
	};

	// The workspaces in tab order: the home, then each open server.
	let workspaces = move || {
		std::iter::once(None)
			.chain(open.with_untracked(|o| o.iter().map(|s| Some(s.connection)).collect::<Vec<_>>()))
			.collect::<Vec<_>>()
	};
	// SSMS shortcuts: F8 Object Explorer, F4 Properties, F7 Object Explorer Details. F5 refreshes (never reloads the
	// page: that would drop every connection). Alt+1…9 / Ctrl+Alt+PageUp/PageDown switch workspaces (Ctrl+Tab and
	// Ctrl+PageUp/PageDown belong to the browser).
	let palette = RwSignal::new(false);
	let keys = window_event_listener(leptos::ev::keydown, move |ev| match ev.key().as_str() {
		// The command palette: F1 (SSMS's help key; Alt+F1 stays sp_help) or Ctrl+Shift+P (Firefox keeps that one for a private window).
		"F1" if !ev.alt_key() && !ev.ctrl_key() && !ev.shift_key() => {
			ev.prevent_default();
			palette.update(|p| *p = !*p);
		}
		"p" | "P" if (ev.ctrl_key() || ev.meta_key()) && ev.shift_key() && !ev.alt_key() => {
			ev.prevent_default();
			palette.update(|p| *p = !*p);
		}
		"F5" if !ev.default_prevented() && !ev.ctrl_key() && !ev.meta_key() => {
			ev.prevent_default();
			docs.request_refresh();
		}
		"PageUp" | "PageDown" if (ev.ctrl_key() || ev.meta_key()) && ev.alt_key() => {
			ev.prevent_default();
			let list = workspaces();
			let here = list
				.iter()
				.position(|w| *w == docs.current.get_untracked())
				.unwrap_or(0);
			let n = list.len();
			let next = if ev.key() == "PageDown" {
				(here + 1) % n
			} else {
				(here + n - 1) % n
			};
			docs.switch(list[next]);
		}
		// By code: Option and a digit types a character on a Mac.
		_ if ev.alt_key() && !ev.ctrl_key() && !ev.shift_key() && digit(&ev.code()).is_some() => {
			if let Some(w) = digit(&ev.code()).and_then(|d| workspaces().get(d - 1).copied()) {
				ev.prevent_default();
				docs.switch(w);
			}
		}
		"F8" => {
			ev.prevent_default();
			layout.toggle_explorer();
		}
		"F4" if !ev.ctrl_key() && crate::layout::Layout::properties_fit() => {
			ev.prevent_default();
			layout.toggle_properties();
		}
		"F7" => {
			ev.prevent_default();
			open_details();
		}
		// Ctrl+T (SSMS) opens a browser tab: Ctrl+Alt+F instead.
		_ if (ev.ctrl_key() || ev.meta_key()) && ev.alt_key() && ev.code() == "KeyF" => {
			if let Some(connection) = docs.current.get_untracked() {
				ev.prevent_default();
				docs.open_find(connection);
			}
		}
		_ => {}
	});
	on_cleanup(move || keys.remove());
	// Leaving the page drops every connection and the windows on it: ask first while a server is open.
	let transactions = Signal::derive(move || docs.open_transactions.with(|m| m.values().sum::<u32>()));
	let running = Signal::derive(move || docs.windows.with(|w| w.values().filter(|w| w.running.get()).count()));
	crate::platform::guard_leaving(
		Signal::derive(move || !open.with(Vec::is_empty)),
		Signal::derive(move || transactions.get() > 0 || running.get() > 0),
		move |close| {
			let (open, running) = (transactions.get_untracked(), running.get_untracked());
			let mut lost = Vec::new();
			if open > 0 {
				lost.push(tn!(
					open,
					"{n} open transaction is rolled back.",
					"{n} open transactions are rolled back."
				));
			}
			if running > 0 {
				lost.push(tn!(
					running,
					"{n} running script is stopped.",
					"{n} running scripts are stopped."
				));
			}
			lost.push(t!("Scripts in query windows are kept for the next start.").to_owned());
			let mut question = Question::new(t!("Close SSMW?"), t!("Close")).danger();
			question.detail = lost.join(" ");
			confirm.ask(question, close);
		},
	);

	let can_query = user.role.can_open_query_windows();
	// Like SSMS's New Query: on the workspace's server, in the database selected in Object Explorer.
	let new_query = Callback::new(move |()| {
		if !can_query {
			return;
		}
		if let Some(server) = current_server() {
			let database = current_selection().and_then(|(_, node)| node.reference.database);
			docs.open_query(server.connection, server.name, database, None);
		}
	});
	// SSMS's Ctrl+N opens a browser window: Ctrl+Alt+N (by code: Option+N types a character on a Mac).
	let new_query_keys = window_event_listener(leptos::ev::keydown, move |ev| {
		if (ev.ctrl_key() || ev.meta_key())
			&& ev.alt_key()
			&& let Some(change) = crate::settings::zoom_key(&ev.key())
		{
			ev.prevent_default();
			settings.look.update(|l| *l = change(*l));
		}
		if (ev.ctrl_key() || ev.meta_key()) && ev.alt_key() && ev.code() == "KeyN" {
			ev.prevent_default();
			new_query.run(());
		}
	});
	on_cleanup(move || new_query_keys.remove());
	crate::features::shell::shortcuts::listen(docs, new_query);
	let in_server = move || docs.current.get().is_some();
	let speak = Callback::new(move |tag: &'static str| {
		let go = move || settings.speak(api, tag);
		if tag == crate::language::current().tag || open.with_untracked(Vec::is_empty) {
			go();
			return;
		}
		let transactions: u32 = docs.open_transactions.with_untracked(|m| m.values().sum());
		let question = if transactions > 0 {
			Question::new(
				&tn!(
					transactions,
					"Change the language? The page starts again and disconnects from every server. {n} open transaction is rolled back.",
					"Change the language? The page starts again and disconnects from every server. {n} open transactions are rolled back."
				),
				t!("Change language"),
			)
			.danger()
		} else {
			Question::new(
				t!(
					"Change the language? The page starts again and disconnects from every server. Scripts in query windows are kept."
				),
				t!("Change language"),
			)
		};
		confirm.ask(question, go);
	});
	provide_context(crate::settings::Speak(speak));
	let actions = crate::features::shell::command_palette::ShellActions {
		palette,
		layout,
		theme: settings.theme,
		look: settings.look,
		speak,
		new_query,
		open_details: Callback::new(move |()| open_details()),
		sign_out: can_sign_out.then(|| Callback::new(move |()| sign_out(on_sign_out))),
	};

	// A lost socket alone changes nothing: the server keeps this tab's connections for a while and a reconnect gets
	// them back. Only when they are really gone (the grace period ran out, the server restarted, or it refuses this
	// page) are their ids dead — forget them, so nothing is sent to a connection that no longer exists.
	let lost = api.lost();
	Effect::new(move |seen: Option<u32>| {
		let now = lost.get();
		let refused = matches!(state.get(), LinkState::Rejected(_));
		if refused || seen.is_some_and(|before| before != now) {
			open.set(Vec::new());
			selection.set(None);
			docs.adopt_orphans();
		}
		now
	});

	// What the status bar says when no query window has put its own there.
	let status = move || match state.get() {
		LinkState::Connecting => ("loader-circle spin", t!("Connecting to SSMW…").to_owned()),
		LinkState::Connected(_) => ("circle-check", t!("Ready").to_owned()),
		LinkState::Rejected(reason) => (
			"circle-x",
			t!("Server refused the connection: {reason}", reason = reason),
		),
		LinkState::Disconnected if open.with(Vec::is_empty) => ("unplug", t!("Disconnected · retrying…").to_owned()),
		LinkState::Disconnected => (
			"unplug",
			t!("Disconnected · retrying… (your server connections are kept for a few minutes)").to_owned(),
		),
	};
	let status_server = move || {
		let current = docs.current.get()?;
		open.with(|o| {
			o.iter()
				.find(|s| s.connection == current)
				.map(|s| format!("{} ({}) · {}", s.name, s.info.product_name(), s.login))
		})
	};
	let status_app = move || match state.get() {
		LinkState::Connected(info) => format!("SSMW {} ({})", info.version, info.build),
		_ => "SSMW".to_owned(),
	};

	let explorer_right = move || settings.look.with(|l| l.explorer_right);
	let link = crate::connection::use_link();
	let opened_menu = RwSignal::new(None::<Opened>);
	// The server to go back to from the servers page: the one in front last, else the first open.
	let last_server = RwSignal::new(None::<ssmw_protocol::ConnectionId>);
	Effect::new(move |_| {
		if let Some(c) = docs.current.get() {
			last_server.set(Some(c));
		}
	});
	let explorer = move |_| {
		if docs.current.get_untracked().is_some() {
			layout.toggle_explorer();
			return;
		}
		let back = open.with_untracked(|o| {
			let last = last_server.get_untracked();
			o.iter()
				.find(|s| Some(s.connection) == last)
				.or_else(|| o.first())
				.map(|s| s.connection)
		});
		if back.is_some() {
			layout.explorer.set(true);
			docs.switch(back);
		}
	};
	let activity = move |_| {
		if let Some(server) = current_server() {
			docs.open_activity_monitor(server.connection, &server.name);
		}
	};
	// The page in front: it has the rail's mark, and a full page has the window to itself.
	let page = Memo::new(move |_| {
		let active = docs.active.get();
		docs.docs.with(|d| {
			d.iter()
				.find(|d| d.id == active)
				.map(|d| (d.id, d.kind.icon(), d.kind.full_page()))
		})
	});
	Effect::new(move |_| layout.in_front(page.get().is_some_and(|(_, _, full)| full)));
	let on_page = move |icon: &str| page.with(|p| p.is_some_and(|(_, i, _)| i == icon));
	let elsewhere = move || {
		["history", "file-stack", "activity", "settings"]
			.iter()
			.any(|i| on_page(i))
	};
	let explorer_shown = Memo::new(move |_| layout.explorer_shown() && in_server());
	let explorer_seen = Memo::new(move |seen: Option<&bool>| seen.copied().unwrap_or_default() || explorer_shown.get());
	let initials: String = user
		.display_name
		.split_whitespace()
		.filter_map(|w| w.chars().next())
		.take(2)
		.flat_map(char::to_uppercase)
		.collect();
	let display_name = user.display_name.clone();

	view! {
		<div
			class="shell"
			class:explorer-right=explorer_right
			style:grid-template-columns=move || layout.columns(in_server(), explorer_right())
		>
			<nav class="rail" aria-label="SSMW">
				<span class="rail-mark">
					<Mark />
				</span>
				<button
					aria-current=move || (!in_server() && !elsewhere()).to_string()
					title=t!("Saved servers (Alt+1)")
					on:click=move |_| docs.switch(None)
				>
					{icon("server")}
					{t!("Servers")}
				</button>
				<button
					aria-current=move || (explorer_shown.get() && !elsewhere()).to_string()
					title=t!("Object Explorer (F8)")
					disabled=move || open.with(Vec::is_empty)
					on:click=explorer
				>
					{icon("folder-tree")}
					{t!("Explorer")}
				</button>
				<button
					aria-current=move || on_page("history").to_string()
					title=t!("Scripts you ran, newest first")
					on:click=move |_| docs.open_history()
				>
					{icon("history")}
					{t!("History")}
				</button>
				<Show when=move || can_query>
					<button
						aria-current=move || on_page("file-stack").to_string()
						title=t!("Your saved scripts, kept by SSMW")
						on:click=move |_| docs.open_scripts()
					>
						{icon("file-stack")}
						{t!("Scripts")}
					</button>
					<button
						aria-current=move || on_page("activity").to_string()
						title=t!("Activity Monitor of this server")
						disabled=move || !in_server()
						on:click=activity
					>
						{icon("activity")}
						{t!("Activity")}
					</button>
				</Show>
				<button
					class="rail-end"
					aria-current=move || on_page("settings").to_string()
					title=t!("Settings")
					on:click=move |_| docs.open_settings()
				>
					{icon("settings")}
					{t!("Settings")}
				</button>
				<Show when=move || can_sign_out>
					<span class="rail-account">
						<button
							aria-label=t!("{display_name}: sign out", display_name = display_name)
							title=t!("{display_name} — sign out", display_name = display_name)
							on:click=move |_| {
								confirm.ask(Question::new(t!("Sign out?"), t!("Sign out")), move || sign_out(on_sign_out));
							}
						>
							{initials.clone()}
						</button>
					</span>
				</Show>
			</nav>
			<header class="menubar">
				{if crate::platform::menu_of_the_system() {
					crate::lazy::system_menu(actions).into_any()
				} else {
					view! { <MenuNames open=opened_menu /> }.into_any()
				}} <div class="menubar-search">
					<button aria-haspopup="dialog" title=t!("Search everything (F1)") on:click=move |_| palette.set(true)>
						{icon("search")}
						<span class="grow">{t!("Find an object, command or setting")}</span>
						<kbd>"F1"</kbd>
					</button>
				</div>
				<button
					id="menu-Language"
					class="menubar-language"
					aria-label=t!("Language: {name}", name = crate::language::current().name)
					aria-haspopup="menu"
					title=t!("Language")
					on:click=move |ev| crate::features::shell::menubar::open_under(
						opened_menu,
						Top::Language,
						ev.current_target(),
					)
				>
					{icon("languages")}
					{crate::language::current().name}
					{icon("chevron-down")}
				</button>
				<button
					id="menu-Theme"
					class="icon-only"
					aria-label=t!("Theme")
					aria-haspopup="menu"
					title=t!("Light or dark")
					on:click=move |ev| crate::features::shell::menubar::open_under(opened_menu, Top::Theme, ev.current_target())
				>
					{icon("sun-moon")}
				</button> <Bell />
			</header>
			<Show when=move || { open.with(|o| o.len() > 1) }>
				<WorkspaceTabs docs=docs open=open />
			</Show>
			// Kept once shown: what is open in the tree survives the pages that hide it.
			<Show when=move || explorer_seen.get()>
				<aside class="explorer" aria-label=t!("Object Explorer") hidden=move || !explorer_shown.get()>
					<div class="pane-head">
						<h2 class="pane-title">{t!("Object Explorer")}</h2>
						<button
							class="icon-only"
							aria-label=t!("Disconnect")
							title=t!("Disconnect this server")
							on:click=move |_| {
								if let Some(connection) = docs.current.get_untracked() {
									crate::workspace::disconnect(link, open, docs, connection);
								}
							}
						>
							{icon("unplug")}
						</button>
						<button
							class="icon-only"
							aria-label=t!("Refresh Object Explorer")
							title=t!("Refresh what is selected")
							on:click=move |_| refresh_tree.update(|n| *n += 1)
						>
							{icon("refresh-cw")}
						</button>
						<button
							class="icon-only"
							aria-label=t!("Hide Object Explorer")
							title=t!("Hide (F8)")
							on:click=move |_| layout.toggle_explorer()
						>
							{icon("pin")}
						</button>
					</div>
					<ObjectExplorer />
				</aside>
			</Show>
			<Show when=move || explorer_shown.get()>
				<Splitter
					width=layout.explorer_width
					sign=Signal::derive(move || if explorer_right() { -1 } else { 1 })
					label=t!("Resize Object Explorer")
				/>
			</Show>
			<main class="documents">
				<DocumentTabs docs=docs new_query=new_query can_query=can_query />
				<DocumentPanels docs=docs />
				<Show when=move || in_server() && docs.active.get() == 0>
					<div class="tab-panel blank">
						<Mark />
						<h2>{t!("No windows open on this server.")}</h2>
						<Show when=move || can_query>
							<p>{t!("Open a query window, or pick something in Object Explorer.")}</p>
							<button class="primary" on:click=move |_| new_query.run(())>
								{icon("file-plus")}
								{t!("New Query")}
							</button>
						</Show>
					</div>
				</Show>
			</main>
			<Show when=move || layout.properties_shown() && in_server()>
				<Splitter width=layout.properties_width sign=-1 label=t!("Resize Properties") />
				<PropertiesPane on_close=Callback::new(move |()| layout.toggle_properties()) />
			</Show>
			{move || menu.get().map(crate::lazy::explorer_menu)}
			{move || opened_menu.with(Option::is_some).then(|| crate::lazy::menubar_menu(opened_menu, actions))}
			<Show when=move || palette.get()>{move || crate::lazy::palette(palette, actions)}</Show>
			<ssmw_ui_kit::ConfirmHost confirm=confirm />
			<Toasts />
			<footer class="statusbar" role="status">
				<span class="status-message">{move || icon(status().0)} {move || status().1}</span>
				{read_only
					.then(|| {
						view! {
							<span
								class="status-read-only"
								title=t!("SSMW is read-only (SSMW_READ_ONLY): everyone browses and runs only statements that read.")
							>
								{icon("lock")}
								{t!("Read-only")}
							</span>
						}
					})}
				<span>{status_server}</span>
				<span>{status_app}</span>
			</footer>
		</div>
	}
}

fn workspace_tab_id(owner: Option<ssmw_protocol::ConnectionId>) -> String {
	owner.map_or_else(|| "ws-tab-home".to_owned(), |c| format!("ws-tab-{c}"))
}

/// Arrow keys, Home and End move between the tabs of a tablist (and select them); Delete closes the focused one.
fn tab_keys(ev: &leptos::ev::KeyboardEvent) {
	use wasm_bindgen::JsCast;
	let key = ev.key();
	if !matches!(key.as_str(), "ArrowLeft" | "ArrowRight" | "Home" | "End" | "Delete") {
		return;
	}
	let Some(tab) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) else {
		return;
	};
	if key == "Delete" {
		if let Some(close) = tab
			.parent_element()
			.and_then(|w| w.query_selector(".tab-close").ok().flatten())
			.and_then(|c| c.dyn_into::<web_sys::HtmlElement>().ok())
		{
			ev.prevent_default();
			close.click();
		}
		return;
	}
	let Some(list) = tab.closest("[role=tablist]").ok().flatten() else {
		return;
	};
	// The tabs, one per wrapper (walking siblings needs no extra web-sys features).
	let mut all = Vec::new();
	let mut wrapper = list.first_element_child();
	while let Some(w) = wrapper {
		if let Some(t) = w
			.query_selector("[role=tab]")
			.ok()
			.flatten()
			.and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
		{
			all.push(t);
		}
		wrapper = w.next_element_sibling();
	}
	let Some(here) = all.iter().position(|t| *t == tab) else {
		return;
	};
	let next = match toward(&key) {
		"ArrowLeft" => (here + all.len() - 1) % all.len(),
		"ArrowRight" => (here + 1) % all.len(),
		"Home" => 0,
		_ => all.len() - 1,
	};
	ev.prevent_default();
	let _ = all[next].focus();
	all[next].click();
}

/// The Connections home, then one tab per open server (environment-colored and labelled), closing = disconnecting.
#[component]
fn WorkspaceTabs(docs: Documents, open: OpenServers) -> impl IntoView {
	let link = crate::connection::use_link();
	view! {
		<div class="workspace-tabs" role="tablist" aria-label=t!("Servers")>
			<div role="none" class="workspace-tab" class:is-active=move || docs.current.get().is_none()>
				<button
					role="tab"
					id=workspace_tab_id(None)
					tabindex=move || if docs.current.get().is_none() { "0" } else { "-1" }
					aria-selected=move || docs.current.get().is_none().to_string()
					on:click=move |_| docs.switch(None)
					on:keydown=move |ev| tab_keys(&ev)
				>
					{icon("server")}
					{t!("Servers")}
				</button>
			</div>
			<For each=move || open.get() key=|s| s.connection let:server>
				{
					let connection = server.connection;
					let title = format!("{} ({}, {})", server.name, server.info.product_name(), server.login);
					let duplicates = move || open.with(|o| o.iter().filter(|s| s.server == server.server).count() > 1);
					let (name, login) = (server.name.clone(), server.login.clone());
					let label = move || {
						if duplicates() { t!("{name} · {login}", name = name, login = login) } else { name.clone() }
					};
					let badge = crate::workspace::environment_badge(server.environment);
					let close_label = t!("Disconnect {0}", 0 = server.name);
					let selected = move || docs.current.get() == Some(connection);
					view! {
						<div
							role="none"
							class=format!("workspace-tab {}", environment_class(server.environment))
							class:is-active=selected
							style=("--env", custom_color(server.environment))
						>
							<button
								role="tab"
								id=workspace_tab_id(Some(connection))
								title=title
								tabindex=move || if selected() { "0" } else { "-1" }
								aria-selected=move || selected().to_string()
								on:click=move |_| docs.switch(Some(connection))
								on:keydown=move |ev| tab_keys(&ev)
							>
								{(!badge.is_empty())
									.then(|| {
										view! {
											<span class="env-badge">{badge}</span>
											" "
										}
									})}
								{label}
							</button>
							<button
								class="tab-close"
								tabindex="-1"
								aria-label=close_label
								title=t!("Disconnect (Delete on the tab)")
								on:click=move |_| crate::workspace::disconnect(link, open, docs, connection)
							>
								{icon("x")}
							</button>
						</div>
					}
				}
			</For>
		</div>
	}
}

/// The document tabs of the workspace in front (the home shows none until a second document opens there).
#[component]
fn DocumentTabs(docs: Documents, new_query: Callback<()>, can_query: bool) -> impl IntoView {
	let here = move || {
		let current = docs.current.get();
		let list: Vec<_> = docs.docs.with(|d| {
			d.iter()
				.filter(|d| d.owner == current)
				.map(|d| (d.id, d.closable))
				.collect()
		});
		if current.is_none() && list.len() <= 1 {
			Vec::new()
		} else {
			list
		}
	};
	view! {
		<div class="tabs" role="tablist" aria-label=t!("Windows") hidden=move || here().is_empty()>
			<For each=here key=|(id, _)| *id let:doc>
				{
					let (id, closable) = doc;
					let kind = docs.docs.with_untracked(|d| d.iter().find(|x| x.id == id).map(|x| x.kind.icon()));
					let title = move || {
						docs.docs.with(|d| d.iter().find(|x| x.id == id).map(|x| x.title.clone()).unwrap_or_default())
					};
					let selected = move || docs.active.get() == id;
					view! {
						<div role="none" class="tab" class:is-active=selected>
							<button
								role="tab"
								id=format!("doc-tab-{id}")
								aria-controls=format!("doc-panel-{id}")
								title=title
								tabindex=move || if selected() { "0" } else { "-1" }
								aria-selected=move || selected().to_string()
								on:click=move |_| docs.active.set(id)
								on:keydown=move |ev| tab_keys(&ev)
							>
								{kind.map(icon)}
								<span class="tab-name">{title}</span>
								{move || {
									docs
										.unsaved
										.with(|u| u.contains(&id))
										.then(|| view! { <span class="tab-unsaved" title=t!("Not saved") aria-label=t!("not saved") /> })
								}}
								{move || {
									let held = docs.open_transactions.with(|t| t.get(&id).copied().unwrap_or(0)) > 0;
									let rows = docs.held_rows.with(|h| h.get(&id).copied().unwrap_or(0));
									held
										.then(|| {
											view! {
												<span class="tab-count" title=t!("Changes held in an open transaction")>
													{if rows == 0 { "!".to_owned() } else { rows.to_string() }}
												</span>
											}
										})
								}}
							</button>
							<Show when=move || closable>
								<button
									class="tab-close"
									tabindex="-1"
									aria-label=move || t!("Close {0}", 0 = title())
									on:click=move |_| docs.request_close(id)
								>
									{icon("x")}
								</button>
							</Show>
						</div>
					}
				}
			</For>
			<Show when=move || can_query && docs.current.get().is_some()>
				<button
					class="icon-only"
					aria-label=t!("New Query")
					title=format!("{} ({})", t!("New Query on this server"), ssmw_ui_kit::key_label("Ctrl Alt N"))
					on:click=move |_| new_query.run(())
				>
					{icon("plus")}
				</button>
			</Show>
		</div>
	}
}

/// Every open document stays mounted (keeps its state); only the active one is visible.
#[component]
fn DocumentPanels(docs: Documents) -> impl IntoView {
	view! {
		<For each=move || docs.docs.get() key=|d| d.id let:doc>
			<div
				class="tab-panel"
				id=format!("doc-panel-{}", doc.id)
				aria-labelledby=format!("doc-tab-{}", doc.id)
				hidden=move || docs.active.get() != doc.id
			>
				{match doc.kind.clone() {
					DocKind::Home => view! { <Home /> }.into_any(),
					DocKind::Query { connection, server, database, text, run, steps, reload } => {
						let start = crate::features::query::window::Start {
							server,
							database,
							text,
							run,
							steps,
							reload,
						};
						crate::lazy::query_document(doc.id, connection, start).into_any()
					}
					DocKind::Details { connection, node } => crate::lazy::details_document(connection, *node).into_any(),
					kind @ (DocKind::Restore { .. }
					| DocKind::MultiBackup { .. }
					| DocKind::BackupHistory { .. }
					| DocKind::Backup { .. }) => crate::lazy::backup_document(doc.id, kind).into_any(),
					DocKind::ActivityMonitor { connection } => crate::lazy::activity_document(doc.id, connection).into_any(),
					DocKind::JobActivity { connection } => crate::lazy::jobs_document(doc.id, connection).into_any(),
					DocKind::QueryStore { connection, database } => {
						crate::lazy::query_store_document(connection, database).into_any()
					}
					DocKind::Reports { connection, database } => crate::lazy::reports_document(connection, database).into_any(),
					DocKind::ServerReports { connection } => crate::lazy::server_reports_document(connection).into_any(),
					DocKind::EditRows { connection, database, schema, table } => {
						crate::lazy::edit_rows_document(connection, database, schema, table).into_any()
					}
					DocKind::LogViewer { connection, kind, archive } => {
						crate::lazy::log_document(connection, kind, archive).into_any()
					}
					DocKind::ServerConfig { connection } => crate::lazy::server_config_document(connection).into_any(),
					DocKind::NewDatabase { connection } => crate::lazy::new_database_document(connection).into_any(),
					DocKind::Login { connection, name } => crate::lazy::login_document(doc.id, connection, name).into_any(),
					DocKind::DbUser { connection, database, name } => {
						crate::lazy::user_document(doc.id, connection, database, name).into_any()
					}
					DocKind::Role { connection, database, name } => {
						crate::lazy::role_document(doc.id, connection, database, name).into_any()
					}
					DocKind::Schema { connection, database, name } => {
						crate::lazy::schema_document(doc.id, connection, database, name).into_any()
					}
					DocKind::Credential { connection, database, name } => {
						crate::lazy::credential_document(doc.id, connection, database, name).into_any()
					}
					DocKind::DatabaseTask { connection, database, kind } => {
						crate::lazy::database_task_document(connection, database, kind).into_any()
					}
					DocKind::AttachDatabase { connection } => crate::lazy::attach_document(connection).into_any(),
					DocKind::ServerProperties { connection } => crate::lazy::server_document(connection).into_any(),
					DocKind::Job { connection, job_id, name } => {
						crate::lazy::job_document(doc.id, connection, job_id, name).into_any()
					}
					DocKind::AgentObject { connection, kind, name } => {
						crate::lazy::agent_object_document(doc.id, connection, kind, name).into_any()
					}
					DocKind::LinkedServer { connection, name } => {
						crate::lazy::linked_document(doc.id, connection, name).into_any()
					}
					DocKind::XeSession { connection, name } => {
						crate::lazy::xe_document(doc.id, connection, crate::lazy::XePage::Session(name)).into_any()
					}
					DocKind::XeData { connection, name } => {
						crate::lazy::xe_document(doc.id, connection, crate::lazy::XePage::Data(name)).into_any()
					}
					DocKind::DatabaseMail { connection } => {
						crate::lazy::admin_document(doc.id, connection, crate::lazy::AdminPage::Mail).into_any()
					}
					DocKind::ResourceGovernor { connection } => {
						crate::lazy::admin_document(doc.id, connection, crate::lazy::AdminPage::Governor).into_any()
					}
					DocKind::Masking { connection, database } => crate::lazy::masking_document(connection, database).into_any(),
					DocKind::Policies { connection, database } => crate::lazy::policy_document(connection, database).into_any(),
					DocKind::DatabaseProperties { connection, database } => {
						crate::lazy::database_document(connection, database).into_any()
					}
					DocKind::Encryption { connection, database } => {
						crate::lazy::encryption_document(connection, database).into_any()
					}
					DocKind::Key { connection, database, kind, name } => {
						crate::lazy::key_document(connection, database, kind, name).into_any()
					}
					DocKind::Securables { connection, database, grantee } => {
						crate::lazy::securables_document(doc.id, connection, database, grantee).into_any()
					}
					DocKind::History => {
						let id = doc.id;
						crate::lazy::history_document(id).into_any()
					}
					DocKind::Scripts => crate::lazy::scripts_document(doc.id).into_any(),
					DocKind::Settings => crate::lazy::settings_document().into_any(),
					DocKind::Templates => crate::lazy::templates_document(doc.id).into_any(),
					DocKind::FindObject { connection } => crate::lazy::find_document(connection).into_any(),
				}}
			</div>
		</For>
	}
}

/// The digit of a key code (`Digit3`), except 0.
fn digit(code: &str) -> Option<usize> {
	code.strip_prefix("Digit")?.parse().ok().filter(|d| *d > 0)
}
