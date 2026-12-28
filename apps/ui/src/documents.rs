//! Workspaces and their document tabs, like MySQL Workbench: the Connections home (saved servers, server editors) and
//! one workspace per open connection (its query windows, dialogs and reports). Every document belongs to one.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use leptos::prelude::*;
use ssmw_domain::objects::ObjectKind;
use ssmw_domain::permissions::Subject;
use ssmw_domain::scripts::ScriptPath;
use ssmw_protocol::ConnectionId;
use ssmw_ui_kit::{Confirm, Place, Question};

use crate::open_files::Opened;
use crate::platform::DiskFile;
use crate::window_handle::WindowHandle;

/// One part of a script that runs a step at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunStep {
	pub(crate) title: String,
	pub(crate) text: String,
}

/// What a document tab shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DocKind {
	Home,
	/// A query window on the server behind an Object Explorer connection.
	Query {
		connection: ConnectionId,
		server: String,
		database: Option<String>,
		/// Script to start with (e.g. from the query history); without one, what is in `file`.
		text: Option<String>,
		/// The script's file, or an execution plan.
		file: Option<Arc<Opened>>,
		/// Run the script as soon as the window is connected (Select Top N Rows).
		run: bool,
		/// Run it in these parts, asking before each one after the first (their texts together are `text`).
		steps: Vec<RunStep>,
		/// The Object Explorer folder reloaded once the first run ends (a page's Delete… ran it).
		reload: Option<ObjectKind>,
	},
	/// One script on several servers: these are ticked to begin with.
	ManyServers {
		chosen: Vec<ssmw_domain::RegistrationId>,
	},
	/// The user's query history.
	History,
	/// The user's saved scripts.
	Scripts,
	/// Template Browser.
	Templates,
	/// The user's settings for the app.
	Settings,
	/// Restore Database dialog (`database`: restore from its backup history; `None`: from backup files).
	Restore {
		connection: ConnectionId,
		database: Option<String>,
	},
	/// Back Up Database dialog.
	Backup {
		connection: ConnectionId,
		database: String,
	},
	/// Back Up Databases (several at once).
	MultiBackup {
		connection: ConnectionId,
	},
	/// Backup History (`database` preselected, or every database).
	BackupHistory {
		connection: ConnectionId,
		database: Option<String>,
	},
	/// Activity Monitor of a server.
	ActivityMonitor {
		connection: ConnectionId,
	},
	/// Job Activity Monitor (SQL Server Agent) of a server.
	JobActivity {
		connection: ConnectionId,
	},
	/// Query Store of a database.
	QueryStore {
		connection: ConnectionId,
		database: String,
	},
	/// Disk usage and index reports of a database.
	Reports {
		connection: ConnectionId,
		database: String,
	},
	/// A server's reports (the plan cache's top queries).
	ServerReports {
		connection: ConnectionId,
	},
	/// Edit Top 200 Rows of a table.
	EditRows {
		connection: ConnectionId,
		database: String,
		schema: String,
		table: String,
	},
	/// Log File Viewer (SQL Server or Agent log).
	LogViewer {
		connection: ConnectionId,
		kind: ssmw_domain::logs::LogKind,
		archive: i32,
	},
	/// Server Configuration (`sp_configure` options).
	ServerConfig {
		connection: ConnectionId,
	},
	/// New Database dialog.
	NewDatabase {
		connection: ConnectionId,
	},
	/// New Login (`name: None`) or Login Properties.
	Login {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// New User (`name: None`) or User Properties, in a database.
	DbUser {
		connection: ConnectionId,
		database: String,
		name: Option<String>,
	},
	/// New Role (`name: None`) or Role Properties: a server role (`database: None`) or a database's.
	Role {
		connection: ConnectionId,
		database: Option<String>,
		name: Option<String>,
	},
	/// New Schema (`name: None`) or Schema Properties, in a database.
	Schema {
		connection: ConnectionId,
		database: String,
		name: Option<String>,
	},
	/// Move to another schema: what `schema` holds, `object` ticked.
	MoveObjects {
		connection: ConnectionId,
		database: String,
		schema: String,
		object: Option<String>,
	},
	/// New Credential (`name: None`) or Credential Properties: a server credential (`database: None`) or a database
	/// scoped one.
	Credential {
		connection: ConnectionId,
		database: Option<String>,
		name: Option<String>,
	},
	/// A database task (Take Offline / Bring Online, Rename, Delete, Shrink, Detach).
	DatabaseTask {
		connection: ConnectionId,
		database: String,
		kind: ssmw_domain::database::TaskKind,
	},
	/// Attach Database.
	AttachDatabase {
		connection: ConnectionId,
	},
	/// New Job (both `None`) or Job Properties, by the job's id or name.
	Job {
		connection: ConnectionId,
		job_id: Option<String>,
		name: Option<String>,
	},
	/// A SQL Server Agent operator, alert or proxy (`kind`): New (`name: None`) or Properties.
	AgentObject {
		connection: ConnectionId,
		kind: ObjectKind,
		name: Option<String>,
	},
	/// New Session (`name: None`) or Session Properties of an Extended Events session.
	XeSession {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// An Extended Events session's live data.
	XeData {
		connection: ConnectionId,
		name: String,
	},
	/// Database Mail: its accounts, profiles, parameters, a test message and what it sent.
	DatabaseMail {
		connection: ConnectionId,
	},
	/// Resource Governor: its pools, workload groups and classifier.
	ResourceGovernor {
		connection: ConnectionId,
	},
	/// New Linked Server (`name: None`) or Linked Server Properties.
	LinkedServer {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// Server Properties.
	ServerProperties {
		connection: ConnectionId,
	},
	/// Data Masking of a database.
	Masking {
		connection: ConnectionId,
		database: String,
	},
	/// Row-Level Security of a database.
	Policies {
		connection: ConnectionId,
		database: String,
	},
	/// Database Properties.
	DatabaseProperties {
		connection: ConnectionId,
		database: String,
	},
	/// Database Encryption (read-only TDE status).
	Encryption {
		connection: ConnectionId,
		database: String,
	},
	/// Certificate / Asymmetric Key / Symmetric Key Properties (read-only), in a database.
	Key {
		connection: ConnectionId,
		database: String,
		kind: ssmw_domain::keys::KeyKind,
		name: String,
	},
	/// The table designer; `name` `None`: a new table.
	TableDesign {
		connection: ConnectionId,
		database: String,
		schema: String,
		name: Option<String>,
	},
	/// A page that takes structure or rows somewhere else.
	Movement {
		connection: ConnectionId,
		database: String,
		tool: crate::features::movement::Tool,
	},
	/// The permissions of a principal, or on a securable, in a database or (`None`) on the server.
	Permissions {
		connection: ConnectionId,
		database: Option<String>,
		subject: Subject,
	},
	/// Find Object on a server.
	FindObject {
		connection: ConnectionId,
	},
	/// Object Explorer Details (F7) for a node.
	Details {
		connection: ConnectionId,
		node: Box<ssmw_domain::objects::ObjectNode>,
	},
}

impl DocKind {
	/// The connection a document works on: the workspace it belongs to (`None`: the Connections home).
	pub(crate) const fn connection(&self) -> Option<ConnectionId> {
		match self {
			Self::Query { connection, .. }
			| Self::Restore { connection, .. }
			| Self::Backup { connection, .. }
			| Self::MultiBackup { connection }
			| Self::BackupHistory { connection, .. }
			| Self::ActivityMonitor { connection }
			| Self::JobActivity { connection }
			| Self::QueryStore { connection, .. }
			| Self::Reports { connection, .. }
			| Self::ServerReports { connection }
			| Self::EditRows { connection, .. }
			| Self::LogViewer { connection, .. }
			| Self::ServerConfig { connection }
			| Self::NewDatabase { connection }
			| Self::Login { connection, .. }
			| Self::DbUser { connection, .. }
			| Self::Role { connection, .. }
			| Self::Schema { connection, .. }
			| Self::MoveObjects { connection, .. }
			| Self::TableDesign { connection, .. }
			| Self::Movement { connection, .. }
			| Self::Permissions { connection, .. }
			| Self::Credential { connection, .. }
			| Self::Key { connection, .. }
			| Self::Encryption { connection, .. }
			| Self::DatabaseProperties { connection, .. }
			| Self::DatabaseTask { connection, .. }
			| Self::Masking { connection, .. }
			| Self::ServerProperties { connection }
			| Self::LinkedServer { connection, .. }
			| Self::AgentObject { connection, .. }
			| Self::XeSession { connection, .. }
			| Self::XeData { connection, .. }
			| Self::DatabaseMail { connection }
			| Self::ResourceGovernor { connection }
			| Self::Job { connection, .. }
			| Self::Policies { connection, .. }
			| Self::AttachDatabase { connection }
			| Self::Details { connection, .. }
			| Self::FindObject { connection } => Some(*connection),
			Self::Home | Self::ManyServers { .. } | Self::History | Self::Scripts | Self::Templates | Self::Settings => None,
		}
	}

	/// Pages that use the whole window: the side panes step aside for them.
	pub(crate) const fn full_page(&self) -> bool {
		matches!(
			self,
			Self::ActivityMonitor { .. } | Self::ServerConfig { .. } | Self::Settings
		)
	}

	/// The icon on its tab.
	pub(crate) const fn icon(&self) -> &'static str {
		match self {
			Self::Home => "server",
			Self::Query { .. } => "file-code",
			Self::History => "history",
			Self::Scripts => "file-stack",
			Self::Templates => "braces",
			Self::Settings => "settings",
			Self::Restore { .. } => "archive-restore",
			Self::Backup { .. } | Self::MultiBackup { .. } | Self::BackupHistory { .. } => "archive",
			Self::ActivityMonitor { .. } => "activity",
			Self::XeSession { .. } | Self::XeData { .. } => "zap",
			Self::JobActivity { .. } | Self::Job { .. } => "calendar-clock",
			Self::QueryStore { .. } | Self::ResourceGovernor { .. } => "gauge",
			Self::DatabaseMail { .. } => "message-square-text",
			Self::Reports { .. } | Self::ServerReports { .. } => "chart-column",
			Self::EditRows { .. } => "pencil-line",
			Self::LogViewer { .. } => "file-text",
			Self::ServerConfig { .. } => "sliders-horizontal",
			Self::NewDatabase { .. } | Self::DatabaseProperties { .. } => "database",
			Self::DatabaseTask { .. } => "wrench",
			Self::AttachDatabase { .. } => "plug",
			Self::Login { .. } | Self::DbUser { .. } => "user",
			Self::Role { .. } => "users",
			Self::Schema { .. } | Self::MoveObjects { .. } => "layers",
			Self::TableDesign { .. } => "table-2",
			Self::Movement { tool, .. } => tool.icon(),
			Self::Permissions { .. } => "shield-check",
			Self::Credential { .. } | Self::Key { .. } => "key-round",
			Self::Encryption { .. } => "lock-keyhole",
			Self::Masking { .. } => "eye",
			Self::ServerProperties { .. } | Self::ManyServers { .. } => "server-cog",
			Self::LinkedServer { .. } => "link",
			Self::AgentObject { kind, .. } => match kind {
				ObjectKind::Alert => "zap",
				ObjectKind::Operator => "user",
				_ => "key-round",
			},
			Self::Policies { .. } => "list-filter",
			Self::FindObject { .. } => "search",
			Self::Details { .. } => "list",
		}
	}
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Doc {
	pub(crate) id: u32,
	/// The workspace: a connection, or `None` for the Connections home.
	pub(crate) owner: Option<ConnectionId>,
	pub(crate) title: String,
	pub(crate) kind: DocKind,
	pub(crate) closable: bool,
	/// The tab that opened this one; closing returns there (like a browser).
	pub(crate) opener: Option<u32>,
}

/// The servers page and pinned tabs before the others; otherwise the order stays.
fn pinned_first(docs: &mut Vec<Doc>, pinned: &HashSet<u32>) {
	let (mut first, rest): (Vec<Doc>, Vec<Doc>) = std::mem::take(docs)
		.into_iter()
		.partition(|doc| doc.id == HOME || pinned.contains(&doc.id));
	first.extend(rest);
	*docs = first;
}

/// What is done with a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InHand {
	Dragged,
	Renamed,
}

/// The page's documents. One pointer, because it goes everywhere; made once for each sign-in and never given back.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Documents(&'static Parts);

impl std::ops::Deref for Documents {
	type Target = Parts;

	fn deref(&self) -> &Parts {
		self.0
	}
}

/// Open documents, the workspace in front and its active document, and a counter bumped whenever saved servers change.
#[derive(Debug)]
pub(crate) struct Parts {
	pub(crate) docs: RwSignal<Vec<Doc>>,
	/// The active document (0: none — a workspace with nothing open).
	pub(crate) active: RwSignal<u32>,
	/// The workspace in front: a connection, or `None` for the Connections home.
	pub(crate) current: RwSignal<Option<ConnectionId>>,
	/// The document each workspace had in front when it was left.
	remembered: StoredValue<Vec<(Option<ConnectionId>, u32)>>,
	pub(crate) catalog_version: RwSignal<u64>,
	/// Bumped by F5 outside an editor or tree: the active monitor or report refreshes.
	pub(crate) refresh: RwSignal<u32>,
	next: StoredValue<u32>,
	/// Query windows opened so far (numbers `SQLQuery1`, `SQLQuery2`, … like SSMS).
	queries: StoredValue<u32>,
	/// Open transactions per query document (closing asks first, like SSMS).
	pub(crate) open_transactions: RwSignal<HashMap<u32, u32>>,
	/// The saved script each query window holds (opened from, or saved to, Scripts).
	pub(crate) script_paths: RwSignal<HashMap<u32, ScriptPath>>,
	/// Query windows with changes that were not saved to a file or to Scripts.
	pub(crate) unsaved: RwSignal<HashSet<u32>>,
	/// Rows changed inside each query window's open transaction, as far as the window saw.
	pub(crate) held_rows: RwSignal<HashMap<u32, u64>>,
	/// The open query windows, for the menu bar and the command palette.
	pub(crate) windows: RwSignal<HashMap<u32, WindowHandle>>,
	/// The windows of the second group: beside the others, or below them.
	pub(crate) aside: RwSignal<HashSet<u32>>,
	/// The second group is below the first, not beside it.
	pub(crate) below: RwSignal<bool>,
	/// The window in front in the group that isn't used now; `None`: the workspace in front has one group.
	pub(crate) other: Memo<Option<u32>>,
	/// Tabs that stay at the start and are left out of *Close others*.
	pub(crate) pinned: RwSignal<HashSet<u32>>,
	/// A tab that is dragged or gets another name now.
	pub(crate) in_hand: RwSignal<Option<(InHand, u32)>>,
	confirm: Confirm,
}

/// The servers page.
pub(crate) const HOME: u32 = 1;

/// Adds what happens to values typed over in results, when there are any.
fn mention_unapplied(question: &mut Question, values: usize) {
	if values > 0 {
		if !question.detail.is_empty() {
			question.detail.push(' ');
		}
		question.detail.push_str(&unapplied_text(values));
	}
}

/// `2 changed values in the results were not applied and are lost.`
pub(crate) fn unapplied_text(values: usize) -> String {
	tn!(
		values,
		"{n} changed value in the results was not applied and is lost.",
		"{n} changed values in the results were not applied and are lost."
	)
}

impl Documents {
	pub(crate) fn new(confirm: Confirm) -> Self {
		let home = Doc {
			id: HOME,
			owner: None,
			title: t!("Servers").into(),
			kind: DocKind::Home,
			closable: false,
			opener: None,
		};
		let (docs, active, current) = (RwSignal::new(vec![home]), RwSignal::new(HOME), RwSignal::new(None));
		let aside = RwSignal::new(HashSet::new());
		// The window each group of a workspace had in front last.
		let fronts = RwSignal::new(HashMap::<(Option<ConnectionId>, bool), u32>::new());
		let other = Memo::new(move |_| {
			let (here, active) = (current.get(), active.get());
			aside.with(|aside: &HashSet<u32>| {
				let group = !aside.contains(&active);
				let last = fronts.with(|f: &HashMap<_, u32>| f.get(&(here, group)).copied());
				docs.with(|d: &Vec<Doc>| {
					let there = || {
						d.iter()
							.filter(|doc| doc.owner == here && aside.contains(&doc.id) == group)
							.map(|doc| doc.id)
					};
					last
						.filter(|id| there().any(|t| t == *id))
						.or_else(|| there().next_back())
				})
			})
		});
		Effect::new(move |_| {
			let id = active.get();
			if id != 0 {
				let key = (current.get(), aside.with(|a| a.contains(&id)));
				fronts.update(|f| {
					f.insert(key, id);
				});
			}
		});
		Self(Box::leak(Box::new(Parts {
			docs,
			active,
			current,
			aside,
			below: RwSignal::new(false),
			other,
			pinned: RwSignal::new(HashSet::new()),
			in_hand: RwSignal::new(None),
			remembered: StoredValue::new(Vec::new()),
			catalog_version: RwSignal::new(0),
			refresh: RwSignal::new(0),
			next: StoredValue::new(2),
			queries: StoredValue::new(0),
			open_transactions: RwSignal::new(HashMap::new()),
			script_paths: RwSignal::new(HashMap::new()),
			unsaved: RwSignal::new(HashSet::new()),
			held_rows: RwSignal::new(HashMap::new()),
			windows: RwSignal::new(HashMap::new()),
			confirm,
		})))
	}

	/// Retitles a tab (e.g. after opening a `.sql` file into it).
	pub(crate) fn rename(self, id: u32, title: String) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id) {
				doc.title = title;
			}
		});
	}

	/// The tab that is dragged now.
	pub(crate) fn dragged(self) -> Option<u32> {
		self
			.in_hand
			.get()
			.and_then(|(how, id)| (how == InHand::Dragged).then_some(id))
	}

	/// Whether a window is seen now: in front, or in front of the other group.
	pub(crate) fn shows(self, id: u32) -> bool {
		self.active.get() == id || self.other.get() == Some(id)
	}

	/// [`Self::shows`], for what asks from a timer.
	pub(crate) fn seen_now(self, id: u32) -> bool {
		self.active.get_untracked() == id || self.other.get_untracked() == Some(id)
	}

	/// Moves a window into the second group, beside the others or below them. The last one of a workspace stays.
	pub(crate) fn put_aside(self, id: u32, below: bool) {
		let owner = self.owner_of(id);
		let company = self
			.docs
			.with_untracked(|d| d.iter().filter(|doc| doc.owner == owner).count() > 1);
		if id == HOME || !company {
			return;
		}
		self.below.set(below);
		self.aside.update(|a| {
			a.insert(id);
		});
		self.one_group(owner);
		self.active.set(id);
	}

	/// Moves a window back to the first group.
	pub(crate) fn put_back(self, id: u32) {
		self.aside.update(|a| {
			a.remove(&id);
		});
		self.active.set(id);
	}

	/// A second group without a first one is the first one.
	fn one_group(self, owner: Option<ConnectionId>) {
		let ids: Vec<u32> = self
			.docs
			.with_untracked(|d| d.iter().filter(|doc| doc.owner == owner).map(|doc| doc.id).collect());
		if self.aside.with_untracked(|a| ids.iter().all(|id| a.contains(id))) {
			self.aside.update(|a| a.retain(|id| !ids.contains(id)));
		}
	}

	/// The server a window belongs to; `None`: the servers page.
	fn owner_of(self, id: u32) -> Option<ConnectionId> {
		self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.id == id).and_then(|doc| doc.owner))
	}

	/// Puts a tab before or after another one. Pinned tabs stay before the others.
	pub(crate) fn place(self, id: u32, other: u32, after: bool) {
		self.docs.update(|d| {
			let Some(from) = d.iter().position(|doc| doc.id == id) else {
				return;
			};
			let doc = d.remove(from);
			let at = d
				.iter()
				.position(|doc| doc.id == other)
				.map_or(d.len(), |at| at + usize::from(after));
			d.insert(at, doc);
			self
				.pinned
				.with_untracked(|p| d.sort_by_key(|doc| doc.id != HOME && !p.contains(&doc.id)));
		});
	}

	/// Pins a tab, or lets it go.
	pub(crate) fn toggle_pin(self, id: u32) {
		self.pinned.update(|p| {
			if !p.remove(&id) {
				p.insert(id);
			}
		});
		self.docs.update(|d| self.pinned.with_untracked(|p| pinned_first(d, p)));
	}

	/// Closes several windows of the workspace in front, those that would lose something after a question each.
	pub(crate) fn close_all(self, which: impl Fn(u32) -> bool) {
		let here = self.current.get_untracked();
		let pinned = self.pinned.get_untracked();
		let ids: Vec<u32> = self.docs.with_untracked(|d| {
			d.iter()
				.filter(|doc| doc.owner == here && doc.closable && !pinned.contains(&doc.id) && which(doc.id))
				.map(|doc| doc.id)
				.collect()
		});
		let (free, asking): (Vec<u32>, Vec<u32>) = ids.into_iter().partition(|id| !self.loses(*id));
		for id in free {
			self.close(id);
		}
		self.close_each(asking);
	}

	/// One question after the other; the first *Cancel* keeps the rest.
	fn close_each(self, mut ids: Vec<u32>) {
		let Some(id) = ids.pop() else {
			return;
		};
		self.active.set(id);
		// The question before has to be gone.
		self.ask_and_close(id, move || {
			set_timeout(move || self.close_each(ids), std::time::Duration::ZERO);
		});
	}

	/// F5: asks the document in front to refresh.
	pub(crate) fn request_refresh(self) {
		self.refresh.update(|n| *n += 1);
	}

	/// Brings a workspace to the front, with the document it last showed (else its first one).
	pub(crate) fn switch(self, owner: Option<ConnectionId>) {
		let current = self.current.get_untracked();
		if current == owner {
			return;
		}
		let active = self.active.get_untracked();
		self.remembered.update_value(|r| {
			r.retain(|(o, _)| *o != current);
			r.push((current, active));
		});
		let docs = self.docs.get_untracked();
		let exists = |id: u32| docs.iter().any(|d| d.id == id && d.owner == owner);
		let target = self
			.remembered
			.with_value(|r| r.iter().find(|(o, _)| *o == owner).map(|(_, id)| *id))
			.filter(|id| exists(*id))
			.or_else(|| docs.iter().find(|d| d.owner == owner).map(|d| d.id));
		self.current.set(owner);
		self.active.set(target.unwrap_or(0));
	}

	/// Brings the servers page to the front, whatever was open beside it.
	pub(crate) fn go_home(self) {
		self.switch(None);
		self.active.set(HOME);
	}

	fn push(self, title: String, kind: DocKind) {
		let id = self.next.get_value();
		self.next.set_value(id + 1);
		// Connection documents go to their connection's workspace; the rest to the home (server editors) or the one in
		// front (history).
		let owner = match kind {
			DocKind::History | DocKind::Scripts | DocKind::Templates | DocKind::Settings => self.current.get_untracked(),
			_ => kind.connection(),
		};
		let opener = (owner == self.current.get_untracked())
			.then(|| self.active.get_untracked())
			.filter(|a| *a != 0);
		self.switch(owner);
		// A new window opens in the group that is used.
		let here = self.active.get_untracked();
		if self.other.get_untracked().is_some() && self.aside.with_untracked(|a| a.contains(&here)) {
			self.aside.update(|a| {
				a.insert(id);
			});
		}
		self.docs.update(|d| {
			d.push(Doc {
				id,
				owner,
				title,
				kind,
				closable: true,
				opener,
			});
		});
		self.active.set(id);
	}

	/// Closes a server's workspace and its documents, then runs `then`. Asks first when that loses something: open
	/// transactions (rolled back), or scripts in its query windows. `place`: the server, shown in the question.
	pub(crate) fn close_workspace(self, connection: ConnectionId, place: Option<Place>, then: impl FnOnce() + 'static) {
		let owner = Some(connection);
		let ids: Vec<u32> = self
			.docs
			.with_untracked(|d| d.iter().filter(|doc| doc.owner == owner).map(|doc| doc.id).collect());
		let open: u32 = self
			.open_transactions
			.with_untracked(|m| ids.iter().filter_map(|id| m.get(id)).sum());
		let values = self.unapplied_in(&ids);
		let windows = self.docs.with_untracked(|d| {
			d.iter()
				.filter(|doc| doc.owner == owner && matches!(doc.kind, DocKind::Query { .. }))
				.count()
		});
		let question = if open > 0 {
			Some(
				Question::new(
					&tn!(
						open,
						"Disconnect? Windows on this connection have {n} open transaction. Disconnecting rolls it back.",
						"Disconnect? Windows on this connection have {n} open transactions. Disconnecting rolls them back."
					),
					t!("Disconnect"),
				)
				.danger(),
			)
		} else if windows > 0 {
			Some(Question::new(
				&tn!(
					windows,
					"Disconnect? Its {n} query window closes, and scripts in it that were not saved are lost.",
					"Disconnect? Its {n} query windows close, and scripts in them that were not saved are lost."
				),
				t!("Disconnect"),
			))
		} else {
			None
		};
		let close = move || {
			if self.current.get_untracked() == owner {
				self.switch(None);
			}
			self.open_transactions.update(|m| m.retain(|id, _| !ids.contains(id)));
			self.docs.update(|d| d.retain(|doc| doc.owner != owner));
			self.remembered.update_value(|r| r.retain(|(o, _)| *o != owner));
			then();
		};
		match question {
			Some(mut question) => {
				question.place = place;
				mention_unapplied(&mut question, values);
				self.confirm.ask(question, close);
			}
			None => close(),
		}
	}

	/// The connections are gone (the socket dropped): their documents move to the home, so nothing is lost.
	pub(crate) fn adopt_orphans(self) {
		self.docs.update(|d| {
			for doc in d.iter_mut() {
				doc.owner = None;
				doc.opener = None;
			}
		});
		self.remembered.update_value(Vec::clear);
		self.aside.update(HashSet::clear);
		if self.current.get_untracked().is_some() {
			self.current.set(None);
		}
	}

	/// Opens a new query window, optionally with a script in it.
	pub(crate) fn open_query(
		self,
		connection: ConnectionId,
		server: String,
		database: Option<String>,
		text: Option<String>,
	) {
		let n = self.queries.get_value() + 1;
		self.queries.set_value(n);
		// The workspace tab already names the server.
		let title = format!("SQLQuery{n}");
		self.push(
			title,
			DocKind::Query {
				connection,
				server,
				database,
				text,
				file: None,
				run: false,
				steps: Vec::new(),
				reload: None,
			},
		);
	}

	/// Opens a query window that runs its script on several servers.
	pub(crate) fn open_many_servers(self, chosen: Vec<ssmw_domain::RegistrationId>) {
		self.push(t!("Several Servers").to_owned(), DocKind::ManyServers { chosen });
	}

	/// Opens a query window with `text` and runs it once connected.
	pub(crate) fn open_query_and_run(
		self,
		connection: ConnectionId,
		server: String,
		database: Option<String>,
		text: String,
	) {
		self.open_query(connection, server, database, Some(text));
		self.run_active(Vec::new(), None);
	}

	/// Like [`Self::open_query_and_run`], then reloads an Object Explorer folder once the run ends.
	pub(crate) fn open_query_and_run_then(
		self,
		connection: ConnectionId,
		server: String,
		database: Option<String>,
		text: String,
		folder: ObjectKind,
	) {
		self.open_query(connection, server, database, Some(text));
		self.run_active(Vec::new(), Some(folder));
	}

	/// Opens a query window with a script and runs it a step at a time, asking before each step after the first.
	pub(crate) fn open_query_steps(
		self,
		connection: ConnectionId,
		server: String,
		database: Option<String>,
		steps: Vec<RunStep>,
	) {
		let text = steps.iter().map(|s| s.text.as_str()).collect();
		self.open_query(connection, server, database, Some(text));
		// Only a restore goes step by step.
		self.run_active(steps, Some(ObjectKind::DatabasesFolder));
	}

	/// The query window just opened runs its script once connected.
	fn run_active(self, parts: Vec<RunStep>, folder: Option<ObjectKind>) {
		let id = self.active.get_untracked();
		self.docs.update(|d| {
			if let Some(DocKind::Query { run, steps, reload, .. }) =
				d.iter_mut().find(|doc| doc.id == id).map(|doc| &mut doc.kind)
			{
				*run = true;
				*steps = parts;
				*reload = folder;
			}
		});
	}

	/// Opens the Restore Database dialog.
	pub(crate) fn open_restore(self, connection: ConnectionId, database: Option<String>) {
		let title = database
			.as_deref()
			.map_or_else(|| t!("Restore Database").to_owned(), |d| t!("Restore · {d}", d = d));
		self.push(title, DocKind::Restore { connection, database });
	}

	/// Opens the Back Up Database dialog.
	pub(crate) fn open_backup(self, connection: ConnectionId, database: String) {
		self.push(
			t!("Back Up · {database}", database = database),
			DocKind::Backup { connection, database },
		);
	}

	/// Opens the Back Up Databases tab.
	pub(crate) fn open_multi_backup(self, connection: ConnectionId) {
		self.push(t!("Back Up Databases").to_owned(), DocKind::MultiBackup { connection });
	}

	/// Opens the Backup History tab.
	pub(crate) fn open_backup_history(self, connection: ConnectionId, database: Option<String>) {
		let title = database.as_deref().map_or_else(
			|| t!("Backup History").to_owned(),
			|d| t!("Backup History · {d}", d = d),
		);
		self.push(title, DocKind::BackupHistory { connection, database });
	}

	/// Opens Activity Monitor for a server.
	pub(crate) fn open_activity_monitor(self, connection: ConnectionId, server: &str) {
		self.push(
			t!("Activity Monitor · {server}", server = server),
			DocKind::ActivityMonitor { connection },
		);
	}

	/// Opens the Job Activity Monitor for a server.
	pub(crate) fn open_job_activity(self, connection: ConnectionId, server: &str) {
		self.push(
			t!("Job Activity Monitor · {server}", server = server),
			DocKind::JobActivity { connection },
		);
	}

	/// Opens Query Store for a database.
	pub(crate) fn open_query_store(self, connection: ConnectionId, database: String) {
		self.push(
			t!("Query Store · {database}", database = database),
			DocKind::QueryStore { connection, database },
		);
	}

	/// Opens the reports of a database.
	pub(crate) fn open_reports(self, connection: ConnectionId, database: String) {
		self.push(
			t!("Reports · {database}", database = database),
			DocKind::Reports { connection, database },
		);
	}

	/// Opens a server's reports.
	pub(crate) fn open_server_reports(self, connection: ConnectionId, server: &str) {
		self.push(
			t!("Server reports · {server}", server = server),
			DocKind::ServerReports { connection },
		);
	}

	/// Opens Edit Top 200 Rows on a table.
	pub(crate) fn open_edit_rows(self, connection: ConnectionId, database: String, schema: String, table: String) {
		self.push(
			t!("Edit · {schema}.{table}", schema = schema, table = table),
			DocKind::EditRows {
				connection,
				database,
				schema,
				table,
			},
		);
	}

	/// Opens the Log File Viewer on a log.
	pub(crate) fn open_log(self, connection: ConnectionId, kind: ssmw_domain::logs::LogKind, archive: i32) {
		let title = match kind {
			ssmw_domain::logs::LogKind::SqlServer => t!("SQL Server Log"),
			ssmw_domain::logs::LogKind::Agent => t!("Agent Log"),
		};
		self.push(
			title.to_owned(),
			DocKind::LogViewer {
				connection,
				kind,
				archive,
			},
		);
	}

	/// Opens Server Configuration for a server.
	pub(crate) fn open_server_config(self, connection: ConnectionId, server: &str) {
		self.push(
			t!("Configuration · {server}", server = server),
			DocKind::ServerConfig { connection },
		);
	}

	/// Opens the New Database dialog.
	pub(crate) fn open_new_database(self, connection: ConnectionId) {
		self.push(t!("New Database").to_owned(), DocKind::NewDatabase { connection });
	}

	/// Opens New Login (`name: None`), or (focuses) a login's properties.
	pub(crate) fn open_login(self, connection: ConnectionId, name: Option<String>) {
		let kind = DocKind::Login { connection, name };
		let found = match &kind {
			DocKind::Login { name: Some(_), .. } => self
				.docs
				.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id)),
			_ => None,
		};
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		let title = match &kind {
			DocKind::Login { name: Some(n), .. } => t!("Login · {0}", 0 = n),
			_ => t!("New Login").to_owned(),
		};
		self.push(title, kind);
	}

	/// A Login tab now shows `name` (after Create or a rename): its title and what it is.
	pub(crate) fn show_login(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::Login { name: shown, .. } = &mut doc.kind
			{
				*shown = Some(name.to_owned());
				doc.title = t!("Login · {0}", 0 = name);
			}
		});
	}

	/// Opens New User (`name: None`) in `database`, or (focuses) a user's properties.
	pub(crate) fn open_user(self, connection: ConnectionId, database: String, name: Option<String>) {
		let title = match &name {
			Some(n) => t!("User · {0}.{1}", 0 = database.clone(), 1 = n.clone()),
			None => t!("New User · {0}", 0 = database.clone()),
		};
		let kind = DocKind::DbUser {
			connection,
			database,
			name,
		};
		let found = match &kind {
			DocKind::DbUser { name: Some(_), .. } => self
				.docs
				.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id)),
			_ => None,
		};
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// A User tab now shows `name` (after Create or a rename).
	pub(crate) fn show_user(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::DbUser {
					database, name: shown, ..
				} = &mut doc.kind
			{
				*shown = Some(name.to_owned());
				doc.title = t!("User · {0}.{1}", 0 = database.clone(), 1 = name);
			}
		});
	}

	/// Closes the properties tab of a user that is gone.
	pub(crate) fn close_user(self, connection: ConnectionId, database: &str, name: &str) {
		let kind = DocKind::DbUser {
			connection,
			database: database.to_owned(),
			name: Some(name.to_owned()),
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.close(id);
		}
	}

	/// A Role tab's title.
	fn role_title(database: Option<&str>, name: Option<&str>) -> String {
		match (database, name) {
			(None, Some(n)) => t!("Server Role · {0}", 0 = n),
			(None, None) => t!("New Server Role").to_owned(),
			(Some(d), Some(n)) => t!("Role · {0}.{1}", 0 = d, 1 = n),
			(Some(d), None) => t!("New Role · {0}", 0 = d),
		}
	}

	/// Opens New Role (`name: None`), or (focuses) a role's properties; `database: None` for a server role.
	pub(crate) fn open_role(self, connection: ConnectionId, database: Option<String>, name: Option<String>) {
		let title = Self::role_title(database.as_deref(), name.as_deref());
		let kind = DocKind::Role {
			connection,
			database,
			name,
		};
		let found = match &kind {
			DocKind::Role { name: Some(_), .. } => self
				.docs
				.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id)),
			_ => None,
		};
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// A Role tab now shows `name` (after Create or a rename).
	pub(crate) fn show_role(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::Role {
					database, name: shown, ..
				} = &mut doc.kind
			{
				*shown = Some(name.to_owned());
				doc.title = Self::role_title(database.as_deref(), Some(name));
			}
		});
	}

	/// Closes the properties tab of a role that is gone.
	pub(crate) fn close_role(self, connection: ConnectionId, database: Option<&str>, name: &str) {
		let kind = DocKind::Role {
			connection,
			database: database.map(ToOwned::to_owned),
			name: Some(name.to_owned()),
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.close(id);
		}
	}

	/// Opens (or focuses) a database task's page.
	pub(crate) fn open_database_task(
		self,
		connection: ConnectionId,
		database: String,
		kind: ssmw_domain::database::TaskKind,
	) {
		let title = crate::features::admin::database_task::task_title(kind, &database);
		let kind = DocKind::DatabaseTask {
			connection,
			database,
			kind,
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// Opens Attach Database.
	pub(crate) fn open_attach(self, connection: ConnectionId) {
		self.push(t!("Attach Database").to_owned(), DocKind::AttachDatabase { connection });
	}

	/// Opens New Job (both `None`), or (focuses) a job's properties.
	pub(crate) fn open_job(self, connection: ConnectionId, job_id: Option<String>, name: Option<String>) {
		let title = crate::features::admin::job::job_title(name.as_deref());
		let new = job_id.is_none() && name.is_none();
		let kind = DocKind::Job {
			connection,
			job_id,
			name,
		};
		// One tab a job: found by its id, else by its name (the tree knows names, the monitor ids too).
		let found = (!new)
			.then(|| {
				self.docs.with_untracked(|d| {
					d.iter()
						.find(|doc| match (&doc.kind, &kind) {
							(
								DocKind::Job {
									connection: c,
									job_id: i,
									name: n,
								},
								DocKind::Job {
									connection: wanted,
									job_id: id,
									name,
								},
							) => {
								c == wanted
									&& match (i, id) {
										(Some(i), Some(id)) => i.eq_ignore_ascii_case(id),
										_ => n.is_some() && n == name,
									}
							}
							_ => false,
						})
						.map(|doc| doc.id)
				})
			})
			.flatten();
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// Opens New Linked Server (`name: None`), or (focuses) a linked server's properties.
	pub(crate) fn open_linked_server(self, connection: ConnectionId, name: Option<String>) {
		let title = crate::features::admin::linked::linked_title(name.as_deref());
		let kind = DocKind::LinkedServer { connection, name };
		let found = match &kind {
			DocKind::LinkedServer { name: Some(_), .. } => self
				.docs
				.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id)),
			_ => None,
		};
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// A Job tab now shows the job read back (after it was created or renamed).
	pub(crate) fn show_job(self, id: u32, job_id: &str, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::Job {
					job_id: shown_id,
					name: shown,
					..
				} = &mut doc.kind
				&& (shown_id.as_deref() != Some(job_id) || shown.as_deref() != Some(name))
			{
				*shown_id = Some(job_id.to_owned());
				*shown = Some(name.to_owned());
				doc.title = crate::features::admin::job::job_title(Some(name));
			}
		});
	}

	/// The page's title for an Agent operator, alert or proxy.
	fn agent_title(kind: ObjectKind, name: Option<&str>) -> String {
		match kind {
			ObjectKind::Alert => crate::features::admin::alert::alert_title(name),
			ObjectKind::Operator => crate::features::admin::operator::operator_title(name),
			_ => crate::features::admin::proxy::proxy_title(name),
		}
	}

	/// Opens New Operator / Alert / Proxy (`name: None`), or (focuses) one's properties.
	pub(crate) fn open_agent_object(self, connection: ConnectionId, kind: ObjectKind, name: Option<String>) {
		let title = Self::agent_title(kind, name.as_deref());
		let kind = DocKind::AgentObject { connection, kind, name };
		let found = match &kind {
			DocKind::AgentObject { name: Some(_), .. } => self
				.docs
				.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id)),
			_ => None,
		};
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// An operator, alert or proxy tab now shows `name` (after it was created or renamed).
	pub(crate) fn show_agent_object(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::AgentObject { kind, name: shown, .. } = &mut doc.kind
				&& shown.as_deref() != Some(name)
			{
				*shown = Some(name.to_owned());
				doc.title = Self::agent_title(*kind, Some(name));
			}
		});
	}

	/// Opens New Session (`name: None`), or (focuses) an Extended Events session's properties.
	pub(crate) fn open_xe_session(self, connection: ConnectionId, name: Option<String>) {
		let title = crate::features::monitoring::xe_session::xe_title(name.as_deref());
		let kind = DocKind::XeSession { connection, name };
		self.open_or_focus(connection, title, kind);
	}

	/// Opens (or focuses) an Extended Events session's live data.
	pub(crate) fn open_xe_data(self, connection: ConnectionId, name: String) {
		let title = t!("Live data · {0}", 0 = name.clone());
		self.open_or_focus(connection, title, DocKind::XeData { connection, name });
	}

	/// Opens (or focuses) the Database Mail page.
	pub(crate) fn open_database_mail(self, connection: ConnectionId) {
		self.open_or_focus(
			connection,
			t!("Database Mail").to_owned(),
			DocKind::DatabaseMail { connection },
		);
	}

	/// Opens (or focuses) the Resource Governor page.
	pub(crate) fn open_resource_governor(self, connection: ConnectionId) {
		self.open_or_focus(
			connection,
			t!("Resource Governor").to_owned(),
			DocKind::ResourceGovernor { connection },
		);
	}

	/// Focuses the tab showing `kind` when there is one (not a new page), else opens it.
	fn open_or_focus(self, connection: ConnectionId, title: String, kind: DocKind) {
		let new = matches!(kind, DocKind::XeSession { name: None, .. });
		let found = (!new)
			.then(|| {
				self
					.docs
					.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id))
			})
			.flatten();
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// A session tab now shows `name` (after it was created).
	pub(crate) fn show_xe_session(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::XeSession { name: shown, .. } = &mut doc.kind
				&& shown.as_deref() != Some(name)
			{
				*shown = Some(name.to_owned());
				doc.title = crate::features::monitoring::xe_session::xe_title(Some(name));
			}
		});
	}

	/// A linked server tab now shows `name` (after it was added).
	pub(crate) fn show_linked_server(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::LinkedServer { name: shown, .. } = &mut doc.kind
			{
				*shown = Some(name.to_owned());
				doc.title = crate::features::admin::linked::linked_title(Some(name));
			}
		});
	}

	/// Opens (or focuses) Server Properties.
	pub(crate) fn open_server_properties(self, connection: ConnectionId, server: &str) {
		let kind = DocKind::ServerProperties { connection };
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(crate::features::admin::server::server_title(server), kind);
	}

	/// Opens (or focuses) a database's Data Masking (`policies: false`) or Row-Level Security page.
	pub(crate) fn open_data_security(self, connection: ConnectionId, database: String, policies: bool) {
		let (title, kind) = if policies {
			(
				crate::features::admin::policy::policy_title(&database),
				DocKind::Policies { connection, database },
			)
		} else {
			(
				crate::features::admin::masking::masking_title(&database),
				DocKind::Masking { connection, database },
			)
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// Opens (or focuses) a database's Properties page.
	pub(crate) fn open_database_properties(self, connection: ConnectionId, database: String) {
		let title = crate::features::admin::database::database_title(&database);
		let kind = DocKind::DatabaseProperties { connection, database };
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// Opens (or focuses) a database's Database Encryption page.
	pub(crate) fn open_encryption(self, connection: ConnectionId, database: String) {
		let title = crate::features::admin::encryption::encryption_title(&database);
		let kind = DocKind::Encryption { connection, database };
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// Opens (or focuses) a certificate's or key's properties.
	pub(crate) fn open_key(
		self,
		connection: ConnectionId,
		database: String,
		kind: ssmw_domain::keys::KeyKind,
		name: String,
	) {
		let title = crate::features::admin::key::key_title(kind, &database, &name);
		let kind = DocKind::Key {
			connection,
			database,
			kind,
			name,
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// A Credential tab's title.
	fn credential_title(database: Option<&str>, name: Option<&str>) -> String {
		match (database, name) {
			(None, Some(n)) => t!("Credential · {0}", 0 = n),
			(Some(d), Some(n)) => t!("Credential · {0}.{1}", 0 = d, 1 = n),
			(None, None) => t!("New Credential").to_owned(),
			(Some(d), None) => t!("New Credential · {0}", 0 = d),
		}
	}

	/// Opens New Credential (`name: None`), or (focuses) a credential's properties.
	pub(crate) fn open_credential(self, connection: ConnectionId, database: Option<String>, name: Option<String>) {
		let title = Self::credential_title(database.as_deref(), name.as_deref());
		let kind = DocKind::Credential {
			connection,
			database,
			name,
		};
		let found = match &kind {
			DocKind::Credential { name: Some(_), .. } => self
				.docs
				.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id)),
			_ => None,
		};
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// A Credential tab now shows `name` (after Create).
	pub(crate) fn show_credential(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::Credential {
					database, name: shown, ..
				} = &mut doc.kind
			{
				*shown = Some(name.to_owned());
				doc.title = Self::credential_title(database.as_deref(), Some(name));
			}
		});
	}

	/// Closes the properties tab of a credential that is gone.
	pub(crate) fn close_credential(self, connection: ConnectionId, database: Option<&str>, name: &str) {
		let kind = DocKind::Credential {
			connection,
			database: database.map(str::to_owned),
			name: Some(name.to_owned()),
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.close(id);
		}
	}

	/// A Schema tab's title.
	fn schema_title(database: &str, name: Option<&str>) -> String {
		match name {
			Some(n) => t!("Schema · {0}.{1}", 0 = database, 1 = n),
			None => t!("New Schema · {0}", 0 = database),
		}
	}

	/// Opens New Schema (`name: None`) in `database`, or (focuses) a schema's properties.
	pub(crate) fn open_schema(self, connection: ConnectionId, database: String, name: Option<String>) {
		let title = Self::schema_title(&database, name.as_deref());
		let kind = DocKind::Schema {
			connection,
			database,
			name,
		};
		let found = match &kind {
			DocKind::Schema { name: Some(_), .. } => self
				.docs
				.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id)),
			_ => None,
		};
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// Opens a page that moves things of `schema` to another one, with `object` ticked.
	pub(crate) fn open_move_objects(
		self,
		connection: ConnectionId,
		database: String,
		schema: String,
		object: Option<String>,
	) {
		let title = t!(
			"Move to another schema · {0}.{1}",
			0 = database.clone(),
			1 = schema.clone()
		);
		self.push(
			title,
			DocKind::MoveObjects {
				connection,
				database,
				schema,
				object,
			},
		);
	}

	/// A Schema tab now shows `name` (after Create).
	pub(crate) fn show_schema(self, id: u32, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::Schema {
					database, name: shown, ..
				} = &mut doc.kind
			{
				*shown = Some(name.to_owned());
				doc.title = Self::schema_title(database, Some(name));
			}
		});
	}

	/// Closes the properties tab of a schema that is gone.
	pub(crate) fn close_schema(self, connection: ConnectionId, database: &str, name: &str) {
		let kind = DocKind::Schema {
			connection,
			database: database.to_owned(),
			name: Some(name.to_owned()),
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.close(id);
		}
	}

	/// Opens Generate Scripts and its like.
	pub(crate) fn open_movement(self, connection: ConnectionId, database: String, tool: crate::features::movement::Tool) {
		self.push(
			tool.title(&database),
			DocKind::Movement {
				connection,
				database,
				tool,
			},
		);
	}

	fn table_design_title(schema: &str, name: Option<&str>) -> String {
		match name {
			Some(name) => t!("Design · {0}.{1}", 0 = schema, 1 = name),
			None => t!("New table").to_owned(),
		}
	}

	/// Opens the designer of a table (an existing one: at most once) or of a new one.
	pub(crate) fn open_table_design(
		self,
		connection: ConnectionId,
		database: String,
		schema: String,
		name: Option<String>,
	) {
		let title = Self::table_design_title(&schema, name.as_deref());
		let is_new = name.is_none();
		let kind = DocKind::TableDesign {
			connection,
			database,
			schema,
			name,
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| !is_new && doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// A designer now shows this table (after it was made, or got another name).
	pub(crate) fn show_table_design(self, id: u32, schema: &str, name: &str) {
		self.docs.update(|d| {
			if let Some(doc) = d.iter_mut().find(|doc| doc.id == id)
				&& let DocKind::TableDesign {
					schema: in_schema,
					name: shown,
					..
				} = &mut doc.kind
			{
				schema.clone_into(in_schema);
				*shown = Some(name.to_owned());
				doc.title = Self::table_design_title(schema, Some(name));
			}
		});
	}

	/// The title of a permissions page and its tab.
	pub(crate) fn permissions_title(database: Option<&str>, subject: &Subject) -> String {
		match (database, subject) {
			(Some(d), Subject::Grantee(g)) => t!("Securables · {0}.{1}", 0 = d, 1 = g),
			(None, Subject::Grantee(g)) => t!("Securables · {0}", 0 = g),
			(Some(d), Subject::Securable(s)) if s.kind.is_whole() => t!("Permissions · {0}", 0 = d),
			(None, Subject::Securable(s)) if s.kind.is_whole() => t!("Server permissions").to_owned(),
			(Some(d), Subject::Securable(s)) => t!("Permissions · {0}.{1}", 0 = d, 1 = s.display()),
			(None, Subject::Securable(s)) => t!("Permissions · {0}", 0 = s.display()),
		}
	}

	/// Opens (or focuses) the permissions of a principal or on a securable, in `database` (`None`: the server's).
	pub(crate) fn open_permissions(self, connection: ConnectionId, database: Option<String>, subject: Subject) {
		let title = Self::permissions_title(database.as_deref(), &subject);
		let kind = DocKind::Permissions {
			connection,
			database,
			subject,
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.switch(Some(connection));
			self.active.set(id);
			return;
		}
		self.push(title, kind);
	}

	/// Closes the properties tab of a login that is gone.
	pub(crate) fn close_login(self, connection: ConnectionId, name: &str) {
		let kind = DocKind::Login {
			connection,
			name: Some(name.to_owned()),
		};
		let found = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.kind == kind).map(|doc| doc.id));
		if let Some(id) = found {
			self.close(id);
		}
	}

	/// Opens (or focuses) Find Object for a server.
	pub(crate) fn open_find(self, connection: ConnectionId) {
		let found = self.docs.with_untracked(|d| {
			d.iter()
				.find(|doc| doc.kind == DocKind::FindObject { connection })
				.map(|doc| doc.id)
		});
		match found {
			Some(id) => {
				self.switch(Some(connection));
				self.active.set(id);
			}
			None => self.push(t!("Find Object").to_owned(), DocKind::FindObject { connection }),
		}
	}

	/// Opens Object Explorer Details on a node (F7).
	pub(crate) fn open_details(self, connection: ConnectionId, node: ssmw_domain::objects::ObjectNode) {
		let title = t!("Details · {0}", 0 = node.label);
		self.push(
			title,
			DocKind::Details {
				connection,
				node: Box::new(node),
			},
		);
	}

	/// Opens (or focuses) a page the workspace in front has once: scripts, templates, history, settings.
	fn open_once(self, title: &str, kind: DocKind) {
		let current = self.current.get_untracked();
		let found = self.docs.with_untracked(|d| {
			d.iter()
				.find(|doc| doc.kind == kind && doc.owner == current)
				.map(|doc| doc.id)
		});
		match found {
			Some(id) => self.active.set(id),
			None => self.push(title.to_owned(), kind),
		}
	}

	/// Opens (or focuses) the saved scripts.
	pub(crate) fn open_scripts(self) {
		self.open_once(t!("Scripts"), DocKind::Scripts);
	}

	/// Opens (or focuses) the Template Browser.
	pub(crate) fn open_templates(self) {
		self.open_once(t!("Template Browser"), DocKind::Templates);
	}

	/// Opens (or focuses) the query history.
	pub(crate) fn open_history(self) {
		self.open_once(t!("Query History"), DocKind::History);
	}

	/// Opens (or focuses) the app's settings.
	pub(crate) fn open_settings(self) {
		self.open_once(t!("Settings"), DocKind::Settings);
	}

	/// The query window in front, if that is what is in front.
	pub(crate) fn window(self) -> Option<WindowHandle> {
		let id = self.active.get();
		self.windows.with(|w| w.get(&id).copied())
	}

	/// How many values in these windows' results would be lost with them.
	fn unapplied_in(self, ids: &[u32]) -> usize {
		self.windows.with_untracked(|w| {
			ids
				.iter()
				.filter_map(|id| w.get(id))
				.map(|w| w.unapplied.get_untracked())
				.sum()
		})
	}

	/// Marks a query window's script as changed since it was last saved, or not.
	pub(crate) fn set_unsaved(self, id: u32, unsaved: bool) {
		if self.unsaved.with_untracked(|u| u.contains(&id)) != unsaved {
			self.unsaved.update(|u| {
				if unsaved {
					u.insert(id);
				} else {
					u.remove(&id);
				}
			});
		}
	}

	/// Opens a saved script in a new query window named after it; saving the window to Scripts replaces it.
	pub(crate) fn open_script(self, connection: ConnectionId, server: String, path: ScriptPath, text: String) {
		self.push(
			path.name().to_owned(),
			DocKind::Query {
				connection,
				server,
				database: None,
				text: Some(text),
				file: None,
				run: false,
				steps: Vec::new(),
				reload: None,
			},
		);
		let id = self.active.get_untracked();
		self.script_paths.update(|m| {
			m.insert(id, path);
		});
	}

	/// Opens a file in a query window of its own. `text`: the script as it was kept, when it isn't what the file says.
	pub(crate) fn open_file(self, connection: ConnectionId, server: String, text: Option<String>, file: Arc<Opened>) {
		self.push(
			file.name.clone(),
			DocKind::Query {
				connection,
				server,
				database: None,
				text,
				file: Some(file),
				run: false,
				steps: Vec::new(),
				reload: None,
			},
		);
	}

	/// The query window of a server that has this file open.
	pub(crate) fn window_of(self, connection: ConnectionId, place: &DiskFile) -> Option<u32> {
		let here = self.docs.with_untracked(|d| {
			let here = d.iter().filter(|d| d.owner == Some(connection));
			here.map(|d| d.id).collect::<Vec<_>>()
		});
		let has = |id: &u32| {
			let window = self.windows.with_untracked(|w| w.get(id).copied());
			window
				.and_then(|w| w.file.run(()))
				.is_some_and(|f| f.place.as_ref() == Some(place))
		};
		here.into_iter().find(has)
	}

	/// SSMS's Change Connection for a query window: its script moves to a new window (same title) on another open
	/// server and this one closes — after the user confirms rolling back its open transactions, if any.
	pub(crate) fn repoint(self, id: u32, connection: ConnectionId, server: String, text: String) {
		let open = self
			.open_transactions
			.with_untracked(|m| m.get(&id).copied().unwrap_or(0));
		let values = self.unapplied_in(&[id]);
		let title = self
			.docs
			.with_untracked(|d| d.iter().find(|doc| doc.id == id).map(|doc| doc.title.clone()))
			.unwrap_or_default();
		let move_it = move || {
			self.open_transactions.update(|m| {
				m.remove(&id);
			});
			let script = self.script_paths.with_untracked(|m| m.get(&id).cloned());
			let file = self
				.windows
				.with_untracked(|w| w.get(&id).map(|w| w.file.run(())))
				.flatten();
			self.close(id);
			self.push(
				title,
				DocKind::Query {
					connection,
					server,
					database: None,
					text: Some(text),
					file,
					run: false,
					steps: Vec::new(),
					reload: None,
				},
			);
			if let Some(path) = script {
				let moved = self.active.get_untracked();
				self.script_paths.update(|m| {
					m.insert(moved, path);
				});
			}
		};
		if open == 0 && values == 0 {
			move_it();
			return;
		}
		let mut question = if open > 0 {
			Question::new(
				&tn!(
					open,
					"Change this window's connection? It has {n} open transaction. Changing rolls it back.",
					"Change this window's connection? It has {n} open transactions. Changing rolls them back."
				),
				t!("Change connection"),
			)
		} else {
			Question::new(t!("Change this window's connection?"), t!("Change connection"))
		}
		.danger();
		mention_unapplied(&mut question, values);
		self.confirm.ask(question, move_it);
	}

	/// Closes a tab after the user confirms losing its open transactions, changed values and changes to its file, if any.
	pub(crate) fn request_close(self, id: u32) {
		self.ask_and_close(id, || ());
	}

	fn ask_and_close(self, id: u32, then: impl FnOnce() + 'static) {
		let open = self
			.open_transactions
			.with_untracked(|m| m.get(&id).copied().unwrap_or(0));
		let close = move || {
			self.open_transactions.update(|m| {
				m.remove(&id);
			});
			self.close(id);
			then();
		};
		let values = self.unapplied_in(&[id]);
		let file = self.unsaved_file(id);
		if open == 0 && values == 0 && file.is_none() {
			close();
			return;
		}
		let mut question = if let (0, 0, Some(file)) = (open, values, &file) {
			Question::new(
				&t!(
					"Close {name} without saving? Your changes since it was last saved are lost.",
					name = file.name
				),
				t!("Close window"),
			)
		} else if open > 0 {
			Question::new(
				&tn!(
					open,
					"Close this window? It has {n} open transaction. Closing rolls it back.",
					"Close this window? It has {n} open transactions. Closing rolls them back."
				),
				t!("Close window"),
			)
		} else {
			Question::new(t!("Close this window?"), t!("Close window"))
		}
		.danger();
		mention_unapplied(&mut question, values);
		if let (true, Some(file)) = (open > 0 || values > 0, file) {
			question.detail.push(' ');
			question
				.detail
				.push_str(&t!("Your changes to {name} are not saved.", name = file.name));
		}
		self.confirm.ask(question, close);
	}

	/// The file a window's changes aren't in yet. A script without a file was never meant to be kept; one with a file is
	/// expected to be in it.
	fn unsaved_file(self, id: u32) -> Option<Arc<Opened>> {
		self
			.windows
			.with_untracked(|w| w.get(&id).copied())
			.filter(|_| self.unsaved.with_untracked(|u| u.contains(&id)))
			.and_then(|w| w.file.run(()))
	}

	/// Whether closing this window needs a question.
	fn loses(self, id: u32) -> bool {
		let open = self
			.open_transactions
			.with_untracked(|m| m.get(&id).copied().unwrap_or(0));
		open > 0 || self.unapplied_in(&[id]) > 0 || self.unsaved_file(id).is_some()
	}

	/// Closes a tab; the one that opened it comes to the front, else a neighbor in the same workspace.
	pub(crate) fn close(self, id: u32) {
		self.script_paths.update(|m| {
			m.remove(&id);
		});
		self.set_unsaved(id, false);
		let mut next_active = None;
		let owner = self.owner_of(id);
		let aside = self.aside.get_untracked();
		self.docs.update(|d| {
			if let Some(i) = d.iter().position(|doc| doc.id == id && doc.closable) {
				let closed = d.remove(i);
				// One of its own group, while there is one.
				let group = aside.contains(&id);
				let alone = !d
					.iter()
					.any(|doc| doc.owner == closed.owner && aside.contains(&doc.id) == group);
				let same = |doc: &&Doc| doc.owner == closed.owner && (alone || aside.contains(&doc.id) == group);
				next_active = Some(
					closed
						.opener
						.filter(|o| d.iter().filter(same).any(|doc| doc.id == *o))
						.or_else(|| d[..i].iter().rev().find(same).map(|doc| doc.id))
						.or_else(|| d.iter().find(same).map(|doc| doc.id))
						.unwrap_or(0),
				);
			}
		});
		if self.active.get_untracked() == id
			&& let Some(a) = next_active
		{
			self.active.set(a);
		}
		for marks in [self.aside, self.pinned] {
			if marks.with_untracked(|m| m.contains(&id)) {
				marks.update(|m| {
					m.remove(&id);
				});
			}
		}
		self.one_group(owner);
	}

	/// Saved servers changed: views showing them reload.
	pub(crate) fn catalog_changed(self) {
		self.catalog_version.update(|v| *v += 1);
	}
}

pub(crate) fn use_documents() -> Documents {
	use_context::<Documents>().expect("documents provided by the shell")
}
