//! What the application reads from (and does on) a SQL Server besides running the user's scripts — one port per
//! bounded context. The SQL Server adapter implements them all; every call gets a pooled session.

use async_trait::async_trait;
use ssmw_domain::metadata::{DatabaseMetadata, ModuleDefinition};
use ssmw_domain::objects::{ObjectNode, ObjectRef};

use super::SqlSession;
use crate::Result;

/// Lists the real objects of an Object Explorer folder and describes them (catalog queries live in the SQL
/// Server adapter).
#[async_trait]
pub trait ObjectBrowser: Send + Sync {
	/// Children of a listing folder (see `ObjectKind::listing`); empty for other nodes.
	async fn list(&self, session: &mut dyn SqlSession, folder: &ObjectRef) -> Result<Vec<ObjectNode>>;
	/// Objects whose name contains `text`, across the databases the login can open (Find object); at most `cap`, and
	/// `true` when there were more.
	async fn find(&self, session: &mut dyn SqlSession, text: &str, cap: usize) -> Result<(Vec<ObjectNode>, bool)>;
	/// `(property, value)` pairs for the Properties pane; empty for nodes without properties.
	async fn properties(&self, session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Vec<(String, String)>>;
	/// Schemas, objects and columns of `database` for SQL completion.
	async fn metadata(&self, session: &mut dyn SqlSession, database: &str) -> Result<DatabaseMetadata>;
	/// What [`DatabaseMetadata::version`] would be now, without loading the metadata.
	async fn metadata_version(&self, session: &mut dyn SqlSession, database: &str) -> Result<String>;
	/// A table's columns, constraints and indexes for Script As; `None` when it doesn't exist (or isn't visible).
	async fn table_definition(
		&self,
		session: &mut dyn SqlSession,
		node: &ObjectRef,
	) -> Result<Option<ssmw_domain::metadata::TableDefinition>>;
	/// What there is in a database, and what stands on what (Generate Scripts, Compare, diagrams).
	async fn outline(&self, session: &mut dyn SqlSession, database: &str) -> Result<ssmw_domain::outline::Outline>;
	/// Its tables with their columns, and the foreign keys between them.
	async fn diagram(&self, session: &mut dyn SqlSession, database: &str) -> Result<ssmw_domain::diagram::Diagram>;
	/// The table designer: that table with what is beside it; without a name only what a new table needs.
	async fn table_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		schema: &str,
		name: Option<&str>,
	) -> Result<ssmw_domain::design::TableForm>;
	/// The stored T-SQL of a view, procedure, function or trigger; `None` when it doesn't exist.
	async fn definition(&self, session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Option<ModuleDefinition>>;
	/// A login or database user node's definition for Script As; `None` when it doesn't exist (or isn't visible).
	async fn script_facts(
		&self,
		session: &mut dyn SqlSession,
		node: &ObjectRef,
	) -> Result<Option<ssmw_domain::metadata::ScriptFacts>>;
	/// A table's first `top` rows with its columns and key (Edit Top N Rows).
	async fn edit_rows(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		schema: &str,
		table: &str,
		top: u32,
	) -> Result<ssmw_domain::edit::EditTable>;
	/// The one table a statement's first result set shows, with that table's columns and key (`None`: an
	/// expression-only result, several tables, or a statement SQL Server can't describe without running it).
	async fn result_source(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		statement: &str,
	) -> Result<Option<ssmw_domain::edit::ResultSource>>;
}

/// Backup and restore facts: history in `msdb`, what is on backup media, running operations, and the credentials and
/// certificates backups need.
#[async_trait]
pub trait BackupCatalog: Send + Sync {
	/// Backup history of a database from `msdb`, newest first.
	async fn backup_history(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<Vec<ssmw_domain::backup::BackupSet>>;
	/// Damaged pages of a database still to be fixed (`msdb.dbo.suspect_pages`).
	async fn suspect_pages(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<Vec<ssmw_domain::backup::SuspectPage>>;
	/// The files of a database (`sys.database_files`), with their filegroups.
	async fn database_files(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::backup::DatabaseFiles>;
	/// Marked transactions of a database (`msdb.dbo.logmarkhistory`), newest first.
	async fn log_marks(&self, session: &mut dyn SqlSession, database: &str) -> Result<Vec<ssmw_domain::backup::LogMark>>;
	/// What each backup file says about its media set (`RESTORE LABELONLY`), in the order given.
	async fn media_labels(
		&self,
		session: &mut dyn SqlSession,
		files: &[String],
		url: bool,
	) -> Result<Vec<ssmw_domain::backup::MediaLabel>>;
	/// Backups and restores running on the server now.
	async fn backup_operations(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::backup::BackupActivity>;
	/// Stops a running backup or restore (`KILL`), only if that same request is still running. `false` when it
	/// had already finished.
	async fn stop_backup_operation(
		&self,
		session: &mut dyn SqlSession,
		session_id: i32,
		started: &str,
	) -> Result<ssmw_domain::backup::StopOutcome>;
	/// Server credentials for backups to URL.
	async fn backup_credentials(
		&self,
		session: &mut dyn SqlSession,
	) -> Result<Vec<ssmw_domain::credential::BackupCredential>>;
	/// Creates (or replaces) a credential for backups to URL. The secret never goes into a query window.
	async fn create_credential(
		&self,
		session: &mut dyn SqlSession,
		credential: &ssmw_domain::credential::NewCredential,
	) -> Result<()>;
	/// Backs up a certificate in master with its private key, encrypted by a password.
	async fn backup_certificate(
		&self,
		session: &mut dyn SqlSession,
		backup: &ssmw_domain::credential::CertificateBackup,
	) -> Result<()>;
	/// Certificates and EKM asymmetric keys in master that can encrypt backups.
	async fn backup_encryptors(&self, session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::backup::BackupEncryptor>>;
	/// The last backups of every database (backup report).
	async fn backup_report(&self, session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::backup::BackupHealth>>;
	/// Backup sets started in the last `days` days, of one database or all (`None`), newest first.
	async fn backup_records(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		days: u32,
	) -> Result<Vec<ssmw_domain::backup::BackupRecord>>;
	/// The backup sets on backup media (`RESTORE HEADERONLY`); `files` are all stripes of one media set.
	async fn backup_sets(
		&self,
		session: &mut dyn SqlSession,
		files: &[String],
		url: bool,
	) -> Result<Vec<ssmw_domain::backup::BackupSet>>;
	/// The database files inside one backup set (`RESTORE FILELISTONLY`).
	async fn backup_files(
		&self,
		session: &mut dyn SqlSession,
		files: &[String],
		url: bool,
		position: u32,
	) -> Result<Vec<ssmw_domain::backup::BackupFile>>;
}

/// The SQL Server machine's file system, as its service account sees it.
#[async_trait]
pub trait ServerFiles: Send + Sync {
	/// A folder on the SQL Server machine (what its service account can see).
	async fn list_folder(&self, session: &mut dyn SqlSession, path: &str) -> Result<ssmw_domain::server::ServerFolder>;
	/// Fixed drives with their free space (`/` on Linux).
	async fn drives(&self, session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::server::ServerDrive>>;
	/// Creates a folder (and its missing parents) on the SQL Server machine.
	async fn create_folder(&self, session: &mut dyn SqlSession, path: &str) -> Result<()>;
	/// The server's default backup / data / log folders.
	async fn server_paths(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::server::ServerPaths>;
}

/// What the server is doing and how it performs: sessions, live plans, Query Store, size and index reports.
#[async_trait]
pub trait ServerDiagnostics: Send + Sync {
	/// User sessions and what they run (Activity Monitor).
	async fn processes(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::activity::Processes>;
	/// The server's locks, counted per session, object, mode and status (Activity Monitor).
	async fn locks(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::activity::Locks>;
	/// Server-wide counters: CPU, waits, file I/O, recent expensive queries (Activity Monitor).
	/// `expensive`: also the recent expensive queries (a plan cache scan).
	async fn server_stats(
		&self,
		session: &mut dyn SqlSession,
		expensive: bool,
	) -> Result<ssmw_domain::activity::ServerStats>;
	/// The plan of a session's running request with its counters so far (live query statistics); `None` when it
	/// runs nothing or isn't profiled.
	async fn live_plan(&self, session: &mut dyn SqlSession, session_id: i32) -> Result<Option<ssmw_domain::plan::Plan>>;
	/// Kills a user session, only if it is still the same one (id + login time).
	async fn kill_session(
		&self,
		session: &mut dyn SqlSession,
		session_id: i32,
		login_time: &str,
	) -> Result<ssmw_domain::activity::KillOutcome>;
	/// A Query Store report over the last `hours`: the most expensive queries, the regressed ones, those with a forced
	/// plan, or one query.
	async fn top_queries(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		report: ssmw_domain::querystore::Report,
		metric: ssmw_domain::querystore::Metric,
		hours: u32,
	) -> Result<ssmw_domain::querystore::TopQueries>;
	/// A Query Store query's plans with their statistics.
	async fn query_plans(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		query_id: i64,
		hours: u32,
	) -> Result<Vec<ssmw_domain::querystore::StoredPlan>>;
	/// Forces (or unforces) a plan for a query.
	async fn force_plan(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		query_id: i64,
		plan_id: i64,
		force: bool,
	) -> Result<()>;
	/// Disk Usage report of a database.
	async fn disk_usage(&self, session: &mut dyn SqlSession, database: &str) -> Result<ssmw_domain::reports::DiskUsage>;
	/// Index usage (and, when asked, fragmentation) of a database.
	async fn index_stats(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		fragmentation: bool,
	) -> Result<ssmw_domain::reports::IndexReport>;
	/// The plan cache's top statements, ranked (the server's Top Queries reports).
	async fn cached_queries(
		&self,
		session: &mut dyn SqlSession,
		rank: ssmw_domain::reports::CacheRank,
	) -> Result<ssmw_domain::reports::CachedQueries>;
	/// A server-wide report: dashboard, memory use or schema changes.
	async fn server_report(
		&self,
		session: &mut dyn SqlSession,
		report: ssmw_domain::reports::ServerReport,
	) -> Result<ssmw_domain::reports::ServerReportData>;
	/// The Extended Events Session page's data (`None`: a new session).
	async fn xe_session_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::xevents::XeSessionForm>;
	/// Events a session's event files or ring buffer keep.
	async fn xe_read(
		&self,
		session: &mut dyn SqlSession,
		name: &str,
		read: &ssmw_domain::xevents::XeRead,
	) -> Result<ssmw_domain::xevents::XeEventBatch>;
	/// Starts or stops a session.
	async fn xe_state(&self, session: &mut dyn SqlSession, name: &str, start: bool) -> Result<()>;
}

/// SQL Server Agent jobs.
#[async_trait]
pub trait AgentJobs: Send + Sync {
	/// Whether SQL Server Agent runs (`None`: this login can't tell).
	async fn agent_running(&self, session: &mut dyn SqlSession) -> Result<Option<bool>>;
	/// SQL Server Agent jobs.
	async fn jobs(&self, session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::agent::Job>>;
	/// A job's history (job outcomes and steps), newest first.
	async fn job_history(&self, session: &mut dyn SqlSession, job_id: &str) -> Result<Vec<ssmw_domain::agent::JobRun>>;
	/// Starts (optionally at a step), stops, enables or disables a job.
	async fn control_job(
		&self,
		session: &mut dyn SqlSession,
		job_id: &str,
		action: ssmw_domain::agent::JobAction,
		step: Option<&str>,
	) -> Result<()>;
	/// The Job page's data: the job by its id, else by its name (both `None`: a new job).
	async fn job_form(
		&self,
		session: &mut dyn SqlSession,
		job_id: Option<&str>,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent::JobForm>;
	/// A job's steps, id and name (what Start at Step offers; the Agent roles may read them).
	async fn job_steps(&self, session: &mut dyn SqlSession, job_id: &str) -> Result<Vec<(i32, String)>>;
	/// The Operator page's data (`None`: a new operator).
	async fn operator_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::OperatorForm>;
	/// The Alert page's data (`None`: a new alert).
	async fn alert_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::AlertForm>;
	/// The Proxy page's data (`None`: a new proxy).
	async fn proxy_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::ProxyForm>;
}

/// Server-level settings and logs.
#[async_trait]
pub trait ServerManagement: Send + Sync {
	/// The server configuration options (`sys.configurations`).
	async fn configurations(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::server::Configurations>;
	/// The archives of the SQL Server or Agent log.
	async fn log_archives(
		&self,
		session: &mut dyn SqlSession,
		kind: ssmw_domain::logs::LogKind,
	) -> Result<Vec<ssmw_domain::logs::LogArchive>>;
	/// One log's entries, newest first (`search`: only those containing it).
	async fn read_log(
		&self,
		session: &mut dyn SqlSession,
		kind: ssmw_domain::logs::LogKind,
		archive: i32,
		search: Option<&str>,
		since_days: Option<u32>,
	) -> Result<ssmw_domain::logs::LogPage>;
	/// The Linked Server page's data (`name: None`: a new one).
	async fn linked_server_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::linked::LinkedServerForm>;
	/// Adds a linked server or changes one from how it is now (read again here); the remote passwords go in a plain
	/// batch, never as parameters. [`Error::Conflict`](crate::Error::Conflict) when it changed since `seen`.
	async fn save_linked_server(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::linked::LinkedServerChange,
		seen: Option<&ssmw_domain::linked::LinkedServer>,
	) -> Result<()>;
	/// `sp_testlinkedserver`.
	async fn test_linked_server(&self, session: &mut dyn SqlSession, name: &str) -> Result<()>;
	/// Drops a linked server with its login mappings.
	async fn drop_linked_server(&self, session: &mut dyn SqlSession, name: &str) -> Result<()>;
	/// The Resource Governor page's data.
	async fn governor_form(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::governor::GovernorForm>;
	/// The Database Mail page's data (sysadmins only: SQL Server refuses everyone else).
	async fn mail_form(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::mail::MailForm>;
	/// Adds a Database Mail account or changes one from how it is now (read again here); the SMTP password goes in a
	/// plain batch, never as a parameter. [`Error::Conflict`](crate::Error::Conflict) when it changed since `seen`.
	async fn save_mail_account(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::mail::MailAccountChange,
		seen: Option<&ssmw_domain::mail::MailAccount>,
	) -> Result<()>;
	/// The Server Properties page's facts and registry settings.
	async fn server_properties(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::server::ServerProperties>;
	/// A database's state, options and files, read from master; [`Error::NotFound`](crate::Error::NotFound) when
	/// there is no such database (or this login can't see it).
	async fn database_properties(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::database::DatabaseProperties>;
}

/// Security: logins, database users, server and database roles, and schemas.
#[async_trait]
pub trait ServerSecurity: Send + Sync {
	/// The Login dialog's data: the login named (`None`: a new one) and the databases, languages and credentials.
	async fn login_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::security::LoginForm>;
	/// Creates the login, or changes it from how it is now (read again here, not taken from the browser);
	/// [`Error::Conflict`](crate::Error::Conflict) when that isn't `seen` (someone changed it meanwhile).
	async fn save_login(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::security::LoginChange,
		seen: Option<&ssmw_domain::security::LoginDetails>,
	) -> Result<()>;
	/// Drops a login (not sa or SQL Server's own `##…##` logins); its database users stay.
	async fn drop_login(&self, session: &mut dyn SqlSession, name: &str) -> Result<()>;
	/// The User page's data in `database`: the user named (`None`: a new one) and the lists it picks from.
	async fn user_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		name: Option<&str>,
	) -> Result<ssmw_domain::database_user::UserForm>;
	/// Creates the user, or changes it from how it is now (read again here);
	/// [`Error::Conflict`](crate::Error::Conflict) when that isn't `seen`.
	async fn save_user(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::database_user::UserChange,
		seen: Option<&ssmw_domain::metadata::UserDefinition>,
	) -> Result<()>;
	/// Drops a user (not dbo, guest, `INFORMATION_SCHEMA` or sys).
	async fn drop_user(&self, session: &mut dyn SqlSession, database: &str, name: &str) -> Result<()>;
	/// The Role page's data: the role named (`None`: a new one) in `database` (`None`: a server role).
	async fn role_form(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		name: Option<&str>,
	) -> Result<ssmw_domain::roles::RoleForm>;
	/// Creates the role, or changes it from how it is now (read again here);
	/// [`Error::Conflict`](crate::Error::Conflict) when that isn't `seen`.
	async fn save_role(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::roles::RoleChange,
		seen: Option<&ssmw_domain::roles::RoleDetails>,
	) -> Result<()>;
	/// Drops a role (not public or a fixed role).
	async fn drop_role(&self, session: &mut dyn SqlSession, database: Option<&str>, name: &str) -> Result<()>;
	/// The Schema page's data in `database`: the schema named (`None`: a new one) and who may own it.
	async fn schema_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		name: Option<&str>,
	) -> Result<ssmw_domain::schemas::SchemaForm>;
	/// Creates the schema, or gives it another owner (read again here);
	/// [`Error::Conflict`](crate::Error::Conflict) when it isn't `seen`.
	async fn save_schema(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::schemas::SchemaChange,
		seen: Option<&ssmw_domain::metadata::SchemaDefinition>,
	) -> Result<()>;
	/// What is in the schema and where it can go; [`Error::NotFound`](crate::Error::NotFound) when there is no such
	/// schema.
	async fn schema_contents(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		schema: &str,
	) -> Result<ssmw_domain::schemas::SchemaContents>;
	/// Moves things to another schema, all or none, checked against what the schema holds now (read again here).
	async fn move_objects(&self, session: &mut dyn SqlSession, change: &ssmw_domain::schemas::SchemaMove) -> Result<()>;
	/// Drops a schema (not one every database has).
	async fn drop_schema(&self, session: &mut dyn SqlSession, database: &str, name: &str) -> Result<()>;
	/// The permission pages' data: the explicit entries of a principal, or on a securable, in `database` (`None`: the
	/// server's), and what can be added; [`Error::NotFound`](crate::Error::NotFound) when there is no such thing.
	async fn permissions_form(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		subject: &ssmw_domain::permissions::Subject,
	) -> Result<ssmw_domain::permissions::PermissionsForm>;
	/// Grants, denies and revokes (the entries read again here);
	/// [`Error::Conflict`](crate::Error::Conflict) when one isn't as the page saw it.
	async fn save_permissions(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::permissions::PermissionsChange,
	) -> Result<()>;
	/// The Credential page's data (`name` `None`: a new credential); `database` names a database scoped credential's
	/// database (`None`: a server credential).
	async fn credential_form(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		name: Option<&str>,
	) -> Result<ssmw_domain::credential::CredentialForm>;
	/// Creates a credential or gives it a new identity / secret, as a plain batch (the secret never a parameter);
	/// [`Error::Conflict`](crate::Error::Conflict) when it changed since `seen`, or the name is taken.
	async fn save_credential(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::credential::CredentialChange,
		seen: Option<&ssmw_domain::credential::CredentialDetails>,
	) -> Result<()>;
	/// Drops a credential (not SQL Server's own, nor one logins still map to).
	async fn drop_credential(&self, session: &mut dyn SqlSession, database: Option<&str>, name: &str) -> Result<()>;
	/// A certificate's or key's properties in `database` (read-only; nothing secret).
	async fn key_properties(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		kind: ssmw_domain::keys::KeyKind,
		name: &str,
	) -> Result<ssmw_domain::keys::KeyProperties>;
	/// The Data Masking page's data in `database`.
	async fn masking_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::data_security::MaskingForm>;
	/// The Row-Level Security page's data in `database`.
	async fn policy_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::data_security::PolicyForm>;
	/// A database's transparent data encryption state (read-only).
	async fn database_encryption(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::keys::DatabaseEncryption>;
	/// What a user (`database`) or login (`None`) ends up with on `securable` (`sys.fn_my_permissions` as `grantee`;
	/// the impersonation never outlives the call); [`Error::NotFound`](crate::Error::NotFound) when there is no such
	/// principal SQL Server can act as.
	async fn effective_permissions(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		grantee: &str,
		securable: &ssmw_domain::permissions::Securable,
	) -> Result<ssmw_domain::permissions::EffectivePermissions>;
}
