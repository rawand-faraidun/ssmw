//! The calls a browser can make, grouped by bounded context. Each group is its own enum, so adding a call to one
//! context cannot disturb another, and the server dispatches each group in one place.

use serde::{Deserialize, Serialize};
use ssmw_domain::connection::{ConnectionOptions, LoginProfile, ServerGroup, ServerRegistration};
use ssmw_domain::objects::ObjectRef;
use ssmw_domain::query::ExecBatch;
use ssmw_domain::{GroupId, LoginProfileId, RegistrationId, Secret, ServerAddress};

use crate::{Call, ConnectionId, QueryId};

/// Saved servers and folders, and the connections opened to them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CatalogCall {
	/// Connections Home: saved servers and folders → [`Reply::Home`](crate::Reply::Home).
	Home,
	/// Create (nil id) or update a server. `secrets` are `(login index, secret)` pairs to remember.
	SaveServer {
		server: ServerRegistration,
		secrets: Vec<(u32, Secret)>,
	},
	DeleteServer {
		id: RegistrationId,
	},
	/// Who else may use one of the user's servers, with the logins kept in it; `None`: nobody. Administrators only.
	ShareServer {
		id: RegistrationId,
		with: Option<ssmw_domain::connection::Audience>,
	},
	/// The order of the saved servers, chosen by hand. Those not in it come after them by last use; an empty list
	/// goes back to that for all.
	OrderServers {
		servers: Vec<RegistrationId>,
	},
	/// The order of folders beside each other.
	OrderGroups {
		groups: Vec<GroupId>,
	},
	/// Create (nil id) or update a folder.
	SaveGroup {
		group: ServerGroup,
	},
	DeleteGroup {
		id: GroupId,
	},
	/// Connect dialog "Test": opens and closes a connection → [`Reply::Tested`](crate::Reply::Tested) or
	/// [`Reply::TestFailed`](crate::Reply::TestFailed).
	TestConnection {
		address: ServerAddress,
		options: ConnectionOptions,
		login: LoginProfile,
		secret: Option<Secret>,
	},
	/// Sign in to Microsoft Entra, for a login that needs it (an error with
	/// [`SIGN_IN_NEEDED`](ssmw_domain::entra::SIGN_IN_NEEDED) said so) →
	/// [`Reply::EntraPrompt`](crate::Reply::EntraPrompt).
	EntraStart {
		address: ServerAddress,
		auth: ssmw_domain::connection::AuthMethod,
		/// With a code, also where the browser of this computer could be used.
		with_code: bool,
	},
	/// Until the user has signed in → [`Reply::Done`](crate::Reply::Done). Cancelled, the sign-in is over.
	EntraWait {
		id: u32,
	},
	/// Open a connection to a saved server → [`Reply::Connected`](crate::Reply::Connected).
	Connect {
		server: RegistrationId,
		login: Option<LoginProfileId>,
		secret: Option<Secret>,
	},
	Disconnect {
		connection: ConnectionId,
	},
	/// Whether saved servers answer → [`Reply::Reachability`](crate::Reply::Reachability).
	Reach {
		servers: Vec<RegistrationId>,
	},
	/// Download saved connections: plain JSON, or an encrypted bundle with passwords when a passphrase is given.
	Export {
		passphrase: Option<Secret>,
	},
	/// Import SSMW JSON, an SSMW bundle or an SSMS `.regsrvr` file → [`Reply::Imported`](crate::Reply::Imported).
	Import {
		bytes: Vec<u8>,
		passphrase: Option<Secret>,
	},
	/// The user's own settings → [`Reply::Settings`](crate::Reply::Settings).
	Settings,
	/// Replace the user's own settings → [`Reply::Settings`](crate::Reply::Settings) (as stored, numbers in range).
	SaveSettings {
		settings: ssmw_domain::settings::UserSettings,
	},
}

impl CatalogCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		matches!(
			self,
			Self::Home | Self::Reach { .. } | Self::Settings | Self::EntraWait { .. }
		)
	}
}

impl From<CatalogCall> for Call {
	fn from(call: CatalogCall) -> Self {
		Self::Catalog(call)
	}
}

/// Query windows, their history, and plan files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueryCall {
	/// Open a query window's own connection to the server behind `connection` → [`Reply::QueryOpened`](crate::Reply::QueryOpened).
	/// `quiet`: a page reads with it (the rows for a script, a comparison), so its scripts aren't in the history.
	Open {
		connection: ConnectionId,
		database: Option<String>,
		quiet: bool,
	},
	/// Run a script (batches split in the browser); streams [`ServerFrame::Event`](crate::ServerFrame::Event)s, then [`Reply::Executed`](crate::Reply::Executed).
	/// Rows beyond `max_rows` per result set are dropped. [`ClientFrame::Cancel`](crate::ClientFrame::Cancel) stops it.
	Execute {
		query: QueryId,
		batches: Vec<ExecBatch>,
		max_rows: u64,
	},
	Close {
		query: QueryId,
	},
	/// Switch a query window's database (`USE`) → [`Reply::DatabaseChanged`](crate::Reply::DatabaseChanged).
	UseDatabase {
		query: QueryId,
		database: String,
	},
	/// The user's query history, newest first → [`Reply::QueryHistory`](crate::Reply::QueryHistory).
	History {
		search: String,
		limit: u32,
	},
	ClearHistory,
	/// One history entry with its whole script (lists carry previews) → [`Reply::QueryHistoryEntry`](crate::Reply::QueryHistoryEntry).
	HistoryEntry {
		id: ssmw_domain::Id,
	},
	/// Apply a query window's `SET` options (options dialog) → [`Reply::Done`](crate::Reply::Done).
	SetOptions {
		query: QueryId,
		options: ssmw_domain::query::QueryOptions,
	},
	/// Read a `.sqlplan` file's XML → [`Reply::Plan`](crate::Reply::Plan).
	ParsePlan {
		xml: String,
	},
	/// Where a window stands after the page reconnected: whether its script is still running, its database and
	/// open transactions → [`Reply::QueryState`](crate::Reply::QueryState).
	State {
		query: QueryId,
	},
	/// Stop the script running in a window (one the page lost track of while it was disconnected; otherwise
	/// [`ClientFrame::Cancel`](crate::ClientFrame::Cancel) does it) → [`Reply::Done`](crate::Reply::Done).
	Stop {
		query: QueryId,
	},
	/// The user's saved scripts (no texts) → [`Reply::Scripts`](crate::Reply::Scripts).
	Scripts,
	/// One saved script with its text → [`Reply::Script`](crate::Reply::Script).
	OpenScript {
		id: ssmw_domain::Id,
	},
	/// Save a script at `path`; one already there is replaced only with `replace` → [`Reply::ScriptSaved`](crate::Reply::ScriptSaved).
	SaveScript {
		path: ssmw_domain::scripts::ScriptPath,
		text: String,
		replace: bool,
	},
	/// Move a saved script to another path → [`Reply::Done`](crate::Reply::Done).
	RenameScript {
		id: ssmw_domain::Id,
		path: ssmw_domain::scripts::ScriptPath,
	},
	/// → [`Reply::Done`](crate::Reply::Done).
	DeleteScript {
		id: ssmw_domain::Id,
	},
	/// The Template Browser's built-in templates → [`Reply::Templates`](crate::Reply::Templates).
	Templates,
	/// The user's snippets (scripts in their `Snippets` folder) → [`Reply::Snippets`](crate::Reply::Snippets).
	Snippets,
}

impl QueryCall {
	/// See [`Call::read_only`]. A running script is not one: it is stopped by its window, not abandoned.
	pub const fn read_only(&self) -> bool {
		matches!(
			self,
			Self::History { .. }
				| Self::HistoryEntry { .. }
				| Self::State { .. }
				| Self::Scripts
				| Self::OpenScript { .. }
				| Self::Templates
				| Self::Snippets
		)
	}
}

impl From<QueryCall> for Call {
	fn from(call: QueryCall) -> Self {
		Self::Query(call)
	}
}

/// Object Explorer: the tree, properties, definitions, completion metadata, rows to edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExplorerCall {
	/// Object Explorer: children of a node → [`Reply::Children`](crate::Reply::Children).
	Children { connection: ConnectionId, node: ObjectRef },
	/// Find object: names containing `text` in every database the login can open → [`Reply::Found`](crate::Reply::Found).
	Find { connection: ConnectionId, text: String },
	/// Properties pane → [`Reply::Properties`](crate::Reply::Properties).
	Properties { connection: ConnectionId, node: ObjectRef },
	/// SQL completion metadata of a database → [`Reply::Metadata`](crate::Reply::Metadata).
	Metadata { connection: ConnectionId, database: String },
	/// A table's columns, constraints and indexes (Script As) → [`Reply::TableDefinition`](crate::Reply::TableDefinition).
	TableDefinition { connection: ConnectionId, node: ObjectRef },
	/// What there is in a database, and what stands on what → [`Reply::Outline`](crate::Reply::Outline).
	Outline { connection: ConnectionId, database: String },
	/// Its tables with their columns and foreign keys → [`Reply::Diagram`](crate::Reply::Diagram).
	Diagram { connection: ConnectionId, database: String },
	/// The table designer: a table and everything beside it (`name` `None`: a new one) →
	/// [`Reply::TableForm`](crate::Reply::TableForm).
	TableForm {
		connection: ConnectionId,
		database: String,
		schema: String,
		name: Option<String>,
	},
	/// The stored T-SQL of a view, procedure, function or trigger → [`Reply::Definition`](crate::Reply::Definition).
	Definition { connection: ConnectionId, node: ObjectRef },
	/// A table's first rows, columns and key → [`Reply::EditRows`](crate::Reply::EditRows).
	EditRows {
		connection: ConnectionId,
		database: String,
		schema: String,
		table: String,
		top: u32,
	},
	/// Whether a database's completion metadata changed → [`Reply::MetadataVersion`](crate::Reply::MetadataVersion).
	MetadataVersion { connection: ConnectionId, database: String },
	/// Script As CREATE / DROP / DROP and CREATE of a login or database user, composed by the server →
	/// [`Reply::ObjectScript`](crate::Reply::ObjectScript).
	ScriptObject {
		connection: ConnectionId,
		node: ObjectRef,
		action: ssmw_domain::metadata::ScriptAction,
	},
	/// The one table a query result shows, described from the batch that produced it (nothing runs) →
	/// [`Reply::ResultSource`](crate::Reply::ResultSource).
	ResultSource {
		connection: ConnectionId,
		database: String,
		statement: String,
	},
}

impl ExplorerCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		true
	}
}

impl From<ExplorerCall> for Call {
	fn from(call: ExplorerCall) -> Self {
		Self::Explorer(call)
	}
}

/// Backup and restore: history, backup media, running operations, credentials and certificates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupCall {
	/// Backup history of a database from msdb → [`Reply::BackupSets`](crate::Reply::BackupSets).
	History { connection: ConnectionId, database: String },
	/// Damaged pages of a database → [`Reply::SuspectPages`](crate::Reply::SuspectPages).
	SuspectPages { connection: ConnectionId, database: String },
	/// Backups and restores running on the server now → [`Reply::BackupOperations`](crate::Reply::BackupOperations).
	Operations { connection: ConnectionId },
	/// Stop a running backup or restore (`started` from the list) → [`Reply::Stopped`](crate::Reply::Stopped).
	StopOperation {
		connection: ConnectionId,
		session_id: i32,
		started: String,
	},
	/// Server credentials for backups to URL → [`Reply::BackupCredentials`](crate::Reply::BackupCredentials).
	Credentials { connection: ConnectionId },
	/// Create or replace a credential for backups to URL → [`Reply::Done`](crate::Reply::Done).
	CreateCredential {
		connection: ConnectionId,
		credential: ssmw_domain::credential::NewCredential,
	},
	/// Back up a certificate with its private key → [`Reply::Done`](crate::Reply::Done).
	Certificate {
		connection: ConnectionId,
		backup: ssmw_domain::credential::CertificateBackup,
	},
	/// Certificates and keys in master that can encrypt backups → [`Reply::BackupEncryptors`](crate::Reply::BackupEncryptors).
	Encryptors { connection: ConnectionId },
	/// The last backups of every database → [`Reply::BackupReport`](crate::Reply::BackupReport).
	Report { connection: ConnectionId },
	/// Backup sets of the last `days` days, of one database or all → [`Reply::BackupRecords`](crate::Reply::BackupRecords).
	Records {
		connection: ConnectionId,
		database: Option<String>,
		days: u32,
	},
	/// Backup sets on media (`RESTORE HEADERONLY`) → [`Reply::BackupSets`](crate::Reply::BackupSets).
	Sets {
		connection: ConnectionId,
		files: Vec<String>,
		url: bool,
	},
	/// Files in a backup set (`RESTORE FILELISTONLY`) → [`Reply::BackupFiles`](crate::Reply::BackupFiles).
	Files {
		connection: ConnectionId,
		files: Vec<String>,
		url: bool,
		position: u32,
	},
	/// What each backup file says about its media set (`RESTORE LABELONLY`) →
	/// [`Reply::MediaLabels`](crate::Reply::MediaLabels).
	Labels {
		connection: ConnectionId,
		files: Vec<String>,
		url: bool,
	},
	/// Marked transactions of a database → [`Reply::LogMarks`](crate::Reply::LogMarks).
	Marks { connection: ConnectionId, database: String },
	/// The files of a database as it is now, for a backup of some of them →
	/// [`Reply::DatabaseFiles`](crate::Reply::DatabaseFiles).
	DatabaseFiles { connection: ConnectionId, database: String },
}

impl BackupCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		matches!(
			self,
			Self::History { .. }
				| Self::SuspectPages { .. }
				| Self::Operations { .. }
				| Self::Credentials { .. }
				| Self::Encryptors { .. }
				| Self::Report { .. }
				| Self::Records { .. }
				| Self::Sets { .. }
				| Self::Files { .. }
				| Self::Labels { .. }
				| Self::Marks { .. }
				| Self::DatabaseFiles { .. }
		)
	}
}

impl From<BackupCall> for Call {
	fn from(call: BackupCall) -> Self {
		Self::Backup(call)
	}
}

/// Activity Monitor, live plans, Query Store and the standard reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagnosticsCall {
	/// User sessions and what they run → [`Reply::Processes`](crate::Reply::Processes).
	Processes { connection: ConnectionId },
	/// Server-wide Activity Monitor counters → [`Reply::ServerStats`](crate::Reply::ServerStats).
	ServerStats {
		connection: ConnectionId,
		/// Also the recent expensive queries (a plan cache scan: only while that pane is open).
		expensive: bool,
	},
	/// A running request's plan with its counters so far → [`Reply::LivePlan`](crate::Reply::LivePlan).
	LivePlan { connection: ConnectionId, session_id: i32 },
	/// Kill a user session (`login_time` from the list) → [`Reply::Killed`](crate::Reply::Killed).
	KillSession {
		connection: ConnectionId,
		session_id: i32,
		login_time: String,
	},
	/// A Query Store report: the most expensive queries, the regressed ones, … →
	/// [`Reply::TopQueries`](crate::Reply::TopQueries).
	TopQueries {
		connection: ConnectionId,
		database: String,
		report: ssmw_domain::querystore::Report,
		metric: ssmw_domain::querystore::Metric,
		hours: u32,
	},
	/// A Query Store query's plans → [`Reply::QueryPlans`](crate::Reply::QueryPlans).
	QueryPlans {
		connection: ConnectionId,
		database: String,
		query_id: i64,
		/// The window of the statistics (as in `TopQueries`).
		hours: u32,
	},
	/// Force (or unforce) a Query Store plan → [`Reply::Done`](crate::Reply::Done).
	ForcePlan {
		connection: ConnectionId,
		database: String,
		query_id: i64,
		plan_id: i64,
		force: bool,
	},
	/// Disk Usage report → [`Reply::DiskUsage`](crate::Reply::DiskUsage).
	DiskUsage { connection: ConnectionId, database: String },
	/// Index usage and (optionally) fragmentation → [`Reply::IndexStats`](crate::Reply::IndexStats).
	IndexStats {
		connection: ConnectionId,
		database: String,
		fragmentation: bool,
	},
	/// The server's locks → [`Reply::Locks`](crate::Reply::Locks).
	Locks { connection: ConnectionId },
	/// The plan cache's top statements → [`Reply::CachedQueries`](crate::Reply::CachedQueries).
	CachedQueries {
		connection: ConnectionId,
		rank: ssmw_domain::reports::CacheRank,
	},
	/// A server-wide report (dashboard, memory, schema changes) → [`Reply::ServerReport`](crate::Reply::ServerReport).
	ServerReport {
		connection: ConnectionId,
		report: ssmw_domain::reports::ServerReport,
	},
	/// The Extended Events Session page (`name: None`: a new one) →
	/// [`Reply::XeSessionForm`](crate::Reply::XeSessionForm).
	XeSessionForm {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// Events a session's event files or ring buffer keep → [`Reply::XeEvents`](crate::Reply::XeEvents).
	XeRead {
		connection: ConnectionId,
		name: String,
		read: ssmw_domain::xevents::XeRead,
	},
	/// Start or stop a session → [`Reply::Done`](crate::Reply::Done).
	XeState {
		connection: ConnectionId,
		name: String,
		start: bool,
	},
}

impl DiagnosticsCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		matches!(
			self,
			Self::Processes { .. }
				| Self::ServerStats { .. }
				| Self::LivePlan { .. }
				| Self::TopQueries { .. }
				| Self::QueryPlans { .. }
				| Self::DiskUsage { .. }
				| Self::IndexStats { .. }
				| Self::Locks { .. }
				| Self::CachedQueries { .. }
				| Self::ServerReport { .. }
				| Self::XeSessionForm { .. }
				| Self::XeRead { .. }
		)
	}
}

impl From<DiagnosticsCall> for Call {
	fn from(call: DiagnosticsCall) -> Self {
		Self::Diagnostics(call)
	}
}

/// SQL Server Agent jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentCall {
	/// SQL Server Agent jobs → [`Reply::Jobs`](crate::Reply::Jobs).
	Jobs { connection: ConnectionId },
	/// A job's history → [`Reply::JobHistory`](crate::Reply::JobHistory).
	JobHistory { connection: ConnectionId, job_id: String },
	/// Start (at `step`, or the first), stop, enable or disable a job → [`Reply::Done`](crate::Reply::Done).
	ControlJob {
		connection: ConnectionId,
		job_id: String,
		action: ssmw_domain::agent::JobAction,
		step: Option<String>,
	},
	/// Whether SQL Server Agent runs → [`Reply::AgentRunning`](crate::Reply::AgentRunning).
	Status { connection: ConnectionId },
	/// The Job page: the job by its id, else by its name (both `None`: a new job) →
	/// [`Reply::JobForm`](crate::Reply::JobForm).
	JobForm {
		connection: ConnectionId,
		job_id: Option<String>,
		name: Option<String>,
	},
	/// A job's steps → [`Reply::JobSteps`](crate::Reply::JobSteps).
	JobSteps { connection: ConnectionId, job_id: String },
	/// The Operator page (`name: None`: a new one) → [`Reply::OperatorForm`](crate::Reply::OperatorForm).
	OperatorForm {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// The Alert page (`name: None`: a new one) → [`Reply::AlertForm`](crate::Reply::AlertForm).
	AlertForm {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// The Proxy page (`name: None`: a new one) → [`Reply::ProxyForm`](crate::Reply::ProxyForm).
	ProxyForm {
		connection: ConnectionId,
		name: Option<String>,
	},
}

impl AgentCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		matches!(
			self,
			Self::Jobs { .. }
				| Self::JobHistory { .. }
				| Self::Status { .. }
				| Self::JobForm { .. }
				| Self::JobSteps { .. }
				| Self::OperatorForm { .. }
				| Self::AlertForm { .. }
				| Self::ProxyForm { .. }
		)
	}
}

impl From<AgentCall> for Call {
	fn from(call: AgentCall) -> Self {
		Self::Agent(call)
	}
}

/// The server itself: configuration, logs, and its file system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerCall {
	/// Server configuration options → [`Reply::Configurations`](crate::Reply::Configurations).
	Configurations { connection: ConnectionId },
	/// The archives of the SQL Server or Agent log → [`Reply::LogArchives`](crate::Reply::LogArchives).
	LogArchives {
		connection: ConnectionId,
		kind: ssmw_domain::logs::LogKind,
	},
	/// One log's entries, newest first → [`Reply::LogPage`](crate::Reply::LogPage).
	ReadLog {
		connection: ConnectionId,
		kind: ssmw_domain::logs::LogKind,
		archive: i32,
		search: Option<String>,
		/// Only the last N days (a log can be gigabytes); `None`: the whole file.
		since_days: Option<u32>,
	},
	/// A folder on the SQL Server machine → [`Reply::ServerFolder`](crate::Reply::ServerFolder).
	ListFolder { connection: ConnectionId, path: String },
	/// Fixed drives and their free space → [`Reply::Drives`](crate::Reply::Drives).
	Drives { connection: ConnectionId },
	/// Default backup / data / log folders → [`Reply::ServerPaths`](crate::Reply::ServerPaths).
	Paths { connection: ConnectionId },
	/// Creates a folder (and its missing parents) on the SQL Server machine → [`Reply::Done`](crate::Reply::Done).
	CreateFolder { connection: ConnectionId, path: String },
	/// A database's state, options and files → [`Reply::DatabaseProperties`](crate::Reply::DatabaseProperties).
	/// Changes run as a script in a query window.
	DatabaseProperties { connection: ConnectionId, database: String },
	/// The Server Properties page → [`Reply::ServerProperties`](crate::Reply::ServerProperties).
	ServerProperties { connection: ConnectionId },
	/// The Linked Server page (`name: None`: a new one) → [`Reply::LinkedServerForm`](crate::Reply::LinkedServerForm).
	LinkedServerForm {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// Adds or changes a linked server → [`Reply::Done`](crate::Reply::Done); remote passwords travel as
	/// [`Secret`](ssmw_domain::Secret)s and never come back.
	SaveLinkedServer {
		connection: ConnectionId,
		change: Box<ssmw_domain::linked::LinkedServerChange>,
		seen: Option<Box<ssmw_domain::linked::LinkedServer>>,
	},
	/// `sp_testlinkedserver` → [`Reply::Done`](crate::Reply::Done), or the error saying why it can't be reached.
	TestLinkedServer { connection: ConnectionId, name: String },
	/// Drops a linked server → [`Reply::Done`](crate::Reply::Done).
	DropLinkedServer { connection: ConnectionId, name: String },
	/// The Database Mail page → [`Reply::MailForm`](crate::Reply::MailForm). Changes other than an account run as
	/// scripts in a query window.
	MailForm { connection: ConnectionId },
	/// The Resource Governor page → [`Reply::GovernorForm`](crate::Reply::GovernorForm). Changes run as a script in
	/// a query window.
	GovernorForm { connection: ConnectionId },
	/// Adds or changes a Database Mail account → [`Reply::Done`](crate::Reply::Done); its SMTP password travels as a
	/// [`Secret`](ssmw_domain::Secret) and never comes back.
	SaveMailAccount {
		connection: ConnectionId,
		change: Box<ssmw_domain::mail::MailAccountChange>,
		seen: Option<Box<ssmw_domain::mail::MailAccount>>,
	},
}

impl ServerCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		!matches!(
			self,
			Self::CreateFolder { .. }
				| Self::SaveLinkedServer { .. }
				| Self::TestLinkedServer { .. }
				| Self::DropLinkedServer { .. }
				| Self::SaveMailAccount { .. }
		)
	}
}

impl From<ServerCall> for Call {
	fn from(call: ServerCall) -> Self {
		Self::Server(call)
	}
}

/// SSMW's own accounts (administrators only; the server refuses everyone else), and everybody's own API tokens. Passwords travel as [`Secret`]s,
/// which never show in logs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountCall {
	/// Every account → [`Reply::Users`](crate::Reply::Users).
	Users,
	/// → [`Reply::User`](crate::Reply::User).
	CreateUser {
		username: String,
		display_name: String,
		role: ssmw_domain::identity::Role,
		password: Secret,
	},
	/// Display name, role, whether they can sign in → [`Reply::User`](crate::Reply::User).
	ChangeUser {
		id: ssmw_domain::UserId,
		display_name: String,
		role: ssmw_domain::identity::Role,
		disabled: bool,
	},
	/// → [`Reply::User`](crate::Reply::User).
	RenameUser { id: ssmw_domain::UserId, username: String },
	/// → [`Reply::Done`](crate::Reply::Done).
	DeleteUser { id: ssmw_domain::UserId },
	/// → [`Reply::Done`](crate::Reply::Done).
	ResetPassword { id: ssmw_domain::UserId, password: Secret },
	/// The audit trail, newest first: records older than `before` whose user, action or details contain `text` →
	/// [`Reply::Audit`](crate::Reply::Audit).
	Audit { before: Option<u64>, text: String },
	/// The user's own API tokens → [`Reply::ApiTokens`](crate::Reply::ApiTokens).
	Tokens,
	/// → [`Reply::TokenMade`](crate::Reply::TokenMade).
	CreateToken { name: String, days: u16, reads_only: bool },
	/// → [`Reply::Done`](crate::Reply::Done).
	DeleteToken { id: ssmw_domain::ApiTokenId },
}

impl AccountCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		matches!(self, Self::Users | Self::Audit { .. } | Self::Tokens)
	}
}

impl From<AccountCall> for Call {
	fn from(call: AccountCall) -> Self {
		Self::Account(call)
	}
}

/// Security: logins, database users, and server and database roles. Passwords travel inside [`LoginChange`](ssmw_domain::security::LoginChange) as
/// [`Secret`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::large_enum_variant,
	reason = "short-lived frames; boxing would add an allocation per message"
)]
pub enum SecurityCall {
	/// The Login dialog: the login `name` (`None`: a new one) and the lists it picks from →
	/// [`Reply::LoginForm`](crate::Reply::LoginForm).
	LoginForm {
		connection: ConnectionId,
		name: Option<String>,
	},
	/// Creates or changes a login → [`Reply::Done`](crate::Reply::Done). `seen`: the login as the page loaded it
	/// (`None` for a new one); refused when it has changed since.
	SaveLogin {
		connection: ConnectionId,
		change: ssmw_domain::security::LoginChange,
		seen: Option<ssmw_domain::security::LoginDetails>,
	},
	/// Drops a login (its database users stay) → [`Reply::Done`](crate::Reply::Done).
	DropLogin { connection: ConnectionId, name: String },
	/// The User page: the user `name` in `database` (`None`: a new one) and the lists it picks from →
	/// [`Reply::UserForm`](crate::Reply::UserForm).
	UserForm {
		connection: ConnectionId,
		database: String,
		name: Option<String>,
	},
	/// Creates or changes a database user → [`Reply::Done`](crate::Reply::Done). `seen`: the user as the page
	/// loaded it (`None` for a new one); refused when it has changed since.
	SaveUser {
		connection: ConnectionId,
		change: ssmw_domain::database_user::UserChange,
		seen: Option<ssmw_domain::metadata::UserDefinition>,
	},
	/// Drops a database user → [`Reply::Done`](crate::Reply::Done).
	DropUser {
		connection: ConnectionId,
		database: String,
		name: String,
	},
	/// The Role page: the role `name` (`None`: a new one) in `database` (`None`: a server role) →
	/// [`Reply::RoleForm`](crate::Reply::RoleForm).
	RoleForm {
		connection: ConnectionId,
		database: Option<String>,
		name: Option<String>,
	},
	/// Creates or changes a role → [`Reply::Done`](crate::Reply::Done); refused when it changed since `seen`.
	SaveRole {
		connection: ConnectionId,
		change: ssmw_domain::roles::RoleChange,
		seen: Option<ssmw_domain::roles::RoleDetails>,
	},
	/// Drops a role → [`Reply::Done`](crate::Reply::Done).
	DropRole {
		connection: ConnectionId,
		database: Option<String>,
		name: String,
	},
	/// The Schema page: the schema `name` (`None`: a new one) in `database` →
	/// [`Reply::SchemaForm`](crate::Reply::SchemaForm).
	SchemaForm {
		connection: ConnectionId,
		database: String,
		name: Option<String>,
	},
	/// Creates a schema or gives it another owner → [`Reply::Done`](crate::Reply::Done); refused when it changed
	/// since `seen`.
	SaveSchema {
		connection: ConnectionId,
		change: ssmw_domain::schemas::SchemaChange,
		seen: Option<ssmw_domain::metadata::SchemaDefinition>,
	},
	/// What the schema holds, and the schemas it can go to → [`Reply::SchemaContents`](crate::Reply::SchemaContents).
	SchemaContents {
		connection: ConnectionId,
		database: String,
		schema: String,
	},
	/// Moves things to another schema, all or none → [`Reply::Done`](crate::Reply::Done).
	MoveObjects {
		connection: ConnectionId,
		change: ssmw_domain::schemas::SchemaMove,
	},
	/// Drops a schema → [`Reply::Done`](crate::Reply::Done).
	DropSchema {
		connection: ConnectionId,
		database: String,
		name: String,
	},
	/// The permission pages: the explicit entries of a principal, or on a securable, in `database` (`None`: the
	/// server's) → [`Reply::PermissionsForm`](crate::Reply::PermissionsForm).
	PermissionsForm {
		connection: ConnectionId,
		database: Option<String>,
		subject: ssmw_domain::permissions::Subject,
	},
	/// Grants, denies and revokes → [`Reply::Done`](crate::Reply::Done); refused when an entry changed meanwhile.
	SavePermissions {
		connection: ConnectionId,
		change: ssmw_domain::permissions::PermissionsChange,
	},
	/// The Credential page (`name` `None`: a new one; `database`: a database scoped credential's) →
	/// [`Reply::CredentialForm`](crate::Reply::CredentialForm).
	CredentialForm {
		connection: ConnectionId,
		database: Option<String>,
		name: Option<String>,
	},
	/// Creates a credential or gives it a new identity / secret → [`Reply::Done`](crate::Reply::Done); refused when it
	/// changed since `seen`. The secret travels as a [`Secret`](ssmw_domain::Secret) and never comes back.
	SaveCredential {
		connection: ConnectionId,
		change: ssmw_domain::credential::CredentialChange,
		seen: Option<ssmw_domain::credential::CredentialDetails>,
	},
	/// Drops a credential → [`Reply::Done`](crate::Reply::Done).
	DropCredential {
		connection: ConnectionId,
		database: Option<String>,
		name: String,
	},
	/// What user (`database`) or login (`None`) `grantee` ends up with on `securable` →
	/// [`Reply::EffectivePermissions`](crate::Reply::EffectivePermissions).
	EffectivePermissions {
		connection: ConnectionId,
		database: Option<String>,
		grantee: String,
		securable: ssmw_domain::permissions::Securable,
	},
	/// The Data Masking page → [`Reply::MaskingForm`](crate::Reply::MaskingForm).
	MaskingForm { connection: ConnectionId, database: String },
	/// The Row-Level Security page → [`Reply::PolicyForm`](crate::Reply::PolicyForm).
	PolicyForm { connection: ConnectionId, database: String },
	/// A database's transparent data encryption state →
	/// [`Reply::DatabaseEncryption`](crate::Reply::DatabaseEncryption).
	DatabaseEncryption { connection: ConnectionId, database: String },
	/// A certificate's or key's properties → [`Reply::KeyProperties`](crate::Reply::KeyProperties).
	KeyProperties {
		connection: ConnectionId,
		database: String,
		kind: ssmw_domain::keys::KeyKind,
		name: String,
	},
}

impl SecurityCall {
	/// See [`Call::read_only`].
	pub const fn read_only(&self) -> bool {
		matches!(
			self,
			Self::LoginForm { .. }
				| Self::UserForm { .. }
				| Self::RoleForm { .. }
				| Self::SchemaForm { .. }
				| Self::SchemaContents { .. }
				| Self::PermissionsForm { .. }
				| Self::EffectivePermissions { .. }
				| Self::CredentialForm { .. }
				| Self::KeyProperties { .. }
				| Self::DatabaseEncryption { .. }
				| Self::MaskingForm { .. }
				| Self::PolicyForm { .. }
		)
	}
}

impl From<SecurityCall> for Call {
	fn from(call: SecurityCall) -> Self {
		Self::Security(call)
	}
}
