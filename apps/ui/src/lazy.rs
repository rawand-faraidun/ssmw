//! Feature areas loaded on first use: each `#[lazy]` function goes into its own wasm chunk (split by
//! `cargo xtask ui`), fetched the first time it runs. Contexts still work — the chunks share the main
//! module's memory and reactive runtime.

use leptos::prelude::*;

use crate::documents::DocKind;
use crate::features::backup::dialog::BackupDialog;
use crate::features::backup::file_picker::PickMode;
use crate::features::backup::history::BackupHistoryView;
use crate::features::backup::restore::RestoreDialog;
use crate::features::backup::several::MultiBackupDialog;

/// Find Object.
#[lazy]
fn find_panel(connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::explorer::find_object::FindObject connection=connection /> }.into_any()
}

/// A lazily loaded Find Object page.
pub(crate) fn find_document(connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { find_panel(connection).await })
}

/// The server editor (New server / Edit): not on the first screen.
#[lazy]
fn server_editor_card(
	server: Option<ssmw_domain::connection::ServerRegistration>,
	groups: Vec<ssmw_domain::connection::ServerGroup>,
	place: crate::features::servers::EditorPlace,
) -> AnyView {
	view! { <crate::features::servers::ServerEditor existing=server groups=groups place=place /> }.into_any()
}

/// A lazily loaded server editor.
pub(crate) fn server_editor(
	server: Option<ssmw_domain::connection::ServerRegistration>,
	groups: Vec<ssmw_domain::connection::ServerGroup>,
	place: crate::features::servers::EditorPlace,
) -> impl IntoView {
	Suspend::new(async move { server_editor_card(server, groups, place).await })
}

/// The servers page's dialogs: export / import, and a password that isn't saved.
#[lazy]
fn home_dialog_panel(ask: crate::features::servers::HomeDialog) -> AnyView {
	crate::features::servers::dialog(ask)
}

/// A lazily loaded dialog of the servers page.
pub(crate) fn home_dialog(ask: crate::features::servers::HomeDialog) -> impl IntoView {
	Suspend::new(async move { home_dialog_panel(ask).await })
}

/// Another login for a saved server (the panel beside the servers).
#[lazy]
fn add_login_form(
	server: ssmw_domain::connection::ServerRegistration,
	on_done: Callback<Option<crate::features::servers::add_login::Added>>,
) -> AnyView {
	view! { <crate::features::servers::add_login::AddLogin server=server on_done=on_done /> }.into_any()
}

/// A lazily loaded form for another login.
pub(crate) fn add_login(
	server: ssmw_domain::connection::ServerRegistration,
	on_done: Callback<Option<crate::features::servers::add_login::Added>>,
) -> impl IntoView {
	Suspend::new(async move { add_login_form(server, on_done).await })
}

/// The restore document (a chunk of its own: the backup family together outgrew the chunk budget).
#[lazy]
fn restore_panel(doc: u32, connection: ssmw_protocol::ConnectionId, database: Option<String>) -> AnyView {
	view! { <RestoreDialog doc=doc connection=connection database=database /> }.into_any()
}

/// The backup documents.
#[lazy]
fn backup_panel(doc: u32, kind: DocKind) -> AnyView {
	match kind {
		DocKind::MultiBackup { connection } => view! { <MultiBackupDialog doc=doc connection=connection /> }.into_any(),
		DocKind::BackupHistory { connection, database } => {
			view! { <BackupHistoryView doc=doc connection=connection database=database /> }.into_any()
		}
		DocKind::Backup { connection, database } => {
			view! { <BackupDialog doc=doc connection=connection database=database /> }.into_any()
		}
		_ => ().into_any(),
	}
}

/// Activity Monitor.
#[lazy]
fn activity_panel(doc: u32, connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::monitoring::activity::ActivityMonitor doc=doc connection=connection /> }.into_any()
}

/// A lazily loaded Activity Monitor.
pub(crate) fn activity_document(doc: u32, connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { activity_panel(doc, connection).await })
}

/// Job Activity Monitor.
#[lazy]
fn jobs_panel(doc: u32, connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::admin::jobs::JobActivityMonitor doc=doc connection=connection /> }.into_any()
}

/// A lazily loaded Job Activity Monitor.
pub(crate) fn jobs_document(doc: u32, connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { jobs_panel(doc, connection).await })
}

/// Query Store.
#[lazy]
fn query_store_panel(connection: ssmw_protocol::ConnectionId, database: String) -> AnyView {
	view! { <crate::features::monitoring::query_store::QueryStoreView connection=connection database=database /> }
		.into_any()
}

/// A lazily loaded Query Store view.
pub(crate) fn query_store_document(connection: ssmw_protocol::ConnectionId, database: String) -> impl IntoView {
	Suspend::new(async move { query_store_panel(connection, database).await })
}

/// Database reports.
#[lazy]
fn reports_panel(connection: ssmw_protocol::ConnectionId, database: String) -> AnyView {
	view! { <crate::features::monitoring::reports::ReportsView connection=connection database=database /> }.into_any()
}

/// Lazily loaded database reports.
pub(crate) fn reports_document(connection: ssmw_protocol::ConnectionId, database: String) -> impl IntoView {
	Suspend::new(async move { reports_panel(connection, database).await })
}

/// A server's reports.
#[lazy]
fn server_reports_panel(connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::monitoring::server_reports::ServerReportsView connection=connection /> }.into_any()
}

/// Lazily loaded server reports.
pub(crate) fn server_reports_document(connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { server_reports_panel(connection).await })
}

/// Edit Top 200 Rows.
#[lazy]
fn edit_rows_panel(connection: ssmw_protocol::ConnectionId, names: (String, String, String)) -> AnyView {
	let (database, schema, table) = names;
	view! {
		<crate::features::query::edit_rows::EditRowsView
			connection=connection
			database=database
			schema=schema
			table=table
		/>
	}
	.into_any()
}

/// A lazily loaded row editor.
pub(crate) fn edit_rows_document(
	connection: ssmw_protocol::ConnectionId,
	database: String,
	schema: String,
	table: String,
) -> impl IntoView {
	Suspend::new(async move { edit_rows_panel(connection, (database, schema, table)).await })
}

/// Log File Viewer.
#[lazy]
fn log_panel(connection: ssmw_protocol::ConnectionId, log: (ssmw_domain::logs::LogKind, i32)) -> AnyView {
	view! { <crate::features::monitoring::log_viewer::LogViewer connection=connection kind=log.0 archive=log.1 /> }
		.into_any()
}

/// A lazily loaded Log File Viewer.
pub(crate) fn log_document(
	connection: ssmw_protocol::ConnectionId,
	kind: ssmw_domain::logs::LogKind,
	archive: i32,
) -> impl IntoView {
	Suspend::new(async move { log_panel(connection, (kind, archive)).await })
}

/// Server Configuration.
#[lazy]
fn server_config_panel(connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::admin::server_config::ServerConfig connection=connection /> }.into_any()
}

/// A lazily loaded Server Configuration.
pub(crate) fn server_config_document(connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { server_config_panel(connection).await })
}

/// New Database.
#[lazy]
fn new_database_panel(connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::admin::new_database::NewDatabaseView connection=connection /> }.into_any()
}

/// A lazily loaded New Database dialog.
pub(crate) fn new_database_document(connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { new_database_panel(connection).await })
}

/// New Login / Login Properties.
#[lazy]
fn login_panel(doc: u32, connection: ssmw_protocol::ConnectionId, name: Option<String>) -> AnyView {
	view! { <crate::features::admin::login::LoginView doc=doc connection=connection name=name /> }.into_any()
}

/// A lazily loaded Login dialog.
pub(crate) fn login_document(doc: u32, connection: ssmw_protocol::ConnectionId, name: Option<String>) -> impl IntoView {
	Suspend::new(async move { login_panel(doc, connection, name).await })
}

/// New User / User Properties.
#[lazy]
fn user_panel(doc: u32, connection: ssmw_protocol::ConnectionId, database: String, name: Option<String>) -> AnyView {
	view! { <crate::features::admin::user::UserView doc=doc connection=connection database=database name=name /> }
		.into_any()
}

/// A lazily loaded User page.
pub(crate) fn user_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: String,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { user_panel(doc, connection, database, name).await })
}

/// New Role / Role Properties (server or database).
#[lazy]
fn role_panel(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: Option<String>,
	name: Option<String>,
) -> AnyView {
	view! { <crate::features::admin::role::RoleView doc=doc connection=connection database=database name=name /> }
		.into_any()
}

/// A lazily loaded Role page.
pub(crate) fn role_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: Option<String>,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { role_panel(doc, connection, database, name).await })
}

/// A principal's permissions, or the permissions on something.
#[lazy]
fn permissions_panel(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: Option<String>,
	subject: ssmw_domain::permissions::Subject,
) -> AnyView {
	view! {
		<crate::features::admin::permissions::PermissionsView
			doc=doc
			connection=connection
			database=database
			subject=subject
		/>
	}
	.into_any()
}

/// The table designer.
#[lazy]
fn table_design_panel(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: String,
	schema: String,
	name: Option<String>,
) -> AnyView {
	view! {
		<crate::features::design::table::TableDesigner
			doc=doc
			connection=connection
			database=database
			schema=schema
			name=name
		/>
	}
	.into_any()
}

/// A lazily loaded table designer.
pub(crate) fn table_design_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: String,
	schema: String,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { table_design_panel(doc, connection, database, schema, name).await })
}

/// Generate Scripts and its like.
#[lazy]
fn movement_panel(
	connection: ssmw_protocol::ConnectionId,
	database: String,
	tool: crate::features::movement::Tool,
) -> AnyView {
	crate::features::movement::page(connection, database, tool)
}

/// A lazily loaded page of these.
pub(crate) fn movement_document(
	connection: ssmw_protocol::ConnectionId,
	database: String,
	tool: crate::features::movement::Tool,
) -> impl IntoView {
	Suspend::new(async move { movement_panel(connection, database, tool).await })
}

/// Compare.
#[lazy]
fn compare_panel(connection: ssmw_protocol::ConnectionId, database: String) -> AnyView {
	view! { <crate::features::movement::compare::ComparePage connection=connection database=database /> }.into_any()
}

/// A lazily loaded Compare page.
pub(crate) fn compare_document(connection: ssmw_protocol::ConnectionId, database: String) -> impl IntoView {
	Suspend::new(async move { compare_panel(connection, database).await })
}

/// One script on several servers.
#[lazy]
fn many_servers_panel(doc: u32, chosen: Vec<ssmw_domain::RegistrationId>) -> AnyView {
	view! { <crate::features::query::many::ManyServers doc=doc chosen=chosen /> }.into_any()
}

/// A lazily loaded query window for several servers.
pub(crate) fn many_servers_document(doc: u32, chosen: Vec<ssmw_domain::RegistrationId>) -> impl IntoView {
	Suspend::new(async move { many_servers_panel(doc, chosen).await })
}

/// A lazily loaded permissions page.
pub(crate) fn permissions_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: Option<String>,
	subject: ssmw_domain::permissions::Subject,
) -> impl IntoView {
	Suspend::new(async move { permissions_panel(doc, connection, database, subject).await })
}

/// New Credential / Credential Properties.
#[lazy]
fn credential_panel(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: Option<String>,
	name: Option<String>,
) -> AnyView {
	view! {
		<crate::features::admin::credential::CredentialView doc=doc connection=connection database=database name=name />
	}
	.into_any()
}

/// A lazily loaded Credential page.
pub(crate) fn credential_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: Option<String>,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { credential_panel(doc, connection, database, name).await })
}

/// A database task.
#[lazy]
fn database_task_panel(
	connection: ssmw_protocol::ConnectionId,
	database: String,
	kind: ssmw_domain::database::TaskKind,
) -> AnyView {
	view! { <crate::features::admin::database_task::DatabaseTaskView connection=connection database=database kind=kind /> }.into_any()
}

/// A lazily loaded database task page.
pub(crate) fn database_task_document(
	connection: ssmw_protocol::ConnectionId,
	database: String,
	kind: ssmw_domain::database::TaskKind,
) -> impl IntoView {
	Suspend::new(async move { database_task_panel(connection, database, kind).await })
}

/// Attach Database.
#[lazy]
fn attach_panel(connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::admin::database_task::AttachView connection=connection /> }.into_any()
}

/// A lazily loaded Attach Database page.
pub(crate) fn attach_document(connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { attach_panel(connection).await })
}

/// Which SQL Server Agent page [`agent_panel`] draws.
pub(crate) enum AgentPage {
	Job {
		job_id: Option<String>,
		name: Option<String>,
	},
	Object {
		kind: ssmw_domain::objects::ObjectKind,
		name: Option<String>,
	},
}

/// New Job / Operator / Alert / Proxy and their Properties: one chunk, so what they share stays out of the main one.
#[lazy]
fn agent_panel(doc: u32, connection: ssmw_protocol::ConnectionId, page: AgentPage) -> AnyView {
	use ssmw_domain::objects::ObjectKind as K;
	match page {
		AgentPage::Job { job_id, name } => {
			view! { <crate::features::admin::job::JobView doc=doc connection=connection job_id=job_id name=name /> }
				.into_any()
		}
		AgentPage::Object { kind: K::Alert, name } => {
			view! { <crate::features::admin::alert::AlertView doc=doc connection=connection name=name /> }.into_any()
		}
		AgentPage::Object {
			kind: K::Operator,
			name,
		} => view! { <crate::features::admin::operator::OperatorView doc=doc connection=connection name=name /> }.into_any(),
		AgentPage::Object { name, .. } => {
			view! { <crate::features::admin::proxy::ProxyView doc=doc connection=connection name=name /> }.into_any()
		}
	}
}

/// A lazily loaded Job page.
pub(crate) fn job_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	job_id: Option<String>,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { agent_panel(doc, connection, AgentPage::Job { job_id, name }).await })
}

/// A lazily loaded Operator, Alert or Proxy page.
pub(crate) fn agent_object_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	kind: ssmw_domain::objects::ObjectKind,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { agent_panel(doc, connection, AgentPage::Object { kind, name }).await })
}

/// Which Extended Events page [`xe_panel`] draws.
pub(crate) enum XePage {
	/// New Session (`None`) or Session Properties.
	Session(Option<String>),
	/// A session's live data.
	Data(String),
}

/// The Extended Events pages (one chunk).
#[lazy]
fn xe_panel(doc: u32, connection: ssmw_protocol::ConnectionId, page: XePage) -> AnyView {
	match page {
		XePage::Session(name) => {
			view! { <crate::features::monitoring::xe_session::XeSessionView doc=doc connection=connection name=name /> }
				.into_any()
		}
		XePage::Data(name) => {
			view! { <crate::features::monitoring::xe_data::XeDataView doc=doc connection=connection name=name /> }.into_any()
		}
	}
}

/// A lazily loaded Extended Events page.
pub(crate) fn xe_document(doc: u32, connection: ssmw_protocol::ConnectionId, page: XePage) -> impl IntoView {
	Suspend::new(async move { xe_panel(doc, connection, page).await })
}

/// Which server administration page [`admin_panel`] draws.
pub(crate) enum AdminPage {
	Mail,
	Governor,
}

/// Database Mail and Resource Governor (one chunk).
#[lazy]
fn admin_panel(doc: u32, connection: ssmw_protocol::ConnectionId, page: AdminPage) -> AnyView {
	match page {
		AdminPage::Mail => view! { <crate::features::admin::mail::MailView doc=doc connection=connection /> }.into_any(),
		AdminPage::Governor => {
			view! { <crate::features::admin::governor::GovernorView doc=doc connection=connection /> }.into_any()
		}
	}
}

/// A lazily loaded server administration page.
pub(crate) fn admin_document(doc: u32, connection: ssmw_protocol::ConnectionId, page: AdminPage) -> impl IntoView {
	Suspend::new(async move { admin_panel(doc, connection, page).await })
}

/// New Linked Server / Linked Server Properties.
#[lazy]
fn linked_panel(doc: u32, connection: ssmw_protocol::ConnectionId, name: Option<String>) -> AnyView {
	view! { <crate::features::admin::linked::LinkedServerView doc=doc connection=connection name=name /> }.into_any()
}

/// A lazily loaded Linked Server page.
pub(crate) fn linked_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { linked_panel(doc, connection, name).await })
}

/// Server Properties.
#[lazy]
fn server_panel(connection: ssmw_protocol::ConnectionId) -> AnyView {
	view! { <crate::features::admin::server::ServerPropertiesView connection=connection /> }.into_any()
}

/// A lazily loaded Server Properties page.
pub(crate) fn server_document(connection: ssmw_protocol::ConnectionId) -> impl IntoView {
	Suspend::new(async move { server_panel(connection).await })
}

#[lazy]
fn file_picker_panel(
	connection: ssmw_protocol::ConnectionId,
	start: String,
	mode: PickMode,
	on_pick: Callback<String>,
	on_cancel: Callback<()>,
) -> AnyView {
	view! {
		<crate::features::backup::file_picker::FilePickerDialog
			connection=connection
			start=start
			mode=mode
			on_pick=on_pick
			on_cancel=on_cancel
		/>
	}
	.into_any()
}

/// The server file browser, loaded when a page first opens it.
#[component]
pub(crate) fn FilePicker(
	connection: ssmw_protocol::ConnectionId,
	#[prop(into)] start: String,
	mode: PickMode,
	on_pick: Callback<String>,
	on_cancel: Callback<()>,
) -> impl IntoView {
	Suspend::new(async move { file_picker_panel(connection, start, mode, on_pick, on_cancel).await })
}

/// Data Masking.
#[lazy]
fn masking_panel(connection: ssmw_protocol::ConnectionId, database: String) -> AnyView {
	view! { <crate::features::admin::masking::MaskingView connection=connection database=database /> }.into_any()
}

/// A lazily loaded Data Masking page.
pub(crate) fn masking_document(connection: ssmw_protocol::ConnectionId, database: String) -> impl IntoView {
	Suspend::new(async move { masking_panel(connection, database).await })
}

/// Row-Level Security.
#[lazy]
fn policy_panel(connection: ssmw_protocol::ConnectionId, database: String) -> AnyView {
	view! { <crate::features::admin::policy::PolicyView connection=connection database=database /> }.into_any()
}

/// A lazily loaded Row-Level Security page.
pub(crate) fn policy_document(connection: ssmw_protocol::ConnectionId, database: String) -> impl IntoView {
	Suspend::new(async move { policy_panel(connection, database).await })
}

/// Database Properties.
#[lazy]
fn database_panel(connection: ssmw_protocol::ConnectionId, database: String) -> AnyView {
	view! { <crate::features::admin::database::DatabaseView connection=connection database=database /> }.into_any()
}

/// A lazily loaded Database Properties page.
pub(crate) fn database_document(connection: ssmw_protocol::ConnectionId, database: String) -> impl IntoView {
	Suspend::new(async move { database_panel(connection, database).await })
}

/// Database Encryption.
#[lazy]
fn encryption_panel(connection: ssmw_protocol::ConnectionId, database: String) -> AnyView {
	view! { <crate::features::admin::encryption::EncryptionView connection=connection database=database /> }.into_any()
}

/// A lazily loaded Database Encryption page.
pub(crate) fn encryption_document(connection: ssmw_protocol::ConnectionId, database: String) -> impl IntoView {
	Suspend::new(async move { encryption_panel(connection, database).await })
}

/// Certificate / Asymmetric Key / Symmetric Key Properties.
#[lazy]
fn key_panel(
	connection: ssmw_protocol::ConnectionId,
	database: String,
	kind: ssmw_domain::keys::KeyKind,
	name: String,
) -> AnyView {
	view! { <crate::features::admin::key::KeyView connection=connection database=database kind=kind name=name /> }
		.into_any()
}

/// A lazily loaded Key Properties page.
pub(crate) fn key_document(
	connection: ssmw_protocol::ConnectionId,
	database: String,
	kind: ssmw_domain::keys::KeyKind,
	name: String,
) -> impl IntoView {
	Suspend::new(async move { key_panel(connection, database, kind, name).await })
}

/// New Schema / Schema Properties.
#[lazy]
fn schema_panel(doc: u32, connection: ssmw_protocol::ConnectionId, database: String, name: Option<String>) -> AnyView {
	view! { <crate::features::admin::schema::SchemaView doc=doc connection=connection database=database name=name /> }
		.into_any()
}

/// A lazily loaded Schema page.
pub(crate) fn schema_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	database: String,
	name: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { schema_panel(doc, connection, database, name).await })
}

/// Move to another schema.
#[lazy]
fn move_objects_panel(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	from: (String, String),
	object: Option<String>,
) -> AnyView {
	let (database, schema) = from;
	view! {
		<crate::features::admin::move_objects::MoveObjectsView
			doc=doc
			connection=connection
			database=database
			schema=schema
			object=object
		/>
	}
	.into_any()
}

/// A lazily loaded page that moves things of `from` (database and schema) to another schema.
pub(crate) fn move_objects_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	from: (String, String),
	object: Option<String>,
) -> impl IntoView {
	Suspend::new(async move { move_objects_panel(doc, connection, from, object).await })
}

/// Object Explorer Details (F7).
#[lazy]
fn details_panel(connection: ssmw_protocol::ConnectionId, node: ssmw_domain::objects::ObjectNode) -> AnyView {
	view! { <crate::features::explorer::details::DetailsView connection=connection node=node /> }.into_any()
}

/// A lazily loaded Object Explorer Details view.
pub(crate) fn details_document(
	connection: ssmw_protocol::ConnectionId,
	node: ssmw_domain::objects::ObjectNode,
) -> impl IntoView {
	Suspend::new(async move { details_panel(connection, node).await })
}

/// Query history.
#[lazy]
fn history_panel(doc: u32) -> AnyView {
	view! { <crate::features::query::history::HistoryView doc=doc /> }.into_any()
}

/// Saved scripts.
#[lazy]
fn scripts_panel(doc: u32) -> AnyView {
	view! { <crate::features::query::scripts::ScriptsView doc=doc /> }.into_any()
}

/// Save to Scripts… (query windows).
#[lazy]
fn save_script_panel(
	doc: u32,
	wiring: (
		RwSignal<bool>,
		Callback<(), String>,
		Callback<ssmw_domain::scripts::ScriptPath>,
	),
) -> AnyView {
	let (open, text, on_saved) = wiring;
	view! { <crate::features::query::scripts::SaveScriptDialog doc=doc open=open text=text on_saved=on_saved /> }
		.into_any()
}

/// A lazily loaded Save to Scripts… dialog.
pub(crate) fn save_script_dialog(
	doc: u32,
	open: RwSignal<bool>,
	text: Callback<(), String>,
	on_saved: Callback<ssmw_domain::scripts::ScriptPath>,
) -> impl IntoView {
	Suspend::new(async move { save_script_panel(doc, (open, text, on_saved)).await })
}

/// Template Browser.
#[lazy]
fn templates_panel(doc: u32) -> AnyView {
	view! { <crate::features::query::templates::TemplatesView doc=doc /> }.into_any()
}

/// A lazily loaded Template Browser.
pub(crate) fn templates_document(doc: u32) -> impl IntoView {
	Suspend::new(async move { templates_panel(doc).await })
}

/// Specify Values for Template Parameters (query windows).
#[lazy]
fn template_values_panel(text: String, wiring: (Callback<String>, Callback<()>)) -> AnyView {
	let (on_apply, on_cancel) = wiring;
	view! { <crate::features::query::templates::TemplateValuesDialog text=text on_apply=on_apply on_cancel=on_cancel /> }
		.into_any()
}

/// A lazily loaded Specify Values dialog.
pub(crate) fn template_values_dialog(
	text: String,
	on_apply: Callback<String>,
	on_cancel: Callback<()>,
) -> impl IntoView {
	Suspend::new(async move { template_values_panel(text, (on_apply, on_cancel)).await })
}

/// Lazily loaded saved scripts.
pub(crate) fn scripts_document(doc: u32) -> impl IntoView {
	Suspend::new(async move { scripts_panel(doc).await })
}

/// A lazily loaded query history.
pub(crate) fn history_document(doc: u32) -> impl IntoView {
	Suspend::new(async move { history_panel(doc).await })
}

/// The command palette.
#[lazy]
fn palette_panel(open: RwSignal<bool>, actions: crate::features::shell::command_palette::ShellActions) -> AnyView {
	view! { <crate::features::shell::command_palette::CommandPalette open=open actions=actions /> }.into_any()
}

/// A lazily loaded command palette.
pub(crate) fn palette(
	open: RwSignal<bool>,
	actions: crate::features::shell::command_palette::ShellActions,
) -> impl IntoView {
	Suspend::new(async move { palette_panel(open, actions).await })
}

/// Object Explorer's context menu.
#[lazy]
fn explorer_menu_panel(request: crate::features::explorer::menu::MenuRequest) -> AnyView {
	crate::features::explorer::menu::panel(request)
}

/// The lazily loaded context menu of Object Explorer.
pub(crate) fn explorer_menu(request: crate::features::explorer::menu::MenuRequest) -> impl IntoView {
	Suspend::new(async move { explorer_menu_panel(request).await })
}

/// The app's settings.
#[lazy]
fn settings_panel() -> AnyView {
	view! { <crate::features::settings::page::SettingsPage /> }.into_any()
}

/// The lazily loaded settings page.
pub(crate) fn settings_document() -> impl IntoView {
	Suspend::new(async move { settings_panel().await })
}

/// A query window: not on the first screen.
#[lazy]
fn query_panel(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	start: crate::features::query::window::Start,
) -> AnyView {
	view! { <crate::features::query::window::QueryWindow doc=doc connection=connection start=start /> }.into_any()
}

/// A lazily loaded query window.
pub(crate) fn query_document(
	doc: u32,
	connection: ssmw_protocol::ConnectionId,
	start: crate::features::query::window::Start,
) -> impl IntoView {
	Suspend::new(async move { query_panel(doc, connection, start).await })
}

/// A menu of the menu bar, built when it opens.
#[lazy]
fn menubar_panel(
	open: RwSignal<Option<crate::features::shell::menubar::Opened>>,
	actions: crate::features::shell::command_palette::ShellActions,
) -> AnyView {
	crate::features::shell::menubar::menu(open, actions)
}

/// The lazily loaded open menu of the menu bar.
pub(crate) fn menubar_menu(
	open: RwSignal<Option<crate::features::shell::menubar::Opened>>,
	actions: crate::features::shell::command_palette::ShellActions,
) -> impl IntoView {
	Suspend::new(async move { menubar_panel(open, actions).await })
}

/// The tabs of a server's windows. The first screen has none.
#[lazy]
fn window_tabs_bar(docs: crate::documents::Documents, new_query: Callback<()>, can_query: bool) -> AnyView {
	view! { <crate::features::shell::tabs::WindowTabs docs=docs new_query=new_query can_query=can_query /> }.into_any()
}

pub(crate) fn window_tabs(
	docs: crate::documents::Documents,
	new_query: Callback<()>,
	can_query: bool,
) -> impl IntoView {
	Suspend::new(async move { window_tabs_bar(docs, new_query, can_query).await })
}

/// The tabs of the open servers, once there are several.
#[lazy]
fn server_tabs_bar(docs: crate::documents::Documents, open: crate::workspace::OpenServers) -> AnyView {
	view! { <crate::features::shell::tabs::WorkspaceTabs docs=docs open=open /> }.into_any()
}

pub(crate) fn server_tabs(docs: crate::documents::Documents, open: crate::workspace::OpenServers) -> impl IntoView {
	Suspend::new(async move { server_tabs_bar(docs, open).await })
}

/// A command by its name, for the user's own keys.
#[lazy]
fn command_now(name: String, actions: crate::features::shell::command_palette::ShellActions) -> AnyView {
	crate::features::shell::menubar::run_command(&name, actions);
	().into_any()
}

/// Runs a command by its name.
pub(crate) fn command(name: String, actions: crate::features::shell::command_palette::ShellActions) -> impl IntoView {
	Suspend::new(async move { command_now(name, actions).await })
}

/// Settings › Keyboard.
#[lazy]
fn keys_panel(actions: crate::features::shell::command_palette::ShellActions) -> AnyView {
	view! { <crate::features::settings::keys::KeysPage actions=actions /> }.into_any()
}

/// The lazily loaded page of the keys and the user's own queries.
pub(crate) fn keys_page() -> impl IntoView {
	let actions = expect_context();
	Suspend::new(async move { keys_panel(actions).await })
}

/// The menu bar where the system shows it.
#[lazy]
fn system_menu_lists(actions: crate::features::shell::command_palette::ShellActions) -> AnyView {
	view! { <crate::features::shell::system_menu::SystemMenu actions=actions /> }.into_any()
}

/// The lazily loaded lists of the system's menu bar.
pub(crate) fn system_menu(actions: crate::features::shell::command_palette::ShellActions) -> impl IntoView {
	Suspend::new(async move { system_menu_lists(actions).await })
}

/// Reads files the user or the system chose.
#[lazy]
fn read_files_now(files: Box<crate::open_files::OpenFiles>, picked: Vec<crate::platform::Picked>) {
	crate::open_files::read(files, picked);
}

pub(crate) async fn read_files(files: Box<crate::open_files::OpenFiles>, picked: Vec<crate::platform::Picked>) {
	read_files_now(files, picked).await;
}

/// Files that wait for a server.
#[lazy]
fn waiting_files_note() -> AnyView {
	view! { <crate::features::servers::drafts::WaitingFiles /> }.into_any()
}

/// The lazily loaded note about them.
pub(crate) fn waiting_files() -> impl IntoView {
	Suspend::new(async move { waiting_files_note().await })
}

/// Scripts that were left open.
#[lazy]
fn left_open_list() -> AnyView {
	view! { <crate::features::servers::drafts::LeftOpen /> }.into_any()
}

/// The lazily loaded list of them.
pub(crate) fn left_open() -> impl IntoView {
	Suspend::new(async move { left_open_list().await })
}

/// Execution plan view (query windows).
#[lazy]
fn plan_panel(plans: Signal<Vec<ssmw_domain::plan::Plan>>, on_script: Callback<String>) -> AnyView {
	view! { <crate::features::query::plan::PlanView plans=plans on_script=on_script /> }.into_any()
}

/// Query Options (a query window's SET options).
#[lazy]
fn options_panel(
	initial: crate::features::query::options::WindowOptions,
	on_apply: Callback<crate::features::query::options::WindowOptions>,
	on_script: Callback<ssmw_domain::query::QueryOptions>,
	on_cancel: Callback<()>,
	on_default: Option<Callback<crate::features::query::options::WindowOptions>>,
) -> AnyView {
	view! {
		<crate::features::query::options::OptionsDialog
			initial=initial
			on_apply=on_apply
			on_script=on_script
			on_cancel=on_cancel
			on_default=on_default
		/>
	}
	.into_any()
}

/// A lazily loaded Query Options dialog.
pub(crate) fn options_dialog(
	initial: crate::features::query::options::WindowOptions,
	on_apply: Callback<crate::features::query::options::WindowOptions>,
	on_script: Callback<ssmw_domain::query::QueryOptions>,
	on_cancel: Callback<()>,
	on_default: Option<Callback<crate::features::query::options::WindowOptions>>,
) -> impl IntoView {
	Suspend::new(async move { options_panel(initial, on_apply, on_script, on_cancel, on_default).await })
}

/// A grid cell's full value (double-click), with the XML / JSON formatter.
#[lazy]
fn cell_viewer_panel(value: crate::features::query::cell_viewer::CellValue, on_close: Callback<()>) -> AnyView {
	view! { <crate::features::query::cell_viewer::CellViewer value=value on_close=on_close /> }.into_any()
}

/// A lazily loaded cell viewer.
pub(crate) fn cell_viewer(
	value: crate::features::query::cell_viewer::CellValue,
	on_close: Callback<()>,
) -> impl IntoView {
	Suspend::new(async move { cell_viewer_panel(value, on_close).await })
}

/// A result set or a report's table as an Excel workbook (`None` when too large for a zip); the writer loads on first
/// use.
#[lazy]
fn table_xlsx_file(grid: crate::features::query::results::Grid) -> Option<Vec<u8>> {
	crate::features::query::xlsx::workbook(&grid)
}

pub(crate) async fn table_xlsx(grid: crate::features::query::results::Grid) -> Option<Vec<u8>> {
	table_xlsx_file(grid).await
}

/// Client statistics: loaded when the tab is first shown.
#[lazy]
fn client_stats_panel(trials: RwSignal<Vec<crate::features::query::client_stats::Trial>>) -> AnyView {
	view! { <crate::features::query::client_stats::ClientStats trials=trials /> }.into_any()
}

/// A lazily loaded Client statistics view.
pub(crate) fn client_stats(trials: RwSignal<Vec<crate::features::query::client_stats::Trial>>) -> impl IntoView {
	Suspend::new(async move { client_stats_panel(trials).await })
}

/// Spatial results: loaded when the tab is first shown.
#[lazy]
fn spatial_panel(grids: RwSignal<Vec<crate::features::query::results::Grid>>) -> AnyView {
	view! { <crate::features::query::spatial_view::SpatialView grids=grids /> }.into_any()
}

/// A lazily loaded Spatial results view.
pub(crate) fn spatial_view(grids: RwSignal<Vec<crate::features::query::results::Grid>>) -> impl IntoView {
	Suspend::new(async move { spatial_panel(grids).await })
}

/// A lazily loaded execution plan view.
pub(crate) fn plan_view(plans: Signal<Vec<ssmw_domain::plan::Plan>>, on_script: Callback<String>) -> impl IntoView {
	Suspend::new(async move { plan_panel(plans, on_script).await })
}

/// The bar of a script that runs a step at a time (with the restore dialog that starts it).
#[lazy]
fn steps_panel(
	stepping: crate::features::query::steps::Stepping,
	ready: Signal<bool>,
	on_run: Callback<()>,
) -> AnyView {
	view! { <crate::features::query::steps::StepsBar stepping=stepping ready=ready on_run=on_run /> }.into_any()
}

/// A lazily loaded step bar.
pub(crate) fn steps_bar(
	stepping: crate::features::query::steps::Stepping,
	ready: Signal<bool>,
	on_run: Callback<()>,
) -> impl IntoView {
	Suspend::new(async move { steps_panel(stepping, ready, on_run).await })
}

/// A lazily loaded backup / restore document.
pub(crate) fn backup_document(doc: u32, kind: DocKind) -> impl IntoView {
	Suspend::new(async move {
		match kind {
			DocKind::Restore { connection, database } => restore_panel(doc, connection, database).await,
			kind => backup_panel(doc, kind).await,
		}
	})
}

/// A query result's changed cells as an Edit Top N Rows script (the script generator stays out of the first load).
#[lazy]
fn result_script(
	database: Option<String>,
	schema: String,
	table: String,
	info: ssmw_domain::edit::EditTable,
	edits: Vec<ssmw_domain::edit::RowEdit>,
) -> Result<String, String> {
	ssmw_scripting::edit::edit_script(database.as_deref(), &schema, &table, &info, &edits).map_err(|e| e.to_string())
}

/// See [`result_script`].
pub(crate) async fn result_edit_script(
	database: Option<String>,
	schema: String,
	table: String,
	info: ssmw_domain::edit::EditTable,
	edits: Vec<ssmw_domain::edit::RowEdit>,
) -> Result<String, String> {
	result_script(database, schema, table, info, edits).await
}
