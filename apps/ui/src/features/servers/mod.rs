//! The servers page: saved servers as cards — what they are, their largest databases, whether they answer, how their
//! backups stand — in folders (nested, drag a card onto one to move it), with search, filters by environment, and a
//! panel to open the chosen one: as which login, in which database.

pub(crate) mod add_login;
mod card;
mod drafts;
mod editor;
mod panel;
mod prompt;
pub(crate) mod summary;
mod transfer;

use leptos::prelude::*;
use leptos::task::spawn_local;
use std::collections::HashMap;

use ssmw_domain::connection::{EnvironmentKind, Reachability, ServerGroup, ServerRegistration};
use ssmw_domain::{GroupId, Id, LoginProfileId, Name, RegistrationId, Secret};
use ssmw_protocol::{CatalogCall, Reply};
use ssmw_ui_kit::{Mark, Menu, MenuItem, icon, tr};

use self::card::ServerCard;
pub(crate) use self::editor::{EditorPlace, ServerEditor};
use self::panel::OpenPanel;
use self::prompt::PasswordPrompt;
use self::summary::Summary;
use self::transfer::{TransferDialog, TransferMode};
use crate::connection::use_link;
use crate::documents::use_documents;
use crate::files::read_file;
use crate::workspace::{OpenServer, environment_class, use_open_servers};

/// A dialog over the servers page (not on the first screen: loaded when it opens).
pub(crate) enum HomeDialog {
	/// Export or import, and what to tell when it is done.
	Transfer(TransferMode, Callback<Option<String>>),
	/// A password that isn't saved: submit, cancel.
	Password(Box<ConnectRequest>, Callback<ConnectRequest>, Callback<()>),
}

pub(crate) fn dialog(ask: HomeDialog) -> AnyView {
	match ask {
		HomeDialog::Transfer(mode, done) => view! { <TransferDialog mode=mode on_done=done /> }.into_any(),
		HomeDialog::Password(request, submit, cancel) => {
			view! { <PasswordPrompt request=*request on_submit=submit on_cancel=cancel /> }.into_any()
		}
	}
}

/// A server to connect to, and how.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConnectRequest {
	server: ServerRegistration,
	/// `None`: the server's quick login.
	login: Option<LoginProfileId>,
	/// The password, when none is saved.
	secret: Option<Secret>,
	/// Keep `secret` with the login once it worked.
	remember: bool,
	/// Open the first query window in this database instead of the login's default.
	database: Option<String>,
}

impl ConnectRequest {
	/// What a plain click does.
	const fn quick(server: ServerRegistration) -> Self {
		Self {
			server,
			login: None,
			secret: None,
			remember: false,
			database: None,
		}
	}
}

/// What the cards can do.
#[derive(Debug, Clone, Copy)]
struct CardActions {
	connect: Callback<ConnectRequest>,
	edit: Callback<ServerRegistration>,
	duplicate: Callback<ServerRegistration>,
	delete: Callback<ServerRegistration>,
	favorite: Callback<ServerRegistration>,
	/// The chosen server, shown in the panel.
	selected: RwSignal<Option<RegistrationId>>,
	/// The database the panel opens (a click on one in a card chooses it).
	database: RwSignal<Option<String>>,
	dragging: RwSignal<Option<RegistrationId>>,
	/// The open context menu: the server and where.
	menu: RwSignal<Option<(ServerRegistration, (f64, f64))>>,
	/// A login the panel just added: chosen when the panel is drawn again with it.
	added_login: RwSignal<Option<LoginProfileId>>,
}

/// Which modal is open.
#[derive(Debug, Clone, PartialEq)]
enum Modal {
	None,
	Transfer(TransferMode),
	Password(Box<ConnectRequest>),
}

/// The filter chips: environments in order of care, with their name.
const ENVIRONMENTS: [(EnvironmentKind, &str); 5] = [
	(EnvironmentKind::Production, n!("Production")),
	(EnvironmentKind::Staging, n!("Staging")),
	(EnvironmentKind::Test, n!("Test")),
	(EnvironmentKind::Development, n!("Development")),
	(EnvironmentKind::Unspecified, n!("Other")),
];

#[component]
pub(crate) fn Home() -> impl IntoView {
	let link = use_link();
	let servers = RwSignal::new(Vec::<ServerRegistration>::new());
	let loaded = RwSignal::new(false);
	let groups = RwSignal::new(Vec::<ServerGroup>::new());
	let search = RwSignal::new(String::new());
	let only = RwSignal::new(None::<EnvironmentKind>);
	let notice = RwSignal::new(None::<String>);
	let modal = RwSignal::new(Modal::None);
	let open = use_open_servers();
	let docs = use_documents();
	let reach = RwSignal::new(HashMap::<RegistrationId, Reachability>::new());
	let summaries = RwSignal::new(HashMap::<RegistrationId, Summary>::new());
	let selected = RwSignal::new(None::<RegistrationId>);
	let database = RwSignal::new(None::<String>);
	let main = NodeRef::<leptos::html::Section>::new();
	let panel = NodeRef::<leptos::html::Aside>::new();
	let recall = move |id: RegistrationId| {
		if let Some(summary) = Summary::load(id) {
			let _ = summaries.try_update(|s| {
				s.insert(id, summary);
			});
		}
	};

	// Whether each server answers; again every minute while this page is in front.
	let check_reach = move || {
		let ids: Vec<RegistrationId> = servers.with_untracked(|s| s.iter().map(|s| s.id).collect());
		if ids.is_empty() {
			return;
		}
		spawn_local(async move {
			if let Ok(Reply::Reachability(list)) = link.call(CatalogCall::Reach { servers: ids }).await {
				let _ = reach.try_set(list.into_iter().collect());
			}
		});
	};
	let reload = move || {
		spawn_local(async move {
			match link.call(CatalogCall::Home).await {
				Ok(Reply::Home { servers: s, groups: g }) => {
					for server in &s {
						recall(server.id);
					}
					// One is always chosen: the one that was, else the first.
					if !selected.with_untracked(|id| s.iter().any(|s| Some(s.id) == *id)) {
						selected.set(s.iter().find(|s| s.favorite).or_else(|| s.first()).map(|s| s.id));
						database.set(None);
					}
					servers.set(s);
					groups.set(g);
					loaded.set(true);
					check_reach();
				}
				Ok(_) => {}
				Err(e) => notice.set(Some(e.message)),
			}
		});
	};
	Effect::new(move |_| {
		docs.catalog_version.track();
		reload();
	});
	if let Ok(handle) = set_interval_with_handle(
		move || {
			if docs.current.get_untracked().is_none() {
				check_reach();
			}
		},
		std::time::Duration::from_secs(60),
	) {
		on_cleanup(move || handle.clear());
	}

	let can_write = use_context::<ssmw_domain::identity::Role>().is_some_and(ssmw_domain::identity::Role::can_write);
	let connect = Callback::new(move |request: ConnectRequest| {
		notice.set(None);
		let ConnectRequest {
			server,
			login,
			secret,
			remember,
			database,
		} = request;
		// Already open with this login: bring it to the front instead of connecting again.
		let existing = open.with_untracked(|o| {
			o.iter()
				.find(|s| s.server == server.id && (login.is_none() || s.profile == login))
				.map(|s| (s.connection, s.name.clone()))
		});
		if let Some((connection, name)) = existing {
			docs.switch(Some(connection));
			if can_write && database.is_some() {
				docs.open_query(connection, name, database, None);
			}
			return;
		}
		spawn_local(async move {
			let call = CatalogCall::Connect {
				server: server.id,
				login,
				secret: secret.clone(),
			};
			match link.call(call).await {
				Ok(Reply::Connected {
					connection,
					server: id,
					info,
					database: default_database,
				}) => {
					let profile = login
						.and_then(|l| server.logins.iter().find(|p| p.id == l))
						.or_else(|| server.quick_login());
					let name = server.name.to_string();
					let entry = OpenServer {
						connection,
						server: id,
						profile: login,
						name: name.clone(),
						login: profile.map(|l| l.auth.display_user()).unwrap_or_default(),
						environment: server.environment,
						info: info.clone(),
						database: default_database,
					};
					open.update(|o| o.push(entry));
					// Like Workbench: the connection opens with a query window to start with.
					if can_write {
						docs.open_query(connection, name, database, None);
					} else {
						docs.switch(Some(connection));
					}
					// The password worked: kept, when the user asked for that.
					if let (true, Some(secret), Some(profile)) = (remember, secret, profile.map(|p| p.id)) {
						let mut server = server.clone();
						let index = server.logins.iter().position(|l| l.id == profile);
						if let Some(index) = index {
							server.logins[index].remember_secret = true;
							let secrets = vec![(u32::try_from(index).unwrap_or_default(), secret)];
							if link.call(CatalogCall::SaveServer { server, secrets }).await.is_ok() {
								docs.catalog_changed();
							}
						}
					}
					summary::refresh(link, connection, id, &info, can_write).await;
					recall(id);
				}
				Ok(_) => {}
				Err(e) if e.message == "password required" => {
					let login = login.or_else(|| server.quick_login().map(|l| l.id));
					modal.set(Modal::Password(Box::new(ConnectRequest {
						server,
						login,
						secret: None,
						remember: false,
						database,
					})));
				}
				Err(e) => notice.set(Some(format!("{}: {}", server.name, e.message))),
			}
		});
	});

	let confirm = ssmw_ui_kit::use_confirm();
	let delete = Callback::new(move |server: ServerRegistration| {
		let question = ssmw_ui_kit::Question::new(
			&t!(
				"Delete the saved server “{0}”? Its saved logins and passwords are deleted with it.",
				0 = server.name
			),
			t!("Delete server"),
		)
		.danger();
		confirm.ask(question, move || {
			spawn_local(async move {
				if let Err(e) = link.call(CatalogCall::DeleteServer { id: server.id }).await {
					notice.set(Some(e.message));
				} else {
					summary::forget(server.id);
				}
				reload();
			});
		});
	});

	// The server being added or edited, on a card above the others; the number tells one round from the next.
	let editing = RwSignal::new(None::<(u32, Option<ServerRegistration>)>);
	let start_editing = move |server: Option<ServerRegistration>| {
		editing.update(|e| *e = Some((e.as_ref().map_or(0, |(n, _)| n + 1), server)));
		if let Some(main) = main.get_untracked() {
			main.set_scroll_top(0);
		}
	};
	let edit = Callback::new(move |server: ServerRegistration| start_editing(Some(server)));
	// A copy to save as a new server: new ids, no saved passwords.
	let duplicate = Callback::new(move |server: ServerRegistration| {
		start_editing(Some(duplicate_of(&server)));
	});
	let save = move |server: ServerRegistration| {
		spawn_local(async move {
			if let Err(e) = link
				.call(CatalogCall::SaveServer {
					server,
					secrets: Vec::new(),
				})
				.await
			{
				notice.set(Some(e.message));
			}
			reload();
		});
	};
	let favorite = Callback::new(move |mut server: ServerRegistration| {
		server.favorite = !server.favorite;
		save(server);
	});
	// Drag a card onto a folder heading (or "Servers") to move it there; its menu has the same.
	let dragging = RwSignal::new(None::<RegistrationId>);
	let move_server = move |mut server: ServerRegistration, group: Option<GroupId>| {
		if server.group != group {
			server.group = group;
			save(server);
		}
	};
	let move_to = move |group: Option<GroupId>| {
		let Some(id) = dragging.get_untracked() else { return };
		dragging.set(None);
		if let Some(server) = servers.with_untracked(|s| s.iter().find(|s| s.id == id).cloned()) {
			move_server(server, group);
		}
	};
	let actions = CardActions {
		connect,
		edit,
		duplicate,
		delete,
		favorite,
		selected,
		database,
		dragging,
		menu: RwSignal::new(None),
		added_login: RwSignal::new(None),
	};

	let new_folder = move |_| {
		let Ok(Some(text)) = window().prompt_with_message(t!("Folder name")) else {
			return;
		};
		let Ok(name) = Name::new(&text) else { return };
		let group = ServerGroup {
			id: GroupId(Id::from_u128(0)),
			name,
			parent: None,
			sort_order: 0,
		};
		spawn_local(async move {
			if let Err(e) = link.call(CatalogCall::SaveGroup { group }).await {
				notice.set(Some(e.message));
			}
			reload();
		});
	};

	let sections = move || {
		let q = search.get().to_lowercase();
		let only = only.get();
		// Not twice: the one being edited is the card on top.
		let edited = editing.with(|e| e.as_ref().and_then(|(_, s)| s.as_ref().map(|s| s.id)));
		let all: Vec<ServerRegistration> = servers
			.get()
			.into_iter()
			.filter(|s| edited != Some(s.id))
			.filter(|s| only.is_none_or(|kind| s.environment.kind == kind))
			.filter(|s| {
				q.is_empty()
					|| summaries.with(|all| {
						all
							.get(&s.id)
							.is_some_and(|s| s.databases.iter().any(|d| d.name.to_lowercase().contains(&q)))
					}) || s.name.as_str().to_lowercase().contains(&q)
					|| s.address.to_string().to_lowercase().contains(&q)
					|| s
						.logins
						.iter()
						.any(|l| l.auth.display_user().to_lowercase().contains(&q))
			})
			.collect();
		let groups = groups.get();
		let mut out = Vec::new();
		let favorites: Vec<_> = all.iter().filter(|s| s.favorite).cloned().collect();
		if !favorites.is_empty() {
			out.push(Section::new(t!("Favorites").to_owned(), None, false, favorites));
		}
		// A favorite shows once, up there. Folders in tree order, each named by its path (Production › EU); empty ones too, so a card can be dropped in.
		for (g, path) in folder_paths(&groups) {
			let in_group: Vec<_> = all
				.iter()
				.filter(|s| !s.favorite && s.group == Some(g))
				.cloned()
				.collect();
			if !in_group.is_empty() || (q.is_empty() && only.is_none()) {
				out.push(Section::new(path, Some(g), true, in_group));
			}
		}
		let loose: Vec<_> = all
			.iter()
			.filter(|s| !s.favorite && s.group.is_none_or(|id| !groups.iter().any(|g| g.id == id)))
			.cloned()
			.collect();
		if !loose.is_empty() || (q.is_empty() && only.is_none() && !groups.is_empty()) {
			out.push(Section::new(t!("Servers").to_owned(), None, true, loose));
		}
		out
	};

	let cards = move || {
		let sections = sections();
		// Without folders or favorites there is one list, which needs no heading.
		let headings = sections.len() > 1 || sections.first().is_some_and(|s| s.group.is_some());
		sections
			.into_iter()
			.map(|section| {
				let to_connect = section.servers.clone();
				let count = to_connect.len();
				let cards = section
					.servers
					.into_iter()
					.map(|server| {
						let id = server.id;
						view! {
							<ServerCard
								server=server
								status=Signal::derive(move || reach.with(|r| r.get(&id).cloned()))
								summary=Signal::derive(move || summaries.with(|s| s.get(&id).cloned()))
								actions=actions
							/>
						}
					})
					.collect_view();
				let (target, droppable) = (section.group, section.droppable);
				let heading = headings.then(|| {
					view! {
						<h2
							class="home-section"
							class:drop-target=move || droppable && dragging.get().is_some()
							on:dragover=move |ev| {
								if droppable {
									ev.prevent_default();
								}
							}
							on:drop=move |ev| {
								if droppable {
									ev.prevent_default();
									move_to(target);
								}
							}
						>
							{icon(if section.group.is_some() { "folder" } else if droppable { "server" } else { "star" })}
							<span class="grow">{section.title}</span>
							{(section.group.is_some() && count > 1)
								.then(|| {
									view! {
										<button
											class="link-button"
											title=t!("Open every server in this folder")
											on:click=move |_| {
												for s in to_connect.clone() {
													connect.run(ConnectRequest::quick(s));
												}
											}
										>
											{t!("Connect all ({count})", count = count)}
										</button>
									}
								})}
						</h2>
					}
				});
				view! {
					{heading}
					<div class="server-grid">{cards}</div>
				}
			})
			.collect_view()
	};
	// How many servers each chip stands for; only environments in use get one.
	let chips = move || {
		let all = servers.get();
		ENVIRONMENTS
			.into_iter()
			.filter_map(|(kind, name)| {
				let count = all.iter().filter(|s| s.environment.kind == kind).count();
				(count > 0 && count < all.len()).then_some((kind, tr(name), count))
			})
			.collect::<Vec<_>>()
	};
	let chosen = Memo::new(move |_| {
		let id = selected.get()?;
		servers.with(|s| s.iter().find(|s| s.id == id).cloned())
	});

	let modal_view = move || match modal.get() {
		Modal::None => ().into_any(),
		Modal::Transfer(mode) => {
			let done = Callback::new(move |message: Option<String>| {
				modal.set(Modal::None);
				if let Some(message) = message {
					crate::notices::tell(crate::notices::Kind::Ok, t!("Connections imported"), &message);
					reload();
				}
			});
			crate::lazy::home_dialog(HomeDialog::Transfer(mode, done)).into_any()
		}
		Modal::Password(request) => {
			let submit = Callback::new(move |request: ConnectRequest| {
				modal.set(Modal::None);
				connect.run(request);
			});
			let cancel = Callback::new(move |()| modal.set(Modal::None));
			crate::lazy::home_dialog(HomeDialog::Password(request, submit, cancel)).into_any()
		}
	};

	let add = move |_| start_editing(None);
	let on_done = Callback::new(move |saved: Option<(ServerRegistration, bool)>| {
		editing.set(None);
		if let Some((server, and_connect)) = saved {
			selected.set(Some(server.id));
			database.set(None);
			docs.catalog_changed();
			if and_connect {
				connect.run(ConnectRequest::quick(server));
			}
		}
	});
	let editor = move || {
		editing
			.get()
			.map(|(_, server)| crate::lazy::server_editor(server, groups.get_untracked(), EditorPlace { panel, on_done }))
	};
	let is_editing = Memo::new(move |_| editing.with(Option::is_some));
	view! {
		<div class="home">
			<section class="home-main" aria-label=t!("Servers") node_ref=main>
				<header class="home-bar">
					<h1>{t!("Connect to Server")}</h1>
					<button class="flat" on:click=new_folder>
						{icon("folder-plus")}
						{t!("New folder")}
					</button>
					<button class="flat" on:click=move |_| modal.set(Modal::Transfer(TransferMode::Export))>
						{icon("upload")}
						{t!("Export…")}
					</button>
					<label class="button-like">
						{icon("file-input")} {t!("Import…")}
						<input
							type="file"
							class="visually-hidden"
							accept=".json,.ssmwbundle,.regsrvr,.xml"
							on:change=move |ev| {
								let input: web_sys::HtmlInputElement = event_target(&ev);
								spawn_local(async move {
									if let Some((name, bytes)) = read_file(&input).await {
										modal.set(Modal::Transfer(TransferMode::Import(name, bytes)));
									}
									input.set_value("");
								});
							}
						/>
					</label>
					<button class="primary" disabled=is_editing on:click=add>
						{icon("plus")}
						{t!("New server")}
					</button>
				</header>
				<div class="home-filters" role="group" aria-label=t!("Filter")>
					<label class="search-field">
						{icon("search")}
						<input
							type="search"
							placeholder=t!("Search name, host, login or database")
							aria-label=t!("Search servers")
							bind:value=search
						/>
					</label>
					<Show when=move || !chips().is_empty()>
						<button class="chip" aria-pressed=move || only.get().is_none().to_string() on:click=move |_| only.set(None)>
							{t!("All")}
							<span class="count">{move || servers.with(Vec::len)}</span>
						</button>
						{move || {
							chips()
								.into_iter()
								.map(|(kind, name, count)| {
									let tag = ssmw_domain::connection::EnvironmentTag {
										kind,
										color: None,
									};
									view! {
										<button
											class=format!("chip {}", environment_class(tag))
											aria-pressed=move || (only.get() == Some(kind)).to_string()
											on:click=move |_| only.update(|o| *o = if *o == Some(kind) { None } else { Some(kind) })
										>
											<i class="swatch" />
											{name}
											<span class="count">{count}</span>
										</button>
									}
								})
								.collect_view()
						}}
					</Show>
					<Show when=move || !summaries.with(HashMap::is_empty)>
						<p class="home-note">{t!("The largest databases show on each card: open one directly.")}</p>
					</Show>
				</div>
				<Show when=move || notice.get().is_some()>
					<p class="home-notice" role="alert">
						{icon("triangle-alert")}
						<span>{move || notice.get()}</span>
					</p>
				</Show>
				{editor}
				<Show when=move || loaded.get() && servers.with(Vec::is_empty) && !is_editing.get()>
					<div class="blank">
						<Mark />
						<strong>{t!("No saved servers yet.")}</strong>
						<p>{t!("Add one by its name or address, or bring yours over from SSMS with Import.")}</p>
						<button class="primary" on:click=add>
							{icon("plus")}
							{t!("Add your first server")}
						</button>
					</div>
				</Show>
				{cards}
			</section>
			<Show when=move || is_editing.get()>
				<aside class="home-panel" aria-label=t!("Help with the server") node_ref=panel />
			</Show>
			{move || {
				chosen
					.get()
					.filter(|_| !is_editing.get())
					.map(|server| {
						let id = server.id;
						view! {
							<OpenPanel
								server=server
								summary=Signal::derive(move || summaries.with(|s| s.get(&id).cloned()))
								actions=actions
							/>
						}
					})
			}}
		</div>
		{move || {
			actions
				.menu
				.get()
				.map(|(server, at)| {
					let items = card_menu(&server, actions, &groups.get_untracked(), move_server);
					view! {
						<Menu
							items=items
							at=at
							label=t!("Actions on {0}", 0 = server.name)
							on_close=Callback::new(move |()| actions.menu.set(None))
						/>
					}
				})
		}}
		{modal_view}
	}
}

/// A card's context menu.
fn card_menu(
	server: &ServerRegistration,
	actions: CardActions,
	groups: &[ServerGroup],
	move_server: impl Fn(ServerRegistration, Option<GroupId>) + Copy + Send + Sync + 'static,
) -> Vec<MenuItem> {
	let it = StoredValue::new(server.clone());
	let mut items = vec![MenuItem::new("plug", t!("Connect"), move || {
		actions.connect.run(ConnectRequest::quick(it.get_value()));
	})];
	if server.logins.len() > 1 {
		let logins = server
			.logins
			.iter()
			.map(|l| {
				let id = l.id;
				MenuItem::new("user", l.label.to_string(), move || {
					actions.connect.run(ConnectRequest {
						login: Some(id),
						..ConnectRequest::quick(it.get_value())
					});
				})
			})
			.collect();
		items.push(MenuItem::sub("users", t!("Connect as"), logins));
	}
	items.extend([
		MenuItem::Rule,
		MenuItem::new("pencil", t!("Edit…"), move || actions.edit.run(it.get_value())),
		MenuItem::new("copy", t!("Duplicate…"), move || {
			actions.duplicate.run(it.get_value());
		}),
		MenuItem::new("star", t!("Favorite"), move || actions.favorite.run(it.get_value())).checked(server.favorite),
	]);
	if !groups.is_empty() {
		let here = server.group;
		let mut folders =
			vec![MenuItem::new("", t!("No folder"), move || move_server(it.get_value(), None)).checked(here.is_none())];
		folders.extend(folder_paths(groups).into_iter().map(|(id, path)| {
			MenuItem::new("", path, move || move_server(it.get_value(), Some(id))).checked(here == Some(id))
		}));
		items.push(MenuItem::sub("folder", t!("Move to"), folders));
	}
	items.extend([
		MenuItem::Rule,
		MenuItem::new("trash-2", t!("Delete…"), move || actions.delete.run(it.get_value())).danger(),
	]);
	items
}

/// A Home section: a heading (with its folder, when it is one) and its servers.
struct Section {
	title: String,
	group: Option<GroupId>,
	/// Cards can be dropped on its heading (folders and "Servers", not Favorites).
	droppable: bool,
	servers: Vec<ServerRegistration>,
}

impl Section {
	const fn new(title: String, group: Option<GroupId>, droppable: bool, servers: Vec<ServerRegistration>) -> Self {
		Self {
			title,
			group,
			droppable,
			servers,
		}
	}
}

/// Folders in tree order (parents first, siblings by sort order then name), each with its path.
fn folder_paths(groups: &[ServerGroup]) -> Vec<(GroupId, String)> {
	fn walk(
		groups: &[ServerGroup],
		parent: Option<GroupId>,
		prefix: &str,
		depth: usize,
		out: &mut Vec<(GroupId, String)>,
	) {
		if depth > 16 {
			return;
		}
		let mut children: Vec<&ServerGroup> = groups.iter().filter(|g| g.parent == parent).collect();
		children.sort_by(|a, b| {
			a.sort_order
				.cmp(&b.sort_order)
				.then_with(|| a.name.as_str().cmp(b.name.as_str()))
		});
		for g in children {
			let path = if prefix.is_empty() {
				g.name.to_string()
			} else {
				format!("{prefix} › {}", g.name)
			};
			out.push((g.id, path.clone()));
			walk(groups, Some(g.id), &path, depth + 1, out);
		}
	}
	let mut out = Vec::new();
	walk(groups, None, "", 0, &mut out);
	// Folders whose parent is gone still show, at the top level.
	for g in groups {
		if !out.iter().any(|(id, _)| *id == g.id) {
			out.push((g.id, g.name.to_string()));
		}
	}
	out
}

/// A saved server as a new one: nil ids (the server creates them), "(copy)" in the name, no saved passwords.
fn duplicate_of(server: &ServerRegistration) -> ServerRegistration {
	let mut copy = server.clone();
	copy.id = RegistrationId(Id::from_u128(0));
	copy.favorite = false;
	if let Ok(name) = Name::new(&t!("{0} (copy)").replace("{0}", server.name.as_str())) {
		copy.name = name;
	}
	// New logins have nil ids (the server assigns them), so the default is the one at the top.
	if let Some(i) = server
		.default_login
		.and_then(|d| copy.logins.iter().position(|l| l.id == d))
	{
		let default = copy.logins.remove(i);
		copy.logins.insert(0, default);
	}
	for login in &mut copy.logins {
		login.id = LoginProfileId(Id::from_u128(0));
		login.has_secret = false;
	}
	copy.default_login = copy.logins.first().map(|l| l.id);
	copy
}

#[cfg(test)]
mod tests {
	use ssmw_domain::connection::{AuthMethod, LoginProfile};

	use super::*;

	fn group(n: u128, name: &str, parent: Option<u128>) -> ServerGroup {
		ServerGroup {
			id: GroupId(Id::from_u128(n)),
			name: Name::new(name).expect("name"),
			parent: parent.map(|p| GroupId(Id::from_u128(p))),
			sort_order: 0,
		}
	}

	#[test]
	fn nested_folders_show_their_path_in_tree_order() {
		let groups = [
			group(3, "Paris", Some(2)),
			group(1, "Prod", None),
			group(2, "EU", Some(1)),
			group(4, "Dev", None),
		];
		let paths: Vec<String> = folder_paths(&groups).into_iter().map(|(_, p)| p).collect();
		assert_eq!(paths, ["Dev", "Prod", "Prod › EU", "Prod › EU › Paris"]);
	}

	#[test]
	fn a_duplicate_is_new_with_its_default_login_first() {
		let login = |n: u128, label: &str| LoginProfile {
			id: LoginProfileId(Id::from_u128(n)),
			label: Name::new(label).expect("label"),
			auth: AuthMethod::SqlServer { user: label.into() },
			remember_secret: true,
			has_secret: true,
			default_database: None,
		};
		let server = ServerRegistration {
			id: RegistrationId(Id::from_u128(9)),
			name: Name::new("Shop").expect("name"),
			address: ssmw_domain::ServerAddress::parse("db,1433").expect("address"),
			group: None,
			environment: ssmw_domain::connection::EnvironmentTag::default(),
			favorite: true,
			options: ssmw_domain::connection::ConnectionOptions::default(),
			logins: vec![login(1, "sa"), login(2, "reader")],
			default_login: Some(LoginProfileId(Id::from_u128(2))),
			notes: String::new(),
		};
		let copy = duplicate_of(&server);
		assert_eq!(copy.name.as_str(), "Shop (copy)");
		assert!(copy.id.0 == Id::from_u128(0) && !copy.favorite);
		assert_eq!(copy.logins[0].label.as_str(), "reader");
		assert!(copy.logins.iter().all(|l| l.id.0 == Id::from_u128(0) && !l.has_secret));
	}
}
