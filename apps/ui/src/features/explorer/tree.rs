//! Object Explorer: one lazy tree per open connection. Folders can be filtered by name (Filter… in the context menu);
//! a node dragged into a query window drops its bracketed name.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::objects::{Measure, NodeState, ObjectKind, ObjectNode, ObjectRef};
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_ui_kit::{icon, known, start_edge, takes_focus, toward};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::explorer::menu::{MenuRequest, use_explorer_menu};
use crate::features::explorer::properties::use_selection;
use crate::workspace::{OpenServer, custom_color, environment_badge, environment_class, use_open_servers};

/// Name filters on folders (Filter… in the context menu): the text shown children must contain.
pub(crate) type ExplorerFilters = RwSignal<std::collections::HashMap<(ConnectionId, ObjectRef), String>>;

/// Bumped by the pane's refresh button: the selected folder of the server in front loads again (the server itself when
/// nothing with children is selected).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExplorerRefresh(pub(crate) RwSignal<u32>);

/// Set to reload one kind of folder of a server wherever it is open (after the page that changed its contents):
/// `(connection, folder kind, a counter so the same folder can reload again)`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExplorerReload(pub(crate) RwSignal<Option<(ConnectionId, ObjectKind, u32)>>);

impl ExplorerReload {
	/// Reloads the open `folder`s of a server.
	pub(crate) fn folder(self, connection: ConnectionId, folder: ObjectKind) {
		self.0.update(|r| {
			let n = r.map_or(0, |(.., n)| n.wrapping_add(1));
			*r = Some((connection, folder, n));
		});
	}
}

pub(crate) fn use_explorer_filters() -> ExplorerFilters {
	use_context::<ExplorerFilters>().expect("explorer filters provided by the shell")
}

/// What dropping a node into the editor inserts: its bracketed name (`[sales].[Customer]`, `[CustomerId]`).
pub(crate) fn drag_name(node: &ObjectNode) -> Option<String> {
	use ssmw_tsql::quote_ident;
	let r = &node.reference;
	if r.kind.is_folder() {
		return None;
	}
	if let Some(child) = &r.child {
		return quote_ident(child).ok();
	}
	match (&r.schema, &r.name) {
		(Some(schema), Some(name)) if !schema.is_empty() => {
			Some(format!("{}.{}", quote_ident(schema).ok()?, quote_ident(name).ok()?))
		}
		(_, Some(name)) => quote_ident(name).ok(),
		_ if r.kind == ObjectKind::Database => r.database.as_deref().and_then(|d| quote_ident(d).ok()),
		_ => None,
	}
}

/// Nodes from the server, its folders in the user's language.
pub(crate) fn named(mut nodes: Vec<ObjectNode>) -> Vec<ObjectNode> {
	for node in &mut nodes {
		if node.reference.kind.is_folder() {
			node.label = known(&node.label);
		}
	}
	nodes
}

/// What is said beside a node's name: what it is, and how big.
pub(crate) fn about(node: &ObjectNode) -> String {
	let size = node.measure.map(|m| match m {
		Measure::Kilobytes(kb) => disk_text(kb),
		Measure::Rows(n) => crate::features::query::results::thousands(n),
	});
	let parts: Vec<String> = node.detail.clone().into_iter().chain(size).collect();
	parts.join(", ")
}

/// `80 MB`, `2.4 GB`: the size of a database.
pub(crate) fn disk_text(kb: u64) -> String {
	#[allow(clippy::cast_precision_loss, reason = "display only")]
	let mb = kb as f64 / 1024.0;
	match mb {
		..1024.0 => format!("{:.0} MB", mb.ceil()),
		..1_048_576.0 => format!("{:.1} GB", mb / 1024.0),
		_ => format!("{:.1} TB", mb / 1_048_576.0),
	}
}

/// The icon of a node kind.
pub(crate) fn kind_icon(kind: ObjectKind) -> &'static str {
	use ObjectKind as K;
	match kind {
		K::Server | K::LinkedServer => "server",
		K::Database => "database",
		K::Table => "table-2",
		K::View | K::ViewsFolder => "panels-top-left",
		K::Column | K::Parameter | K::ColumnsFolder | K::ParametersFolder => "columns-3",
		K::Key | K::KeysFolder | K::Certificate | K::AsymmetricKey | K::SymmetricKey | K::Proxy => "key-round",
		K::Constraint | K::ConstraintsFolder => "shield-check",
		K::Index | K::IndexesFolder => "list-ordered",
		K::Statistic | K::StatisticsFolder => "chart-column",
		K::Trigger | K::DatabaseTrigger | K::ServerTrigger | K::Alert | K::TriggersFolder => "zap",
		K::StoredProcedure => "workflow",
		K::Function => "square-function",
		K::Type => "braces",
		K::Sequence => "hash",
		K::Synonym => "link",
		K::Schema => "layers",
		K::Assembly | K::ServerObjectsFolder => "box",
		K::Login | K::User | K::Operator => "user",
		K::ServerRole | K::DatabaseRole => "users",
		K::Credential | K::ScopedCredential | K::ServerSecurityFolder | K::DatabaseSecurityFolder => "lock-keyhole",
		K::Endpoint => "plug",
		K::BackupDevice | K::StorageFolder => "hard-drive",
		K::ErrorLog => "file-text",
		K::XeSession => "activity",
		K::DatabaseMail => "message-square-text",
		K::ResourceGovernor => "gauge",
		K::Job | K::AgentFolder => "calendar-clock",
		K::AvailabilityGroup | K::AlwaysOnFolder => "copy-check",
		K::ManagementFolder => "wrench",
		K::ReplicationFolder => "copy-plus",
		K::ProgrammabilityFolder => "code-xml",
		k if k.is_folder() => "folder",
		_ => "box",
	}
}

/// What the box above the tree holds: objects whose name doesn't contain it are hidden. Folders, and what is open,
/// stay, so the way to a match is never lost.
#[derive(Debug, Clone, Copy)]
struct NameFilter(RwSignal<String>);

impl NameFilter {
	fn hides(self, kind: ObjectKind, open: bool, label: &str) -> bool {
		use ObjectKind as K;
		if open || kind.is_folder() || matches!(kind, K::Server | K::Column | K::Parameter) {
			return false;
		}
		self.0.with(|text| {
			let text = text.trim().to_lowercase();
			!text.is_empty() && !label.to_lowercase().contains(&text)
		})
	}
}

#[derive(Debug, Clone, PartialEq)]
enum Load {
	Idle,
	Loading,
	Ready(Vec<ObjectNode>),
	Failed(String),
}

/// The server of the workspace in front. Every connection's tree stays mounted (expanded folders survive switching
/// tabs); only the current one shows.
/// Arrows, Home and End go through the rows on screen, whatever their depth; Left and Right also leave and enter a
/// node once it is folded or open.
fn walk(ev: leptos::ev::KeyboardEvent) {
	use wasm_bindgen::JsCast as _;
	if ev.default_prevented() || ev.ctrl_key() || ev.alt_key() || ev.meta_key() {
		return;
	}
	let tree = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
	let Some(list) = tree.and_then(|t| t.query_selector_all(".tree-row").ok()) else {
		return;
	};
	let rows: Vec<web_sys::HtmlElement> = (0..list.length())
		.filter_map(|i| list.item(i)?.dyn_into::<web_sys::HtmlElement>().ok())
		// Folded, filtered out or of another server: no box.
		.filter(|row| row.offset_width() > 0)
		.collect();
	let Some(here) = ssmw_ui_kit::focused().and_then(|f| rows.iter().position(|row| *row == f)) else {
		return;
	};
	let next = match toward(&ev.key()) {
		"ArrowDown" | "ArrowRight" => here + 1,
		"ArrowUp" => here.saturating_sub(1),
		"ArrowLeft" => {
			let parent = rows[here]
				.parent_element()
				.and_then(|item| item.parent_element())
				.and_then(|group| group.closest("[role=treeitem]").ok().flatten())
				.and_then(|item| item.query_selector(".tree-row").ok().flatten());
			match parent.and_then(|p| rows.iter().position(|row| **row == p)) {
				Some(parent) => parent,
				None => return,
			}
		}
		"Home" => 0,
		"End" => rows.len() - 1,
		_ => return,
	};
	ev.prevent_default();
	if let Some(row) = rows.get(next) {
		let _ = row.focus();
	}
}

#[component]
pub(crate) fn ObjectExplorer() -> impl IntoView {
	let open = use_open_servers();
	let docs = use_documents();
	let names = NameFilter(RwSignal::new(String::new()));
	provide_context(names);
	view! {
		<label class="explorer-filter">
			{icon("list-filter")}
			<input
				type="search"
				aria-label=t!("Filter by name")
				placeholder=t!("Filter by name")
				prop:value=move || names.0.get()
				on:input=move |ev| names.0.set(event_target_value(&ev))
				on:keydown=move |ev| {
					if ev.key() == "Escape" {
						names.0.set(String::new());
					}
				}
			/>
		</label>
		<ul class="tree" role="tree" aria-label=t!("Object Explorer") on:keydown=walk>
			<For each=move || open.get() key=|s| s.connection let:server>
				{
					let connection = server.connection;
					view! {
						<div role="none" hidden=move || docs.current.get() != Some(connection)>
							<ServerRoot server=server />
						</div>
					}
				}
			</For>
		</ul>
	}
}

#[component]
fn ServerRoot(server: OpenServer) -> impl IntoView {
	let root = ObjectNode {
		reference: ObjectRef::server(),
		label: server.name.clone(),
		detail: None,
		measure: None,
		expandable: true,
		state: NodeState::Normal,
	};
	let badge = environment_badge(server.environment);
	let title = format!("{} · {}", server.info.product_name(), server.login);
	view! {
		<div class=environment_class(server.environment) style=("--env", custom_color(server.environment)) title=title>
			<TreeNode connection=server.connection node=root start_open=true badge=badge />
		</div>
	}
}

#[component]
fn TreeNode(
	connection: ConnectionId,
	node: ObjectNode,
	/// How deep it sits (indentation).
	#[prop(optional)]
	depth: u8,
	#[prop(optional)] start_open: bool,
	/// The environment of a server (`PROD`).
	#[prop(optional)]
	badge: &'static str,
) -> impl IntoView {
	let names = expect_context::<NameFilter>();
	let link = use_link();
	let selection = use_selection();
	let menu = use_explorer_menu();
	let selected_node = StoredValue::new(node.clone());
	let expanded = RwSignal::new(false);
	let load = RwSignal::new(Load::Idle);
	let reference = StoredValue::new(node.reference.clone());
	let filters = use_explorer_filters();
	let filter_key = (connection, node.reference.clone());
	let filter = {
		let key = filter_key.clone();
		Memo::new(move |_| filters.with(|f| f.get(&key).cloned()))
	};
	let drag = drag_name(&node);

	let fetch = move || {
		load.set(Load::Loading);
		spawn_local(async move {
			let call = ExplorerCall::Children {
				connection,
				node: reference.get_value(),
			};
			load.set(match link.call(call).await {
				Ok(Reply::Children(children)) => Load::Ready(named(children)),
				Ok(_) => Load::Failed(t!("unexpected reply").into()),
				Err(e) => Load::Failed(e.message),
			});
		});
	};
	let toggle = move || {
		if !node.expandable {
			return;
		}
		let now = !expanded.get_untracked();
		expanded.set(now);
		if now && matches!(load.get_untracked(), Load::Idle | Load::Failed(_)) {
			fetch();
		}
	};
	if start_open {
		toggle();
	}
	let refresh = expect_context::<ExplorerRefresh>().0;
	let docs = use_documents();
	let is_root = node.reference.kind == ObjectKind::Server;
	let folder_kind = node.reference.kind;
	Effect::new(move |seen: Option<u32>| {
		let now = refresh.get();
		if seen.is_none_or(|s| s == now) || docs.current.get_untracked() != Some(connection) {
			return now;
		}
		let target = selection.with_untracked(|s| match s {
			Some((c, n)) if *c == connection && n.expandable => reference.with_value(|r| *r == n.reference),
			_ => is_root,
		});
		if target && node.expandable {
			if expanded.get_untracked() {
				fetch();
			} else {
				load.set(Load::Idle);
			}
		}
		now
	});
	if let Some(reload) = use_context::<ExplorerReload>() {
		Effect::new(move |seen: Option<bool>| {
			let asked = reload
				.0
				.with(|r| r.is_some_and(|(c, k, _)| c == connection && k == folder_kind));
			if seen.is_some() && asked && expanded.get_untracked() {
				fetch();
			}
			true
		});
	}
	// A filter set from the menu opens the folder.
	Effect::new(move |_| {
		if filter.get().is_some() && !expanded.get_untracked() {
			expanded.set(true);
			if matches!(load.get_untracked(), Load::Idle | Load::Failed(_)) {
				fetch();
			}
		}
	});
	let keydown = move |ev: leptos::ev::KeyboardEvent| match toward(&ev.key()) {
		"ArrowRight" if selected_node.with_value(|n| n.expandable) && !expanded.get_untracked() => {
			ev.prevent_default();
			toggle();
		}
		"ArrowLeft" if expanded.get_untracked() => {
			ev.prevent_default();
			toggle();
		}
		"F5" => {
			ev.prevent_default();
			if expanded.get_untracked() {
				fetch();
			}
		}
		// Shift+F10 / the context-menu key: the menu opens under the row.
		"ContextMenu" | "F10" if ev.key() == "ContextMenu" || ev.shift_key() => {
			ev.prevent_default();
			let rect = ev
				.target()
				.and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
				.map(|e| e.get_bounding_client_rect());
			let (x, y) = rect.map_or((40.0, 40.0), |r| (start_edge(&r, 24.0), r.bottom()));
			let node = selected_node.get_value();
			selection.set(Some((connection, node.clone())));
			menu.set(Some(MenuRequest { x, y, connection, node }));
		}
		_ => {}
	};

	let state_class = match node.state {
		NodeState::Normal => "",
		NodeState::Disabled => " is-disabled",
		NodeState::Offline | NodeState::Restoring => " is-offline",
		NodeState::ReadOnly | NodeState::SingleUser => " is-limited",
	};
	let kind = node.reference.kind;
	let caret = move || match (node.expandable, expanded.get()) {
		(false, _) => "i i-chevron-right tree-caret leaf",
		(true, false) => "i i-chevron-right tree-caret",
		(true, true) => "i i-chevron-down tree-caret",
	};
	let glyph = move || match kind_icon(kind) {
		"folder" if expanded.get() => "i i-folder-open".to_owned(),
		name => format!("i i-{name}"),
	};
	let about = about(&node);
	let title = if about.is_empty() {
		node.label.clone()
	} else {
		format!("{} {about}", node.label)
	};
	let children = move || {
		if !expanded.get() {
			return ().into_any();
		}
		match load.get() {
			Load::Idle | Load::Loading => view! { <li class="tree-status">{t!("Loading…")}</li> }.into_any(),
			Load::Failed(message) => view! { <li class="tree-status tree-error">{message}</li> }.into_any(),
			Load::Ready(nodes) if nodes.is_empty() => view! { <li class="tree-status">{t!("(empty)")}</li> }.into_any(),
			Load::Ready(nodes) => {
				let text = filter.get().map(|f| f.trim().to_lowercase()).unwrap_or_default();
				let shown: Vec<ObjectNode> = nodes
					.into_iter()
					.filter(|n| text.is_empty() || n.label.to_lowercase().contains(&text))
					.collect();
				if shown.is_empty() {
					return view! { <li class="tree-status">{t!("(nothing matches the filter)")}</li> }.into_any();
				}
				shown
					.into_iter()
					.map(|child| view! { <TreeNode connection=connection node=child depth=depth + 1 /> }.into_any())
					.collect_view()
					.into_any()
			}
		}
	};

	let label = node.label.clone();
	let is_selected = move || {
		selection.with(|s| {
			s.as_ref()
				.is_some_and(|(c, n)| *c == connection && selected_node.with_value(|x| x.reference == n.reference))
		})
	};
	view! {
		<li
			role="treeitem"
			attr:aria-level=depth + 1
			aria-selected=move || is_selected().to_string()
			aria-expanded=move || node.expandable.then(|| expanded.get().to_string())
			hidden=move || names.hides(kind, expanded.get(), &label)
			style=("--depth", depth.to_string())
		>
			<button
				class=format!("tree-row{state_class}")
				class:is-selected=is_selected
				// One stop for Tab: the selected row, or the server before one is selected.
				tabindex=move || {
					let nothing = depth == 0 && selection.with(|s| s.as_ref().is_none_or(|(c, _)| *c != connection));
					if nothing || is_selected() { "0" } else { "-1" }
				}
				on:focus=move |_| {
					if !is_selected() {
						selection.set(Some((connection, selected_node.get_value())));
					}
				}
				title=title
				on:click=move |_| {
					selection.set(Some((connection, selected_node.get_value())));
					toggle();
				}
				draggable=if drag.is_some() { "true" } else { "false" }
				on:dragstart={
					let drag = drag.clone();
					move |ev: leptos::ev::DragEvent| {
						if let (Some(name), Some(data)) = (drag.as_ref(), ev.data_transfer()) {
							let _ = data.set_data("text/plain", name);
						}
					}
				}
				on:contextmenu=move |ev| {
					ev.prevent_default();
					let node = selected_node.get_value();
					selection.set(Some((connection, node.clone())));
					menu
						.set(
							Some(MenuRequest {
								x: f64::from(ev.client_x()),
								y: f64::from(ev.client_y()),
								connection,
								node,
							}),
						);
				}
				on:keydown=keydown
			>
				<i class=caret aria-hidden="true" />
				<i class=glyph aria-hidden="true" />
				<span class="tree-text">{node.label.clone()}</span>
				{move || filter.get().map(|_| view! { <span class="tree-detail">{t!("(filtered)")}</span> })}
				{(!about.is_empty()).then(|| view! { <span class="tree-detail">{about}</span> })}
				{(!badge.is_empty()).then(|| view! { <span class="env-badge">{badge}</span> })}
			</button>
			{move || {
				let key = filter_key.clone();
				filter
					.get()
					.map(|text| {
						let label = t!("Filter {0}", 0 = node.label);
						view! {
							<div class="tree-filter">
								<input
									type="search"
									aria-label=label
									placeholder=t!("Name contains…")
									use:takes_focus
									prop:value=text
									on:input=move |ev| {
										let value = event_target_value(&ev);
										let key = key.clone();
										filters
											.update(|f| {
												f.insert(key, value);
											});
									}
								/>
							</div>
						}
					})
			}}
			<ul role="group">{children}</ul>
		</li>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn node(kind: ObjectKind, schema: Option<&str>, name: Option<&str>, child: Option<&str>) -> ObjectNode {
		ObjectNode {
			reference: ObjectRef {
				kind,
				database: Some("Shop".into()),
				schema: schema.map(Into::into),
				name: name.map(Into::into),
				child: child.map(Into::into),
				object_id: None,
			},
			label: String::new(),
			detail: None,
			measure: None,
			expandable: false,
			state: NodeState::Normal,
		}
	}

	#[test]
	fn dragged_names_are_bracketed() {
		assert_eq!(
			drag_name(&node(ObjectKind::Table, Some("sales"), Some("Or]der"), None)).as_deref(),
			Some("[sales].[Or]]der]")
		);
		assert_eq!(
			drag_name(&node(ObjectKind::Column, Some("sales"), Some("Order"), Some("Id"))).as_deref(),
			Some("[Id]")
		);
		assert_eq!(
			drag_name(&node(ObjectKind::Database, None, None, None)).as_deref(),
			Some("[Shop]")
		);
		assert_eq!(drag_name(&node(ObjectKind::TablesFolder, None, None, None)), None);
	}
}
