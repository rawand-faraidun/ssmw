//! A SQL Server that answers nothing: every port call fails with the same error. For tests that are about what
//! happens *before* a call reaches the server (permissions, validation).

use async_trait::async_trait;
use ssmw_domain::metadata::{DatabaseMetadata, ModuleDefinition};
use ssmw_domain::objects::{ObjectNode, ObjectRef};

use super::{
	AgentJobs, BackupCatalog, ObjectBrowser, ServerDiagnostics, ServerFiles, ServerManagement, ServerSecurity, SqlSession,
};
use crate::{Error, Result};

pub(crate) struct NoAnswers;

fn silence() -> Error {
	Error::Internal("this server answers nothing".into())
}

#[async_trait]
impl ObjectBrowser for NoAnswers {
	async fn list(&self, _session: &mut dyn SqlSession, _folder: &ObjectRef) -> Result<Vec<ObjectNode>> {
		Err(silence())
	}

	async fn properties(&self, _session: &mut dyn SqlSession, _node: &ObjectRef) -> Result<Vec<(String, String)>> {
		Err(silence())
	}

	async fn find(&self, _session: &mut dyn SqlSession, _text: &str, _cap: usize) -> Result<(Vec<ObjectNode>, bool)> {
		Err(silence())
	}

	async fn metadata(&self, _session: &mut dyn SqlSession, _database: &str) -> Result<DatabaseMetadata> {
		Err(silence())
	}

	async fn metadata_version(&self, _session: &mut dyn SqlSession, _database: &str) -> Result<String> {
		Err(silence())
	}

	async fn outline(&self, _: &mut dyn SqlSession, _: &str) -> Result<ssmw_domain::outline::Outline> {
		Err(silence())
	}

	async fn diagram(&self, _: &mut dyn SqlSession, _: &str) -> Result<ssmw_domain::diagram::Diagram> {
		Err(silence())
	}

	async fn table_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_schema: &str,
		_name: Option<&str>,
	) -> Result<ssmw_domain::design::TableForm> {
		Err(silence())
	}

	async fn table_definition(
		&self,
		_session: &mut dyn SqlSession,
		_node: &ObjectRef,
	) -> Result<Option<ssmw_domain::metadata::TableDefinition>> {
		Err(silence())
	}

	async fn definition(&self, _session: &mut dyn SqlSession, _node: &ObjectRef) -> Result<Option<ModuleDefinition>> {
		Err(silence())
	}

	async fn script_facts(
		&self,
		_session: &mut dyn SqlSession,
		_node: &ObjectRef,
	) -> Result<Option<ssmw_domain::metadata::ScriptFacts>> {
		Err(silence())
	}

	async fn edit_rows(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_schema: &str,
		_table: &str,
		_top: u32,
	) -> Result<ssmw_domain::edit::EditTable> {
		Err(silence())
	}

	async fn result_source(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_statement: &str,
	) -> Result<Option<ssmw_domain::edit::ResultSource>> {
		Err(silence())
	}
}

#[async_trait]
impl BackupCatalog for NoAnswers {
	async fn backup_history(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<Vec<ssmw_domain::backup::BackupSet>> {
		Err(silence())
	}

	async fn suspect_pages(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<Vec<ssmw_domain::backup::SuspectPage>> {
		Err(silence())
	}

	async fn database_files(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<ssmw_domain::backup::DatabaseFiles> {
		Err(silence())
	}

	async fn log_marks(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<Vec<ssmw_domain::backup::LogMark>> {
		Err(silence())
	}

	async fn media_labels(
		&self,
		_session: &mut dyn SqlSession,
		_files: &[String],
		_url: bool,
	) -> Result<Vec<ssmw_domain::backup::MediaLabel>> {
		Err(silence())
	}

	async fn backup_operations(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::backup::BackupActivity> {
		Err(silence())
	}

	async fn stop_backup_operation(
		&self,
		_session: &mut dyn SqlSession,
		_session_id: i32,
		_started: &str,
	) -> Result<ssmw_domain::backup::StopOutcome> {
		Err(silence())
	}

	async fn backup_credentials(
		&self,
		_session: &mut dyn SqlSession,
	) -> Result<Vec<ssmw_domain::credential::BackupCredential>> {
		Err(silence())
	}

	async fn create_credential(
		&self,
		_session: &mut dyn SqlSession,
		_credential: &ssmw_domain::credential::NewCredential,
	) -> Result<()> {
		Err(silence())
	}

	async fn backup_certificate(
		&self,
		_session: &mut dyn SqlSession,
		_backup: &ssmw_domain::credential::CertificateBackup,
	) -> Result<()> {
		Err(silence())
	}

	async fn backup_encryptors(
		&self,
		_session: &mut dyn SqlSession,
	) -> Result<Vec<ssmw_domain::backup::BackupEncryptor>> {
		Err(silence())
	}

	async fn backup_report(&self, _session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::backup::BackupHealth>> {
		Err(silence())
	}

	async fn backup_records(
		&self,
		_session: &mut dyn SqlSession,
		_database: Option<&str>,
		_days: u32,
	) -> Result<Vec<ssmw_domain::backup::BackupRecord>> {
		Err(silence())
	}

	async fn backup_sets(
		&self,
		_session: &mut dyn SqlSession,
		_files: &[String],
		_url: bool,
	) -> Result<Vec<ssmw_domain::backup::BackupSet>> {
		Err(silence())
	}

	async fn backup_files(
		&self,
		_session: &mut dyn SqlSession,
		_files: &[String],
		_url: bool,
		_position: u32,
	) -> Result<Vec<ssmw_domain::backup::BackupFile>> {
		Err(silence())
	}
}

#[async_trait]
impl ServerFiles for NoAnswers {
	async fn list_folder(&self, _session: &mut dyn SqlSession, _path: &str) -> Result<ssmw_domain::server::ServerFolder> {
		Err(silence())
	}

	async fn drives(&self, _session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::server::ServerDrive>> {
		Err(silence())
	}

	async fn create_folder(&self, _session: &mut dyn SqlSession, _path: &str) -> Result<()> {
		Err(silence())
	}

	async fn server_paths(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::server::ServerPaths> {
		Err(silence())
	}
}

#[async_trait]
impl ServerDiagnostics for NoAnswers {
	async fn processes(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::activity::Processes> {
		Err(silence())
	}

	async fn locks(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::activity::Locks> {
		Err(silence())
	}

	async fn server_stats(
		&self,
		_session: &mut dyn SqlSession,
		_expensive: bool,
	) -> Result<ssmw_domain::activity::ServerStats> {
		Err(silence())
	}

	async fn live_plan(
		&self,
		_session: &mut dyn SqlSession,
		_session_id: i32,
	) -> Result<Option<ssmw_domain::plan::Plan>> {
		Err(silence())
	}

	async fn kill_session(
		&self,
		_session: &mut dyn SqlSession,
		_session_id: i32,
		_login_time: &str,
	) -> Result<ssmw_domain::activity::KillOutcome> {
		Err(silence())
	}

	async fn top_queries(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_report: ssmw_domain::querystore::Report,
		_metric: ssmw_domain::querystore::Metric,
		_hours: u32,
	) -> Result<ssmw_domain::querystore::TopQueries> {
		Err(silence())
	}

	async fn query_plans(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_query_id: i64,
		_hours: u32,
	) -> Result<Vec<ssmw_domain::querystore::StoredPlan>> {
		Err(silence())
	}

	async fn force_plan(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_query_id: i64,
		_plan_id: i64,
		_force: bool,
	) -> Result<()> {
		Err(silence())
	}

	async fn disk_usage(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<ssmw_domain::reports::DiskUsage> {
		Err(silence())
	}

	async fn index_stats(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_fragmentation: bool,
	) -> Result<ssmw_domain::reports::IndexReport> {
		Err(silence())
	}

	async fn cached_queries(
		&self,
		_session: &mut dyn SqlSession,
		_rank: ssmw_domain::reports::CacheRank,
	) -> Result<ssmw_domain::reports::CachedQueries> {
		Err(silence())
	}

	async fn server_report(
		&self,
		_session: &mut dyn SqlSession,
		_report: ssmw_domain::reports::ServerReport,
	) -> Result<ssmw_domain::reports::ServerReportData> {
		Err(silence())
	}

	async fn xe_session_form(
		&self,
		_session: &mut dyn SqlSession,
		_name: Option<&str>,
	) -> Result<ssmw_domain::xevents::XeSessionForm> {
		Err(silence())
	}

	async fn xe_read(
		&self,
		_session: &mut dyn SqlSession,
		_name: &str,
		_read: &ssmw_domain::xevents::XeRead,
	) -> Result<ssmw_domain::xevents::XeEventBatch> {
		Err(silence())
	}

	async fn xe_state(&self, _session: &mut dyn SqlSession, _name: &str, _start: bool) -> Result<()> {
		Err(silence())
	}
}

#[async_trait]
impl AgentJobs for NoAnswers {
	async fn agent_running(&self, _session: &mut dyn SqlSession) -> Result<Option<bool>> {
		Err(silence())
	}

	async fn jobs(&self, _session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::agent::Job>> {
		Err(silence())
	}

	async fn job_history(&self, _session: &mut dyn SqlSession, _job_id: &str) -> Result<Vec<ssmw_domain::agent::JobRun>> {
		Err(silence())
	}

	async fn control_job(
		&self,
		_session: &mut dyn SqlSession,
		_job_id: &str,
		_action: ssmw_domain::agent::JobAction,
		_step: Option<&str>,
	) -> Result<()> {
		Err(silence())
	}

	async fn job_form(
		&self,
		_session: &mut dyn SqlSession,
		_job_id: Option<&str>,
		_name: Option<&str>,
	) -> Result<ssmw_domain::agent::JobForm> {
		Err(silence())
	}

	async fn job_steps(&self, _session: &mut dyn SqlSession, _job_id: &str) -> Result<Vec<(i32, String)>> {
		Err(silence())
	}

	async fn operator_form(
		&self,
		_session: &mut dyn SqlSession,
		_name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::OperatorForm> {
		Err(silence())
	}

	async fn alert_form(
		&self,
		_session: &mut dyn SqlSession,
		_name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::AlertForm> {
		Err(silence())
	}

	async fn proxy_form(
		&self,
		_session: &mut dyn SqlSession,
		_name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::ProxyForm> {
		Err(silence())
	}
}

#[async_trait]
impl ServerManagement for NoAnswers {
	async fn configurations(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::server::Configurations> {
		Err(silence())
	}

	async fn log_archives(
		&self,
		_session: &mut dyn SqlSession,
		_kind: ssmw_domain::logs::LogKind,
	) -> Result<Vec<ssmw_domain::logs::LogArchive>> {
		Err(silence())
	}

	async fn read_log(
		&self,
		_session: &mut dyn SqlSession,
		_kind: ssmw_domain::logs::LogKind,
		_archive: i32,
		_search: Option<&str>,
		_since_days: Option<u32>,
	) -> Result<ssmw_domain::logs::LogPage> {
		Err(silence())
	}

	async fn linked_server_form(
		&self,
		_session: &mut dyn SqlSession,
		_name: Option<&str>,
	) -> Result<ssmw_domain::linked::LinkedServerForm> {
		Err(silence())
	}

	async fn save_linked_server(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::linked::LinkedServerChange,
		_seen: Option<&ssmw_domain::linked::LinkedServer>,
	) -> Result<()> {
		Err(silence())
	}

	async fn test_linked_server(&self, _session: &mut dyn SqlSession, _name: &str) -> Result<()> {
		Err(silence())
	}

	async fn drop_linked_server(&self, _session: &mut dyn SqlSession, _name: &str) -> Result<()> {
		Err(silence())
	}

	async fn mail_form(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::mail::MailForm> {
		Err(silence())
	}

	async fn governor_form(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::governor::GovernorForm> {
		Err(silence())
	}

	async fn save_mail_account(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::mail::MailAccountChange,
		_seen: Option<&ssmw_domain::mail::MailAccount>,
	) -> Result<()> {
		Err(silence())
	}

	async fn server_properties(&self, _session: &mut dyn SqlSession) -> Result<ssmw_domain::server::ServerProperties> {
		Err(silence())
	}

	async fn database_properties(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<ssmw_domain::database::DatabaseProperties> {
		Err(silence())
	}
}

#[async_trait]
impl ServerSecurity for NoAnswers {
	async fn login_form(
		&self,
		_session: &mut dyn SqlSession,
		_name: Option<&str>,
	) -> Result<ssmw_domain::security::LoginForm> {
		Err(silence())
	}

	async fn save_login(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::security::LoginChange,
		_seen: Option<&ssmw_domain::security::LoginDetails>,
	) -> Result<()> {
		Err(silence())
	}

	async fn drop_login(&self, _session: &mut dyn SqlSession, _name: &str) -> Result<()> {
		Err(silence())
	}

	async fn user_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_name: Option<&str>,
	) -> Result<ssmw_domain::database_user::UserForm> {
		Err(silence())
	}

	async fn save_user(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::database_user::UserChange,
		_seen: Option<&ssmw_domain::metadata::UserDefinition>,
	) -> Result<()> {
		Err(silence())
	}

	async fn drop_user(&self, _session: &mut dyn SqlSession, _database: &str, _name: &str) -> Result<()> {
		Err(silence())
	}

	async fn role_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: Option<&str>,
		_name: Option<&str>,
	) -> Result<ssmw_domain::roles::RoleForm> {
		Err(silence())
	}

	async fn save_role(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::roles::RoleChange,
		_seen: Option<&ssmw_domain::roles::RoleDetails>,
	) -> Result<()> {
		Err(silence())
	}

	async fn drop_role(&self, _session: &mut dyn SqlSession, _database: Option<&str>, _name: &str) -> Result<()> {
		Err(silence())
	}

	async fn schema_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_name: Option<&str>,
	) -> Result<ssmw_domain::schemas::SchemaForm> {
		Err(silence())
	}

	async fn save_schema(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::schemas::SchemaChange,
		_seen: Option<&ssmw_domain::metadata::SchemaDefinition>,
	) -> Result<()> {
		Err(silence())
	}

	async fn schema_contents(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_schema: &str,
	) -> Result<ssmw_domain::schemas::SchemaContents> {
		Err(silence())
	}

	async fn move_objects(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::schemas::SchemaMove,
	) -> Result<()> {
		Err(silence())
	}

	async fn drop_schema(&self, _session: &mut dyn SqlSession, _database: &str, _name: &str) -> Result<()> {
		Err(silence())
	}

	async fn permissions_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: Option<&str>,
		_subject: &ssmw_domain::permissions::Subject,
	) -> Result<ssmw_domain::permissions::PermissionsForm> {
		Err(silence())
	}

	async fn save_permissions(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::permissions::PermissionsChange,
	) -> Result<()> {
		Err(silence())
	}

	async fn credential_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: Option<&str>,
		_name: Option<&str>,
	) -> Result<ssmw_domain::credential::CredentialForm> {
		Err(silence())
	}

	async fn save_credential(
		&self,
		_session: &mut dyn SqlSession,
		_change: &ssmw_domain::credential::CredentialChange,
		_seen: Option<&ssmw_domain::credential::CredentialDetails>,
	) -> Result<()> {
		Err(silence())
	}

	async fn drop_credential(&self, _session: &mut dyn SqlSession, _database: Option<&str>, _name: &str) -> Result<()> {
		Err(silence())
	}

	async fn key_properties(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
		_kind: ssmw_domain::keys::KeyKind,
		_name: &str,
	) -> Result<ssmw_domain::keys::KeyProperties> {
		Err(silence())
	}

	async fn masking_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<ssmw_domain::data_security::MaskingForm> {
		Err(silence())
	}

	async fn policy_form(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<ssmw_domain::data_security::PolicyForm> {
		Err(silence())
	}

	async fn database_encryption(
		&self,
		_session: &mut dyn SqlSession,
		_database: &str,
	) -> Result<ssmw_domain::keys::DatabaseEncryption> {
		Err(silence())
	}

	async fn effective_permissions(
		&self,
		_session: &mut dyn SqlSession,
		_database: Option<&str>,
		_grantee: &str,
		_securable: &ssmw_domain::permissions::Securable,
	) -> Result<ssmw_domain::permissions::EffectivePermissions> {
		Err(silence())
	}
}
