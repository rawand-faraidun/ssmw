//! The servers page: saved servers as cards — what they are, their largest databases, whether they answer, how their
//! backups stand — in folders (nested, drag a card onto one to move it), with search, filters by environment, and a
//! panel to open the chosen one: as which login, in which database.

pub(crate) mod add_login;
mod card;
pub(crate) mod drafts;
mod editor;
mod entra;
mod folder;
mod panel;
mod prompt;
mod sign_in;
pub(crate) mod summary;
mod transfer;

use leptos::prelude::*;
use leptos::task::spawn_local;
use std::collections::HashMap;

use ssmw_domain::connection::{Audience, EnvironmentKind, Reachability, ServerGroup, ServerRegistration};
use ssmw_domain::{GroupId, Id, LoginProfileId, Name, RegistrationId, Secret};
use ssmw_protocol::{CatalogCall, Reply};
use ssmw_ui_kit::{Mark, Menu, MenuItem, icon, tr};

use self::card::ServerCard;
pub(crate) use self::editor::{EditorPlace, ServerEditor};
use self::entra::{AskEntra, EntraAsk, EntraSignIn};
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
	/// A folder to make or change, all of them, and whether something was saved.
	Folder(ServerGroup, Vec<ServerGroup>, Callback<bool>),
	/// A password that isn't saved: submit, cancel.
	Password(Box<ConnectRequest>, Callback<ConnectRequest>, Callback<()>),
	/// A sign-in to Microsoft Entra, and when it is closed.
	Entra(EntraAsk, Callback<()>),
}

pub(crate) fn dialog(ask: HomeDialog) -> AnyView {
	match ask {
		HomeDialog::Transfer(mode, done) => view! { <TransferDialog mode=mode on_done=done /> }.into_any(),
		HomeDialog::Folder(folder, all, done) => {
			view! { <folder::FolderDialog folder=folder all=all on_done=done /> }.into_any()
		}
		HomeDialog::Password(request, submit, cancel) => {
			view! { <PasswordPrompt request=*request on_submit=submit on_cancel=cancel /> }.into_any()
		}
		HomeDialog::Entra(ask, close) => view! { <EntraSignIn ask=ask on_close=close /> }.into_any(),
	}
}

/// The server wants a sign-in to Microsoft Entra first.
pub(crate) fn needs_entra(message: &str) -> bool {
	entra::needed(message)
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
	/// The card a dragged one is over, and whether it would go after it.
	over: RwSignal<Option<(RegistrationId, bool)>>,
	/// Puts a server beside another: which, beside which, after it.
	place: Callback<(RegistrationId, RegistrationId, bool)>,
	/// The open context menu: the server and where.
	menu: RwSignal<Option<(ServerRegistration, (f64, f64))>>,
	/// Which of the user's servers others may use.
	sharing: RwSignal<HashMap<RegistrationId, Audience>>,
	/// Servers of others, and whose they are.
	shared_by: RwSignal<HashMap<RegistrationId, String>>,
	/// A login the panel just added: chosen when the panel is drawn again with it.
	added_login: RwSignal<Option<LoginProfileId>>,
}

/// Which modal is open.
#[derive(Debug, Clone)]
enum Modal {
	None,
	Transfer(TransferMode),
	Folder(ServerGroup),
	Password(Box<ConnectRequest>),
	Entra(EntraAsk),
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
	// What others share with the user.
	let others = RwSignal::new(Vec::<ServerRegistration>::new());
	let (sharing, shared_by) = (RwSignal::new(HashMap::new()), RwSignal::new(HashMap::new()));
	let all_servers = move || [servers.get(), others.get()].concat();
	let loaded = RwSignal::new(false);
	let groups = RwSignal::new(Vec::<ServerGroup>::new());
	let by_hand = RwSignal::new(false);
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
		let ids: Vec<RegistrationId> = untrack(all_servers).iter().map(|s| s.id).collect();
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
				Ok(Reply::Home {
					servers: s,
					groups: g,
					by_hand: chosen,
					sharing: with,
					shared,
				}) => {
					by_hand.set(chosen);
					sharing.set(with.into_iter().collect());
					shared_by.set(shared.iter().map(|s| (s.server.id, s.by.clone())).collect());
					let shared: Vec<_> = shared.into_iter().map(|s| s.server).collect();
					for server in s.iter().chain(&shared) {
						recall(server.id);
					}
					// One is always chosen: the one that was, else the first.
					if !selected.with_untracked(|id| s.iter().chain(&shared).any(|s| Some(s.id) == *id)) {
						let first = s
							.iter()
							.find(|s| s.favorite)
							.or_else(|| s.first())
							.or_else(|| shared.first());
						selected.set(first.map(|s| s.id));
						database.set(None);
					}
					servers.set(s);
					others.set(shared);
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
	provide_context(AskEntra(Callback::new(move |ask| modal.set(Modal::Entra(ask)))));
	// After a sign-in it goes on where it stopped.
	let this = StoredValue::new(None::<Callback<ConnectRequest>>);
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
				Err(e) if entra::needed(&e.message) => {
					let Some(profile) = login
						.and_then(|l| server.logins.iter().find(|p| p.id == l))
						.or_else(|| server.quick_login())
					else {
						return;
					};
					let (address, auth) = (server.address.clone(), profile.auth.clone());
					let again = StoredValue::new(Some(ConnectRequest {
						server,
						login,
						secret: None,
						remember: false,
						database,
					}));
					let then = Callback::new(move |()| {
						if let Some(request) = again.try_update_value(Option::take).flatten() {
							this.with_value(|connect: &Option<Callback<ConnectRequest>>| {
								if let Some(connect) = connect {
									connect.run(request);
								}
							});
						}
					});
					modal.set(Modal::Entra(EntraAsk { address, auth, then }));
				}
				Err(e) => notice.set(Some(format!("{}: {}", server.name, e.message))),
			}
		});
	});
	this.set_value(Some(connect));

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
	// One call after another, then what the server has.
	let send = move |calls: Vec<CatalogCall>| {
		spawn_local(async move {
			for call in calls {
				if let Err(e) = link.call(call).await {
					notice.set(Some(e.message));
					break;
				}
			}
			reload();
		});
	};
	// A card dropped on another goes beside it, into its folder too. Favorites have their own place.
	let place = Callback::new(move |(moved, beside, after): (RegistrationId, RegistrationId, bool)| {
		dragging.set(None);
		let mut all = servers.get_untracked();
		let Some((order, group)) = placed(&all, moved, beside, after) else {
			return;
		};
		let mut calls = Vec::new();
		if let Some(server) = all.iter_mut().find(|s| s.id == moved && s.group != group) {
			server.group = group;
			calls.push(CatalogCall::SaveServer {
				server: server.clone(),
				secrets: Vec::new(),
			});
		}
		all.sort_by_key(|s| order.iter().position(|id| *id == s.id));
		servers.set(all);
		calls.push(CatalogCall::OrderServers { servers: order });
		send(calls);
	});
	let actions = CardActions {
		connect,
		edit,
		duplicate,
		delete,
		favorite,
		selected,
		database,
		dragging,
		over: RwSignal::new(None),
		place,
		menu: RwSignal::new(None),
		sharing,
		shared_by,
		added_login: RwSignal::new(None),
	};

	// Administrators share a server with others, where there are others.
	let may_share = crate::features::settings::accounts::use_me()
		.is_some_and(|m| m.has_accounts() && m.user.role == ssmw_domain::identity::Role::Admin);
	let share = Callback::new(move |(server, with): (ServerRegistration, Option<Audience>)| {
		let id = server.id;
		let share = move || send(vec![CatalogCall::ShareServer { id, with }]);
		if with.is_none() {
			share();
			return;
		}
		let mut question = ssmw_ui_kit::Question::new(&t!("Share “{0}” with others?", 0 = server.name), t!("Share server"));
		t!(
			"They connect with the logins saved in it and can do on the SQL Server what those may. They can't see the passwords or change the server."
		)
		.clone_into(&mut question.detail);
		confirm.ask(question, share);
	});

	// The open menu of a folder, and where.
	let folder_menu = RwSignal::new(None::<(ServerGroup, (f64, f64))>);
	let can_query =
		use_context::<ssmw_domain::identity::Role>().is_some_and(ssmw_domain::identity::Role::can_open_query_windows);
	let folder_items = move |folder: &ServerGroup| {
		let it = folder.clone();
		let id = folder.id;
		// The folders beside it, in their order.
		let beside: Vec<GroupId> = groups.with_untracked(|all| {
			let near = |id: GroupId| all.iter().any(|g| g.id == id && g.parent == folder.parent);
			folder_paths(all)
				.into_iter()
				.map(|(id, _)| id)
				.filter(|id| near(*id))
				.collect()
		});
		let at = beside.iter().position(|g| *g == id).unwrap_or_default();
		let step = move |to: Option<usize>| {
			let mut order = beside.clone();
			if let Some(to) = to.filter(|to| *to < order.len()) {
				order.swap(at, to);
				send(vec![CatalogCall::OrderGroups { groups: order }]);
			}
		};
		let (up, down) = (step.clone(), step);
		let last = groups.with_untracked(|all| all.iter().filter(|g| g.parent == folder.parent).count()) <= at + 1;
		let edited = it.clone();
		// Its servers, with those of the folders inside it.
		let inside: Vec<RegistrationId> = groups.with_untracked(|all| {
			let of = folders_in(all, id);
			servers.with_untracked(|s| {
				s.iter()
					.filter(|s| s.group.is_some_and(|g| of.contains(&g)))
					.map(|s| s.id)
					.collect()
			})
		});
		let has_servers = !inside.is_empty();
		let mut items = vec![
			MenuItem::new("server-cog", t!("New Query on All Servers"), move || {
				docs.open_many_servers(inside.clone());
			})
			.enabled(has_servers),
			MenuItem::Rule,
		];
		if !can_query {
			items.clear();
		}
		items.extend([
			MenuItem::new("pencil", t!("Edit…"), move || {
				modal.set(Modal::Folder(edited.clone()));
			}),
			MenuItem::new("folder-plus", t!("New folder inside…"), move || {
				modal.set(Modal::Folder(new_folder(Some(id))));
			}),
			MenuItem::Rule,
			MenuItem::new("arrow-up", t!("Move up"), move || up(at.checked_sub(1))).enabled(at > 0),
			MenuItem::new("arrow-down", t!("Move down"), move || down(Some(at + 1))).enabled(!last),
			MenuItem::Rule,
			MenuItem::new("trash-2", t!("Delete…"), move || {
				let question = t!(
					"Delete the folder “{0}”? What is in it stays and moves one level up.",
					0 = it.name
				);
				confirm.ask(
					ssmw_ui_kit::Question::new(&question, t!("Delete folder")).danger(),
					move || send(vec![CatalogCall::DeleteGroup { id }]),
				);
			})
			.danger(),
		]);
		items
	};

	let sections = move || {
		let q = search.get().to_lowercase();
		let only = only.get();
		// Not twice: the one being edited is the card on top.
		let edited = editing.with(|e| e.as_ref().and_then(|(_, s)| s.as_ref().map(|s| s.id)));
		let (theirs, all): (Vec<_>, Vec<_>) = all_servers()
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
			.partition(|s| shared_by.with(|by| by.contains_key(&s.id)));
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
		if !theirs.is_empty() {
			out.push(Section {
				shared: true,
				..Section::new(t!("Shared with you").to_owned(), None, false, theirs)
			});
		}
		out
	};

	let cards = move || {
		let sections = sections();
		// Without folders or favorites there is one list, which needs no heading.
		let headings = sections.len() > 1 || sections.first().is_some_and(|s| s.group.is_some() || s.shared);
		sections
			.into_iter()
			.map(|section| {
				let to_connect = section.servers.clone();
				let count = to_connect.len();
				let glyph = section.icon();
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
							{icon(glyph)}
							<span class="grow">{section.title}</span>
							{section
								.group
								.map(|id| {
									let open_menu = move |at: (f64, f64)| {
										folder_menu
											.set(groups.with_untracked(|all| all.iter().find(|g| g.id == id).cloned()).map(|g| (g, at)));
									};
									view! {
										<button
											class="ghost icon-only"
											aria-haspopup="menu"
											title=t!("Actions on this folder")
											aria-label=t!("Actions on this folder")
											on:click=move |ev| {
												let el: web_sys::HtmlElement = event_target(&ev);
												let at = el.get_bounding_client_rect();
												open_menu((at.left(), at.bottom()));
											}
										>
											{icon("chevron-down")}
										</button>
									}
								})}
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
		let all = all_servers();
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
		all_servers().into_iter().find(|s| s.id == id)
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
		Modal::Folder(folder) => {
			let done = Callback::new(move |saved: bool| {
				modal.set(Modal::None);
				if saved {
					reload();
				}
			});
			crate::lazy::home_dialog(HomeDialog::Folder(folder, groups.get_untracked(), done)).into_any()
		}
		Modal::Password(request) => {
			let submit = Callback::new(move |request: ConnectRequest| {
				modal.set(Modal::None);
				connect.run(request);
			});
			let cancel = Callback::new(move |()| modal.set(Modal::None));
			crate::lazy::home_dialog(HomeDialog::Password(request, submit, cancel)).into_any()
		}
		Modal::Entra(ask) => {
			let close = Callback::new(move |()| modal.set(Modal::None));
			crate::lazy::home_dialog(HomeDialog::Entra(ask, close)).into_any()
		}
	};

	let add = move |_| start_editing(None);
	let waiting = crate::open_files::use_open_files().waiting;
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
	let nothing_saved = Memo::new(move |_| loaded.get() && all_servers().is_empty());
	view! {
		<div class="home">
			<section class="home-main" aria-label=t!("Servers") node_ref=main>
				<header class="home-bar">
					<h1>{t!("Connect to Server")}</h1>
					<button class="flat" on:click=move |_| modal.set(Modal::Folder(new_folder(None)))>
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
				<div class="home-filters" role="group" aria-label=t!("Filter") hidden=nothing_saved>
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
							<span class="count">{move || all_servers().len()}</span>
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
				<Show when=move || !waiting.with(Vec::is_empty)>{crate::lazy::waiting_files}</Show>
				{editor}
				<Show when=move || nothing_saved.get() && !is_editing.get()>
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
					let neighbours = servers.with_untracked(|all| neighbours(all, &server));
					let order = by_hand.get_untracked();
					let forget = move || send(
						vec![
							CatalogCall::OrderServers {
								servers: Vec::new(),
							},
						],
					);
					let mut items = connect_menu(&server, actions);
					if !actions.shared_by.with_untracked(|by| by.contains_key(&server.id)) {
						items.extend(card_menu(&server, actions, &groups.get_untracked(), move_server));
						let last = items.len() - 2;
						items.insert(last, order_menu(&server, actions, neighbours, order, forget));
						if may_share {
							items.insert(last, share_menu(&server, actions, share));
						}
					}
					// Somebody else's server is only there to be used.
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
		{move || {
			folder_menu
				.get()
				.map(|(folder, at)| {
					view! {
						<Menu
							items=folder_items(&folder)
							at=at
							label=t!("Actions on {0}", 0 = folder.name)
							on_close=Callback::new(move |()| folder_menu.set(None))
						/>
					}
				})
		}}
		{modal_view}
	}
}

/// A folder that isn't there yet.
fn new_folder(parent: Option<GroupId>) -> ServerGroup {
	ServerGroup {
		id: GroupId(Id::from_u128(0)),
		name: Name::new("-").expect("a name"),
		parent,
		sort_order: i32::MAX,
	}
}

/// Whether two cards are drawn under one heading: favorites, a folder, or neither.
fn together(a: &ServerRegistration, b: &ServerRegistration) -> bool {
	a.favorite == b.favorite && (a.favorite || a.group == b.group)
}

/// The order after `moved` went beside another, and the folder it is in then. `None`: it can't go there.
fn placed(
	all: &[ServerRegistration],
	moved: RegistrationId,
	beside: RegistrationId,
	after: bool,
) -> Option<(Vec<RegistrationId>, Option<GroupId>)> {
	let find = |id: RegistrationId| all.iter().find(|s| s.id == id);
	let (server, other) = (find(moved)?, find(beside)?);
	if moved == beside || server.favorite != other.favorite {
		return None;
	}
	let mut order: Vec<RegistrationId> = all.iter().map(|s| s.id).filter(|id| *id != moved).collect();
	let at = order.iter().position(|id| *id == beside)? + usize::from(after);
	order.insert(at, moved);
	Some((order, if server.favorite { server.group } else { other.group }))
}

/// The cards before and after one, under the same heading.
fn neighbours(
	all: &[ServerRegistration],
	server: &ServerRegistration,
) -> (Option<RegistrationId>, Option<RegistrationId>) {
	let near: Vec<RegistrationId> = all.iter().filter(|s| together(s, server)).map(|s| s.id).collect();
	let Some(at) = near.iter().position(|id| *id == server.id) else {
		return (None, None);
	};
	(at.checked_sub(1).map(|i| near[i]), near.get(at + 1).copied())
}

/// Moving a card without a mouse, and going back to the order of last use.
fn order_menu(
	server: &ServerRegistration,
	actions: CardActions,
	(before, after): (Option<RegistrationId>, Option<RegistrationId>),
	by_hand: bool,
	forget: impl Fn() + Send + Sync + 'static,
) -> MenuItem {
	let id = server.id;
	let go = move |beside: Option<RegistrationId>, after: bool| {
		if let Some(beside) = beside {
			actions.place.run((id, beside, after));
		}
	};
	MenuItem::sub(
		"list-ordered",
		t!("Order"),
		vec![
			MenuItem::new("arrow-up", t!("Move up"), move || go(before, false)).enabled(before.is_some()),
			MenuItem::new("arrow-down", t!("Move down"), move || go(after, true)).enabled(after.is_some()),
			MenuItem::Rule,
			MenuItem::new("", t!("By last use"), forget).checked(!by_hand),
		],
	)
}

/// Who else may use a server.
fn share_menu(
	server: &ServerRegistration,
	actions: CardActions,
	share: Callback<(ServerRegistration, Option<Audience>)>,
) -> MenuItem {
	let now = actions.sharing.with_untracked(|s| s.get(&server.id).copied());
	let choices = [
		(None, t!("Nobody else")),
		(Some(Audience::Operators), t!("Operators and administrators")),
		(Some(Audience::Everyone), t!("Everyone who can sign in")),
	];
	let items = choices.into_iter().map(|(with, name)| {
		let it = server.clone();
		MenuItem::new("", name, move || share.run((it.clone(), with))).checked(now == with)
	});
	MenuItem::sub("users", t!("Share with"), items.collect())
}

/// The beginning of a card's context menu.
fn connect_menu(server: &ServerRegistration, actions: CardActions) -> Vec<MenuItem> {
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
	items
}

/// The rest of it, for a server of one's own.
fn card_menu(
	server: &ServerRegistration,
	actions: CardActions,
	groups: &[ServerGroup],
	move_server: impl Fn(ServerRegistration, Option<GroupId>) + Copy + Send + Sync + 'static,
) -> Vec<MenuItem> {
	let it = StoredValue::new(server.clone());
	let mut items = vec![
		MenuItem::Rule,
		MenuItem::new("pencil", t!("Edit…"), move || actions.edit.run(it.get_value())),
		MenuItem::new("copy", t!("Duplicate…"), move || {
			actions.duplicate.run(it.get_value());
		}),
		MenuItem::new("star", t!("Favorite"), move || actions.favorite.run(it.get_value())).checked(server.favorite),
	];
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
	/// Others' servers.
	shared: bool,
	servers: Vec<ServerRegistration>,
}

impl Section {
	const fn new(title: String, group: Option<GroupId>, droppable: bool, servers: Vec<ServerRegistration>) -> Self {
		Self {
			title,
			group,
			droppable,
			shared: false,
			servers,
		}
	}

	const fn icon(&self) -> &'static str {
		if self.shared {
			"users"
		} else if self.group.is_some() {
			"folder"
		} else if self.droppable {
			"server"
		} else {
			"star"
		}
	}
}

/// A folder and all folders inside it.
fn folders_in(groups: &[ServerGroup], folder: GroupId) -> Vec<GroupId> {
	let mut found = vec![folder];
	let mut at = 0;
	while at < found.len() {
		let parent = Some(found[at]);
		for g in groups.iter().filter(|g| g.parent == parent) {
			if !found.contains(&g.id) {
				found.push(g.id);
			}
		}
		at += 1;
	}
	found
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

	fn saved(n: u128) -> ServerRegistration {
		ServerRegistration {
			id: RegistrationId(Id::from_u128(n)),
			name: Name::new("Shop").expect("name"),
			address: ssmw_domain::ServerAddress::parse("db,1433").expect("address"),
			group: None,
			environment: ssmw_domain::connection::EnvironmentTag::default(),
			favorite: false,
			options: ssmw_domain::connection::ConnectionOptions::default(),
			logins: Vec::new(),
			default_login: None,
			notes: String::new(),
		}
	}

	#[test]
	fn a_card_goes_beside_another_and_into_its_folder() {
		let server = |n: u128, favorite: bool, group: Option<u128>| ServerRegistration {
			favorite,
			group: group.map(|g| GroupId(Id::from_u128(g))),
			..saved(n)
		};
		let id = |n: u128| RegistrationId(Id::from_u128(n));
		let all = [
			server(1, false, None),
			server(2, true, None),
			server(3, false, Some(7)),
			server(4, false, Some(7)),
		];
		let (order, group) = placed(&all, id(1), id(3), true).expect("placed");
		assert_eq!(order, [id(2), id(3), id(1), id(4)]);
		assert_eq!(group, Some(GroupId(Id::from_u128(7))));
		assert_eq!(placed(&all, id(1), id(2), false), None, "favorites are apart");
		assert_eq!(neighbours(&all, &all[2]), (None, Some(id(4))));
		assert_eq!(neighbours(&all, &all[0]), (None, None));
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
			favorite: true,
			logins: vec![login(1, "sa"), login(2, "reader")],
			default_login: Some(LoginProfileId(Id::from_u128(2))),
			..saved(9)
		};
		let copy = duplicate_of(&server);
		assert_eq!(copy.name.as_str(), "Shop (copy)");
		assert!(copy.id.0 == Id::from_u128(0) && !copy.favorite);
		assert_eq!(copy.logins[0].label.as_str(), "reader");
		assert!(copy.logins.iter().all(|l| l.id.0 == Id::from_u128(0) && !l.has_secret));
	}
}
