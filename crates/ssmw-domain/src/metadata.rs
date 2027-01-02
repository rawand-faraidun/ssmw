//! What SQL completion knows about a database: schemas, objects and their columns.

use serde::{Deserialize, Serialize};

/// Kind of a database object, as completion shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ObjectType {
	Table,
	View,
	Procedure,
	ScalarFunction,
	TableFunction,
	Synonym,
}

impl ObjectType {
	/// From `sys.objects.type`.
	pub fn from_code(code: &str) -> Option<Self> {
		Some(match code.trim() {
			"U" => Self::Table,
			"V" => Self::View,
			"P" | "PC" => Self::Procedure,
			"FN" | "FS" => Self::ScalarFunction,
			"IF" | "TF" | "FT" => Self::TableFunction,
			"SN" => Self::Synonym,
			_ => return None,
		})
	}

	/// Objects that can follow `FROM` / `JOIN`.
	pub const fn is_row_source(self) -> bool {
		matches!(self, Self::Table | Self::View | Self::TableFunction | Self::Synonym)
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbColumn {
	pub name: String,
	/// e.g. `nvarchar(200)`.
	pub type_name: String,
	pub nullable: bool,
}

/// A parameter of a procedure or function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbParameter {
	/// With its `@`.
	pub name: String,
	pub type_name: String,
	pub output: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbObject {
	pub schema: String,
	pub name: String,
	pub kind: ObjectType,
	/// For tables, views and table functions (catalog views carry none).
	pub columns: Vec<DbColumn>,
	/// For user procedures and functions, in order.
	pub parameters: Vec<DbParameter>,
}

/// One database's objects for SQL completion.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseMetadata {
	pub database: String,
	pub schemas: Vec<String>,
	pub objects: Vec<DbObject>,
	/// The database has more objects or columns than were fetched.
	pub truncated: bool,
	/// Changes when the database's user objects or schemas change (see `intellisense/version.sql`): a window
	/// compares it to notice changes made elsewhere.
	pub version: String,
	/// The server's online databases the login can open (for `database.schema.object` names).
	pub databases: Vec<String>,
}

/// A view's, procedure's, function's or trigger's T-SQL as stored (Script As CREATE / ALTER).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "independent facts about the module, as sys.sql_modules has them"
)]
pub struct ModuleDefinition {
	/// `None` when it is encrypted (`WITH ENCRYPTION`) or the login can't see it.
	pub definition: Option<String>,
	pub ansi_nulls: bool,
	pub quoted_identifier: bool,
	/// A CLR module (its code lives in an assembly; there is no T-SQL to script).
	pub clr: bool,
	/// A disabled trigger.
	pub disabled: bool,
	/// For DML triggers: the table (`schema`, `name`) the trigger is on.
	pub parent: Option<(String, String)>,
}

/// Where a table or index lives: a filegroup, or a partition scheme and its partitioning column.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storage {
	pub name: String,
	pub partition_column: Option<String>,
}

/// A table column as `CREATE TABLE` needs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per sys.columns property")]
pub struct TableColumn {
	pub name: String,
	pub type_schema: String,
	pub type_name: String,
	/// An alias type (`[dbo].[Email]`), written as is.
	pub user_type: bool,
	/// Bytes; -1 for `max`.
	pub max_length: i16,
	pub precision: u8,
	pub scale: u8,
	pub nullable: bool,
	/// `(seed, increment)`.
	pub identity: Option<(String, String)>,
	pub identity_not_for_replication: bool,
	/// The computed column's expression (as stored, parenthesised).
	pub computed: Option<String>,
	pub persisted: bool,
	/// Only when it differs from the database's.
	pub collation: Option<String>,
	/// `(constraint name, expression)`.
	pub default: Option<(String, String)>,
	pub rowguidcol: bool,
	pub sparse: bool,
	/// Dynamic data masking function, e.g. `default()` or `partial(1, "xxx", 1)`.
	pub mask: Option<String>,
	/// `GENERATED ALWAYS AS ROW START / END`: a side of the table's period.
	pub generated: Option<RowTime>,
	/// `HIDDEN`: left out of `SELECT *`.
	pub hidden: bool,
	pub xml_schema: Option<XmlSchema>,
	/// `COLUMN_SET FOR ALL_SPARSE_COLUMNS`.
	pub column_set: bool,
	/// Always Encrypted.
	pub encryption: Option<ColumnEncryption>,
	/// `MS_Description`.
	pub description: Option<String>,
}

/// Which side of a system-versioned table's period a column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowTime {
	Start,
	End,
}

/// The XML schema collection a typed `xml` column checks its values with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XmlSchema {
	pub schema: String,
	pub name: String,
	/// One top element (`DOCUMENT`); else fragments too (`CONTENT`).
	pub document: bool,
}

/// How Always Encrypted keeps a column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnEncryption {
	pub key: String,
	/// The same value always looks the same, so it can be compared.
	pub deterministic: bool,
	pub algorithm: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexKind {
	Clustered,
	Nonclustered,
	ClusteredColumnstore,
	NonclusteredColumnstore,
	/// Memory-optimized tables: `NONCLUSTERED HASH`.
	Hash,
	/// XML, spatial, …: not scripted yet.
	Other,
}

/// An index, or the index behind a primary key / unique constraint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per sys.indexes option")]
pub struct TableIndex {
	pub name: String,
	pub kind: IndexKind,
	pub unique: bool,
	pub primary_key: bool,
	pub unique_constraint: bool,
	/// 0 = server default.
	pub fill_factor: u8,
	pub padded: bool,
	pub ignore_dup_key: bool,
	pub allow_row_locks: bool,
	pub allow_page_locks: bool,
	pub filter: Option<String>,
	pub storage: Storage,
	/// `NONE`, `ROW`, `PAGE`, `COLUMNSTORE`, `COLUMNSTORE_ARCHIVE` (first partition).
	pub compression: Option<String>,
	/// Key columns in order, `true` = descending.
	pub keys: Vec<(String, bool)>,
	pub included: Vec<String>,
	pub disabled: bool,
	pub statistics_norecompute: bool,
	/// Columnstore: minutes before rows are compressed (`COMPRESSION_DELAY`).
	pub compression_delay: Option<u32>,
	/// `OPTIMIZE_FOR_SEQUENTIAL_KEY = ON` (2019+).
	pub optimize_for_sequential_key: bool,
	/// Hash indexes: `BUCKET_COUNT`.
	pub buckets: Option<i64>,
}

impl TableIndex {
	/// An index with SQL Server's own options.
	pub fn new(name: &str, kind: IndexKind, keys: &[&str], storage: Storage) -> Self {
		Self {
			name: name.to_owned(),
			kind,
			unique: false,
			primary_key: false,
			unique_constraint: false,
			fill_factor: 0,
			padded: false,
			ignore_dup_key: false,
			allow_row_locks: true,
			allow_page_locks: true,
			filter: None,
			storage,
			compression: None,
			keys: keys.iter().map(|k| ((*k).to_owned(), false)).collect(),
			included: Vec::new(),
			disabled: false,
			statistics_norecompute: false,
			compression_delay: None,
			optimize_for_sequential_key: false,
			buckets: None,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per sys.foreign_keys property")]
pub struct ForeignKey {
	pub name: String,
	pub columns: Vec<String>,
	pub referenced_schema: String,
	pub referenced_table: String,
	pub referenced_columns: Vec<String>,
	/// `NO_ACTION`, `CASCADE`, `SET_NULL`, `SET_DEFAULT`.
	pub on_delete: String,
	pub on_update: String,
	pub disabled: bool,
	pub not_trusted: bool,
	pub not_for_replication: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckConstraint {
	pub name: String,
	/// As stored, parenthesised.
	pub definition: String,
	pub disabled: bool,
	pub not_trusted: bool,
	pub not_for_replication: bool,
}

/// Everything Script Table As needs (`sql/script/table_definition.sql`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableDefinition {
	pub schema: String,
	pub name: String,
	pub ansi_nulls: bool,
	pub storage: Storage,
	/// `TEXTIMAGE_ON`, when the table has LOB data.
	pub text_image_space: Option<String>,
	/// Heap or clustered index compression (first partition).
	pub compression: Option<String>,
	/// Why SSMW can't script this table yet (memory-optimized, temporal, …).
	pub unsupported: Option<String>,
	/// `LOCK_ESCALATION` when it isn't the default `TABLE`.
	pub lock_escalation: Option<String>,
	/// A system-versioned temporal table (dropping it needs versioning off first).
	pub system_versioned: bool,
	/// The table that keeps its old rows.
	pub history: Option<HistoryTable>,
	pub memory: Option<Durability>,
	pub columns: Vec<TableColumn>,
	pub indexes: Vec<TableIndex>,
	pub foreign_keys: Vec<ForeignKey>,
	pub checks: Vec<CheckConstraint>,
	/// `MS_Description`.
	pub description: Option<String>,
}

/// Where a system-versioned table keeps its old rows, and for how long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryTable {
	pub schema: String,
	pub name: String,
	/// e.g. `6 MONTH`; `None`: for ever.
	pub retention: Option<String>,
}

/// What a memory-optimized table still has after a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Durability {
	SchemaAndData,
	SchemaOnly,
}

/// What a login or database user is, as `sys.server_principals` / `sys.database_principals` `type` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrincipalType {
	/// `S`: SQL login / SQL user.
	Sql,
	/// `U`: Windows user.
	WindowsUser,
	/// `G`: Windows group.
	WindowsGroup,
	/// `E`: Microsoft Entra user or application.
	ExternalUser,
	/// `X`: Microsoft Entra group.
	ExternalGroup,
	/// `C`: mapped to a certificate.
	Certificate,
	/// `K`: mapped to an asymmetric key.
	AsymmetricKey,
}

impl PrincipalType {
	/// From the catalog's one-letter `type`.
	pub fn from_code(code: &str) -> Option<Self> {
		Some(match code.trim() {
			"S" => Self::Sql,
			"U" => Self::WindowsUser,
			"G" => Self::WindowsGroup,
			"E" => Self::ExternalUser,
			"X" => Self::ExternalGroup,
			"C" => Self::Certificate,
			"K" => Self::AsymmetricKey,
			_ => return None,
		})
	}
}

/// A server login for Script As (never its password or SID).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "independent facts about the login, as the catalog has them"
)]
pub struct LoginDefinition {
	pub name: String,
	pub kind: PrincipalType,
	pub default_database: Option<String>,
	pub default_language: Option<String>,
	/// SQL logins: `CHECK_POLICY` / `CHECK_EXPIRATION`.
	pub check_policy: bool,
	pub check_expiration: bool,
	pub disabled: bool,
	/// The certificate or asymmetric key a mapped login is created from.
	pub mapped_to: Option<String>,
	/// `sa` (whatever its name now) and SQL Server's own `##…##` logins.
	pub built_in: bool,
}

/// How a database user authenticates (`sys.database_principals.authentication_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserAuthentication {
	/// No login (`WITHOUT LOGIN`, or mapped to a certificate / key).
	None,
	/// Through a server login.
	Instance,
	/// A contained database user with a password.
	Database,
	/// A contained Windows user or group.
	Windows,
	/// A contained Microsoft Entra principal.
	External,
}

/// A database user for Script As (never its password or SID).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDefinition {
	pub name: String,
	pub kind: PrincipalType,
	pub authentication: UserAuthentication,
	/// The login it is mapped to, when that login exists.
	pub login: Option<String>,
	pub default_schema: Option<String>,
	/// Contained users only.
	pub default_language: Option<String>,
	/// The certificate or asymmetric key a mapped user is created for.
	pub mapped_to: Option<String>,
	/// `dbo`, `guest`, `sys`, `INFORMATION_SCHEMA`: they come with every database.
	pub built_in: bool,
}

/// What Script As writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptAction {
	Create,
	Drop,
	/// The DROP first, then the CREATE.
	DropAndCreate,
	/// Tables and views: statements to fill in.
	Insert,
	Update,
	Delete,
	/// Procedures: the call with a variable per parameter.
	Execute,
}

impl ScriptAction {
	pub const fn creates(self) -> bool {
		matches!(self, Self::Create | Self::DropAndCreate)
	}

	pub const fn drops(self) -> bool {
		matches!(self, Self::Drop | Self::DropAndCreate)
	}

	/// A statement that uses the object rather than defines it.
	pub const fn uses(self) -> bool {
		matches!(self, Self::Insert | Self::Update | Self::Delete | Self::Execute)
	}
}

/// A schema for Script As.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaDefinition {
	pub name: String,
	pub owner: Option<String>,
	/// `dbo`, `guest`, `sys`, `INFORMATION_SCHEMA` and the fixed roles' schemas.
	pub built_in: bool,
}

/// A synonym for Script As: what it stands for, one to four name parts (server, database, schema, object).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynonymDefinition {
	pub schema: String,
	pub name: String,
	/// The parts given when it was created, outermost first (empty: left out, as in `db..object`).
	pub target: Vec<String>,
}

/// A sequence for Script As; numbers as SQL Server prints them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceDefinition {
	pub schema: String,
	pub name: String,
	/// e.g. `bigint`, `decimal(18, 0)`, `[dbo].[Counter]`.
	pub type_sql: String,
	pub start: String,
	pub increment: String,
	pub minimum: String,
	pub maximum: String,
	pub cycle: bool,
	/// `None`: `NO CACHE`; `Some(None)`: `CACHE` (SQL Server's size); `Some(Some(n))`: `CACHE n`.
	pub cache: Option<Option<String>>,
}

/// A user-defined type for Script As: `base` for an alias type, `table` for a table type. Neither for the others, and
/// `unsupported` says why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeDefinition {
	pub schema: String,
	pub name: String,
	/// e.g. `nvarchar(320)`.
	pub base: Option<String>,
	pub nullable: bool,
	pub table: Option<Box<TableType>>,
	pub unsupported: Option<String>,
}

/// What a user-defined table type is made of. Its constraints have names SQL Server gave them; no script can.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableType {
	pub memory_optimized: bool,
	pub columns: Vec<TableColumn>,
	pub indexes: Vec<TableIndex>,
	/// The conditions, as stored: parenthesised.
	pub checks: Vec<String>,
}

/// A database or server role for Script As (not its members).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleDefinition {
	pub name: String,
	pub owner: Option<String>,
	/// A server role (`CREATE SERVER ROLE`).
	pub server: bool,
	/// `public` and the fixed roles.
	pub built_in: bool,
}

/// A SQL Server Agent job for Script As and the Job page (`sp_add_job` and friends). Numbers are msdb's codes, which
/// the procedures take back as they are.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent job facts")]
pub struct JobDefinition {
	/// `None`: a job not created yet.
	pub job_id: Option<String>,
	/// `sysjobs.version_number`: a save refuses a job changed since it was read.
	pub version: i32,
	pub name: String,
	pub enabled: bool,
	pub description: Option<String>,
	pub category: Option<String>,
	/// `None` when its login is gone: the script's runner owns it then.
	pub owner: Option<String>,
	pub notify: JobNotify,
	/// When to delete the job: 0 never, 1 on success, 2 on failure, 3 when it completes.
	pub delete_level: i32,
	pub start_step_id: i32,
	/// It targets this server (`sp_add_jobserver @server_name = N'(local)'`).
	pub on_local_server: bool,
	/// Multiserver jobs aren't scripted.
	pub multi_server: bool,
	pub steps: Vec<JobStep>,
	pub schedules: Vec<JobSchedule>,
}

/// Who hears about a job's runs: levels are 0 never, 1 on success, 2 on failure, 3 always.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobNotify {
	pub eventlog: i32,
	pub email: i32,
	pub page: i32,
	pub email_operator: Option<String>,
	pub page_operator: Option<String>,
}

/// One step of a job.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JobStep {
	pub id: i32,
	pub name: String,
	/// `TSQL`, `CmdExec`, `PowerShell`, `SSIS`, …
	pub subsystem: String,
	pub command: Option<String>,
	pub success_code: i32,
	/// 1 quit with success, 2 quit with failure, 3 next step, 4 go to `on_success_step`.
	pub on_success_action: i32,
	pub on_success_step: i32,
	pub on_fail_action: i32,
	pub on_fail_step: i32,
	pub retry_attempts: i32,
	pub retry_interval: i32,
	pub os_run_priority: i32,
	pub database: Option<String>,
	pub database_user: Option<String>,
	pub output_file: Option<String>,
	pub flags: i32,
	pub proxy: Option<String>,
	/// Analysis Services steps' server.
	pub server: Option<String>,
}

/// A schedule a job runs on, as `sysschedules` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JobSchedule {
	/// `schedule_id` (0: a new one).
	pub id: i32,
	/// The jobs it is attached to: a change to one shared with others changes theirs too.
	pub job_count: i32,
	/// `version_number`: a save refuses a schedule changed since it was read.
	pub version: i32,
	pub name: String,
	pub enabled: bool,
	pub freq_type: i32,
	pub freq_interval: i32,
	pub freq_subday_type: i32,
	pub freq_subday_interval: i32,
	pub freq_relative_interval: i32,
	pub freq_recurrence_factor: i32,
	pub active_start_date: i32,
	pub active_end_date: i32,
	pub active_start_time: i32,
	pub active_end_time: i32,
	/// `schedule_uid`: scripted so that a schedule shared with other jobs stays one schedule.
	pub uid: String,
}

/// A table's or view's columns for Script As INSERT / UPDATE / DELETE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnsDefinition {
	pub schema: String,
	pub name: String,
	/// An append-only ledger table: no UPDATE or DELETE.
	pub append_only: bool,
	pub columns: Vec<ScriptColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptColumn {
	pub name: String,
	/// e.g. `nvarchar(100)`, `[dbo].[Email]`.
	pub type_sql: String,
	/// Not identity, computed, rowversion or GENERATED ALWAYS: INSERT and UPDATE set it.
	pub writable: bool,
	/// A graph edge's `$from_id` / `$to_id`: written as is, and only INSERT sets it.
	pub pseudo: bool,
}

/// A procedure's parameters for Script As EXECUTE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureDefinition {
	pub schema: String,
	pub name: String,
	pub parameters: Vec<ProcedureParameter>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureParameter {
	/// With its `@`.
	pub name: String,
	pub type_sql: String,
	pub output: bool,
	/// A table-valued parameter (`READONLY`).
	pub table_type: bool,
	/// The constant used when a call leaves it out, as an expression.
	pub default_sql: Option<String>,
}

/// What Script As needs of an object the server scripts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptFacts {
	Login(LoginDefinition),
	User(UserDefinition),
	Schema(SchemaDefinition),
	Synonym(SynonymDefinition),
	Sequence(SequenceDefinition),
	Type(TypeDefinition),
	Role(RoleDefinition),
	Job(JobDefinition),
	Columns(ColumnsDefinition),
	Procedure(ProcedureDefinition),
}
