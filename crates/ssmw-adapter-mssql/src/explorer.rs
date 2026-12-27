//! Object Explorer catalog queries (`sql/explorer/*.sql`). Every query returns the same row shape:
//! `name, schema_name, object_id, detail, state`.

use std::fmt::Write as _;

use async_trait::async_trait;
use ssmw_application::ports::{
	AgentJobs, BackupCatalog, ObjectBrowser, Rows, ServerDiagnostics, ServerFiles, ServerManagement, SqlParam,
	SqlSession, Value,
};
use ssmw_application::{Error, Result};
use ssmw_domain::backup::{
	BackupActivity, BackupEncryptor, BackupFile, BackupHealth, BackupOperation, BackupRecord, BackupSet, BackupType,
	Coverage, DatabaseFiles, FileKind, LogMark, MediaLabel, PageId, StopOutcome, SuspectPage,
};
mod activity;
mod agent;
mod data_security;
mod databases;
mod diagram;
mod edit;
mod governor;
mod linked;
mod mail;
mod outline;
mod querystore;
mod reports;
mod security;
mod table;
mod xevents;

/// Rows read per result set of a table definition; reaching it means the table is refused, not cut.
const TABLE_ROW_CAP: usize = 10_000;

use ssmw_domain::activity::{KillOutcome, LOCKS_LISTED, Process, Processes, RequestCost};
use ssmw_domain::agent::{Job, JobAction, JobRun};
use ssmw_domain::credential::{BackupCredential, CertificateBackup, NewCredential, PrivateKey};
use ssmw_domain::metadata::{
	ColumnsDefinition, JobDefinition, JobNotify, JobSchedule, JobStep, LoginDefinition, PrincipalType,
	ProcedureDefinition, ProcedureParameter, RoleDefinition, SchemaDefinition, ScriptColumn, ScriptFacts,
	SequenceDefinition, SynonymDefinition, TableDefinition, TypeDefinition, UserAuthentication, UserDefinition,
};
use ssmw_domain::metadata::{DatabaseMetadata, DbColumn, DbObject, DbParameter, ModuleDefinition, ObjectType};
use ssmw_domain::objects::{Measure, NodeState, ObjectKind, ObjectNode, ObjectRef, Scope};
use ssmw_domain::querystore::{Metric, Report, StoredPlan, TopQueries};
use ssmw_domain::reports::{CacheRank, CachedQueries, DiskUsage, IndexReport, ServerReport, ServerReportData};
use ssmw_tsql::{quote_ident, quote_string};

/// Most nodes a single folder returns (Object Explorer pages beyond this later).
const MAX_NODES: usize = 5_000;
/// Caps of the SQL completion query (`sql/intellisense/database.sql`).
const MAX_OBJECTS: usize = 20_000;
const MAX_COLUMNS: usize = 100_000;
/// Databases offered for `Db.schema.object` names.
const MAX_DATABASES: usize = 5_000;

macro_rules! sql {
	($name:literal) => {
		include_str!(concat!("../sql/explorer/", $name, ".sql"))
	};
}

/// Query text, the declaration of its parameters (for the database-scoped `sp_executesql` hop) and their values.
struct Plan {
	sql: &'static str,
	declare: &'static str,
	params: Vec<(&'static str, SqlParam)>,
}

fn plan(folder: &ObjectRef) -> Option<Plan> {
	use ObjectKind as K;
	let p = |sql, declare, params| Some(Plan { sql, declare, params });
	let object_id = || ("object_id", folder.object_id.map_or(SqlParam::Null, SqlParam::Int));
	let types = |t: &str| vec![("types", SqlParam::Text(t.into()))];
	match folder.kind {
		K::DatabasesFolder => p(sql!("databases"), "", vec![("filter", SqlParam::Int(0))]),
		K::SystemDatabasesFolder => p(sql!("databases"), "", vec![("filter", SqlParam::Int(1))]),
		K::DatabaseSnapshotsFolder => p(sql!("databases"), "", vec![("filter", SqlParam::Int(2))]),
		K::LoginsFolder => p(sql!("logins"), "", vec![]),
		K::ServerRolesFolder => p(sql!("server_roles"), "", vec![]),
		K::CredentialsFolder => p(sql!("credentials"), "", vec![]),
		K::LinkedServersFolder => p(sql!("linked_servers"), "", vec![]),
		K::EndpointsFolder => p(sql!("endpoints"), "", vec![]),
		K::ServerTriggersFolder => p(sql!("server_triggers"), "", vec![]),
		K::BackupDevicesFolder => p(sql!("backup_devices"), "", vec![]),
		K::ExtendedEventsFolder => p(sql!("xe_sessions"), "", vec![]),
		K::ErrorLogsFolder => p(sql!("error_logs"), "", vec![]),
		K::JobsFolder => p(sql!("jobs"), "", vec![]),
		K::AlertsFolder => p(sql!("alerts"), "", vec![]),
		K::OperatorsFolder => p(sql!("operators"), "", vec![]),
		K::ProxiesFolder => p(sql!("proxies"), "", vec![]),
		K::TablesFolder => p(sql!("tables"), "@system bit", vec![("system", SqlParam::Bool(false))]),
		K::SystemTablesFolder => p(sql!("tables"), "@system bit", vec![("system", SqlParam::Bool(true))]),
		K::ViewsFolder => p(sql!("objects"), "@types nvarchar(20)", types("V")),
		K::SynonymsFolder => p(sql!("objects"), "@types nvarchar(20)", types("SN")),
		K::StoredProceduresFolder => p(sql!("objects"), "@types nvarchar(20)", types("P,PC,X")),
		K::TableValuedFunctionsFolder => p(sql!("objects"), "@types nvarchar(20)", types("IF,TF,FT")),
		K::ScalarFunctionsFolder => p(sql!("objects"), "@types nvarchar(20)", types("FN,FS")),
		K::AggregateFunctionsFolder => p(sql!("objects"), "@types nvarchar(20)", types("AF")),
		K::DatabaseTriggersFolder => p(sql!("database_triggers"), "", vec![]),
		K::UserDefinedDataTypesFolder => p(sql!("types"), "@table bit", vec![("table", SqlParam::Bool(false))]),
		K::UserDefinedTableTypesFolder => p(sql!("types"), "@table bit", vec![("table", SqlParam::Bool(true))]),
		K::SequencesFolder => p(sql!("sequences"), "", vec![]),
		K::AssembliesFolder => p(sql!("assemblies"), "", vec![]),
		K::UsersFolder => p(sql!("principals"), "@roles bit", vec![("roles", SqlParam::Bool(false))]),
		K::DatabaseRolesFolder => p(sql!("principals"), "@roles bit", vec![("roles", SqlParam::Bool(true))]),
		K::SchemasFolder => p(sql!("schemas"), "", vec![]),
		K::ColumnsFolder => p(sql!("columns"), "@object_id int", vec![object_id()]),
		K::KeysFolder => p(sql!("keys"), "@object_id int", vec![object_id()]),
		K::ConstraintsFolder => p(sql!("constraints"), "@object_id int", vec![object_id()]),
		K::TriggersFolder => p(sql!("triggers"), "@object_id int", vec![object_id()]),
		K::IndexesFolder => p(sql!("indexes"), "@object_id int", vec![object_id()]),
		K::StatisticsFolder => p(sql!("statistics"), "@object_id int", vec![object_id()]),
		K::ParametersFolder => p(sql!("parameters"), "@object_id int", vec![object_id()]),
		K::PublicationsFolder => p(sql!("publications"), "", vec![]),
		K::AvailabilityGroupsFolder => p(sql!("availability_groups"), "", vec![]),
		K::MessageTypesFolder => p(sql!("message_types"), "", vec![]),
		K::ContractsFolder => p(sql!("contracts"), "", vec![]),
		K::QueuesFolder => p(sql!("queues"), "", vec![]),
		K::BrokerServicesFolder => p(sql!("broker_services"), "", vec![]),
		K::FilegroupsFolder => p(sql!("filegroups"), "", vec![]),
		K::PartitionFunctionsFolder => p(sql!("partition_functions"), "", vec![]),
		K::PartitionSchemesFolder => p(sql!("partition_schemes"), "", vec![]),
		K::FullTextCatalogsFolder => p(sql!("fulltext_catalogs"), "", vec![]),
		K::AsymmetricKeysFolder => p(sql!("asymmetric_keys"), "", vec![]),
		K::CertificatesFolder => p(sql!("certificates"), "", vec![]),
		K::SymmetricKeysFolder => p(sql!("symmetric_keys"), "", vec![]),
		K::ScopedCredentialsFolder => p(sql!("scoped_credentials"), "", vec![]),
		_ => None,
	}
}

/// Runs `plan` inside `database` without changing the session's current database:
/// `EXEC [db].sys.sp_executesql @stmt, N'<declare>', @a = @a, …`.
fn in_database(database: &str, plan: &Plan) -> Result<String> {
	let db = quote_ident(database).map_err(|e| Error::Invalid(e.to_string()))?;
	let mut sql = format!("EXEC {db}.sys.sp_executesql @stmt, {}", quote_string(plan.declare));
	for (name, _) in &plan.params {
		let _ = write!(sql, ", @{name} = @{name}");
	}
	sql.push(';');
	Ok(sql)
}

/// Builds SQL completion metadata from the three result sets of `intellisense/database.sql`.
fn assemble(database: &str, sets: &[Rows]) -> DatabaseMetadata {
	let text = |rows: &Rows, row: &[ssmw_application::ports::Value], name: &str| {
		rows
			.column(name)
			.and_then(|i| row[i].as_str())
			.unwrap_or_default()
			.to_owned()
	};
	let int = |rows: &Rows, row: &[ssmw_application::ports::Value], name: &str| {
		rows.column(name).and_then(|i| row[i].as_i64()).unwrap_or_default()
	};
	let mut meta = DatabaseMetadata {
		database: database.to_owned(),
		..DatabaseMetadata::default()
	};
	let (schemas, objects, columns, parameters) = match sets {
		[s, o, c, p] => (s, o, c, Some(p)),
		[s, o, c] => (s, o, c, None),
		_ => return meta,
	};
	meta.schemas = schemas.rows.iter().map(|r| text(schemas, r, "schema_name")).collect();
	let mut index = std::collections::HashMap::new();
	for row in objects.rows.iter().take(MAX_OBJECTS) {
		let Some(kind) = ObjectType::from_code(&text(objects, row, "type")) else {
			continue;
		};
		index.insert(int(objects, row, "object_id"), meta.objects.len());
		meta.objects.push(DbObject {
			schema: text(objects, row, "schema_name"),
			name: text(objects, row, "name"),
			kind,
			columns: Vec::new(),
			parameters: Vec::new(),
		});
	}
	for row in parameters.iter().flat_map(|p| p.rows.iter().take(MAX_COLUMNS)) {
		let p = parameters.expect("rows come from it");
		if let Some(&i) = index.get(&int(p, row, "object_id")) {
			meta.objects[i].parameters.push(DbParameter {
				name: text(p, row, "name"),
				type_name: text(p, row, "type_name"),
				output: p.column("is_output").and_then(|i| row[i].as_bool()).unwrap_or(false),
			});
		}
	}
	for row in columns.rows.iter().take(MAX_COLUMNS) {
		let hidden = columns
			.column("is_hidden")
			.and_then(|i| row[i].as_bool())
			.unwrap_or(false);
		let Some(name) = usable_column(&text(columns, row, "name"), hidden) else {
			continue;
		};
		if let Some(&i) = index.get(&int(columns, row, "object_id")) {
			// A view over two node tables has two `$node_id_…` columns: one `$node_id`.
			if meta.objects[i].columns.iter().any(|c| c.name == name) {
				continue;
			}
			meta.objects[i].columns.push(DbColumn {
				name,
				type_name: text(columns, row, "type_name"),
				nullable: columns
					.column("is_nullable")
					.and_then(|i| row[i].as_bool())
					.unwrap_or(true),
			});
		}
	}
	// The query returns one row over each cap when there is more.
	meta.truncated = objects.rows.len() > MAX_OBJECTS || columns.rows.len() > MAX_COLUMNS;
	meta
}

/// Reads one kind of object's catalog rows.
type FactsReader = fn(&[Rows]) -> Option<ScriptFacts>;

/// Most rows a Script As query reads (a wide table's sparse columns).
const MAX_SCRIPT_ROWS: usize = 32_768;

/// What Script As needs of an object SSMW scripts on the server: its catalog rows.
async fn script_facts(session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Option<ScriptFacts>> {
	use ObjectKind as K;
	let name = node
		.name
		.clone()
		.ok_or_else(|| Error::Invalid("node has no name".into()))?;
	let schema = node.schema.clone().unwrap_or_default();
	let (sql, server, parse): (&'static str, bool, FactsReader) = match node.kind {
		K::Login => (include_str!("../sql/script/login.sql"), true, |s| {
			first_row(s).and_then(login_row).map(ScriptFacts::Login)
		}),
		K::ServerRole => (include_str!("../sql/script/server_role.sql"), true, |s| {
			first_row(s).and_then(|r| role_row(r, true))
		}),
		K::Job => (include_str!("../sql/script/job.sql"), true, |s| {
			job_facts(s).map(ScriptFacts::Job)
		}),
		K::User => (include_str!("../sql/script/user.sql"), false, |s| {
			first_row(s).and_then(user_row).map(ScriptFacts::User)
		}),
		K::DatabaseRole => (include_str!("../sql/script/role.sql"), false, |s| {
			first_row(s).and_then(|r| role_row(r, false))
		}),
		K::Schema => (include_str!("../sql/script/schema.sql"), false, |s| {
			first_row(s).and_then(schema_row)
		}),
		K::Synonym => (include_str!("../sql/script/synonym.sql"), false, |s| {
			first_row(s).and_then(synonym_row)
		}),
		K::Sequence => (include_str!("../sql/script/sequence.sql"), false, |s| {
			first_row(s).and_then(sequence_row)
		}),
		K::Type => (include_str!("../sql/script/type.sql"), false, type_facts),
		K::Table | K::View => (include_str!("../sql/script/columns.sql"), false, columns_facts),
		K::StoredProcedure => (include_str!("../sql/script/parameters.sql"), false, procedure_facts),
		_ => {
			return Err(Error::Invalid(
				"SSMW doesn't script this kind of object on the server".into(),
			));
		}
	};
	let mut params = vec![("name", SqlParam::Text(name))];
	if sql.contains("@schema") {
		params.push(("schema", SqlParam::Text(schema)));
	}
	let sets = if server {
		// Server scope: any session will do.
		session.query(sql, &params, MAX_SCRIPT_ROWS).await?
	} else {
		let database = node
			.database
			.as_deref()
			.ok_or_else(|| Error::Invalid("node has no database".into()))?;
		let declare = if sql.contains("@schema") {
			"@name sysname, @schema sysname"
		} else {
			"@name sysname"
		};
		read_in_database(session, database, &Plan { sql, declare, params }, MAX_SCRIPT_ROWS).await?
	};
	Ok(parse(&sets))
}

/// Every row of one result set.
fn rows_of(sets: &[Rows], i: usize) -> impl Iterator<Item = Row<'_>> {
	sets
		.get(i)
		.into_iter()
		.flat_map(|set| set.rows.iter().map(move |r| Row(set, r)))
}

/// A table's or view's columns from `script/columns.sql`.
fn columns_facts(sets: &[Rows]) -> Option<ScriptFacts> {
	let first = first_row(sets)?;
	let columns = rows_of(sets, 1)
		.map(|r| {
			Some(ScriptColumn {
				name: r.text("name")?,
				type_sql: r.text("type_sql")?,
				writable: r.flag("writable"),
				pseudo: r.flag("pseudo"),
			})
		})
		.collect::<Option<Vec<_>>>()?;
	Some(ScriptFacts::Columns(ColumnsDefinition {
		schema: first.text("schema_name")?,
		name: first.text("name")?,
		append_only: first.flag("append_only"),
		columns,
	}))
}

/// A procedure and its parameters from `script/parameters.sql`.
fn procedure_facts(sets: &[Rows]) -> Option<ScriptFacts> {
	let procedure = first_row(sets)?;
	let defaults = procedure
		.text("definition")
		.and_then(|d| ssmw_tsql::parameter_defaults(&d))
		.unwrap_or_default();
	let parameters = rows_of(sets, 1)
		.map(|r| {
			let name = r.text("name")?;
			Some(ProcedureParameter {
				default_sql: defaults
					.iter()
					.find(|(n, _)| n.eq_ignore_ascii_case(&name))
					.map(|(_, value)| value.clone()),
				name,
				type_sql: r.text("type_sql")?,
				output: r.flag("output"),
				table_type: r.flag("table_type"),
			})
		})
		.collect::<Option<Vec<_>>>()?;
	Some(ScriptFacts::Procedure(ProcedureDefinition {
		schema: procedure.text("schema_name")?,
		name: procedure.text("name")?,
		parameters,
	}))
}

/// A job from `script/job.sql`'s three result sets: the job, its steps, its schedules.
fn job_facts(sets: &[Rows]) -> Option<JobDefinition> {
	let job = first_row(sets)?;
	let steps = rows_of(sets, 1).map(job_step).collect::<Option<Vec<_>>>()?;
	let schedules = rows_of(sets, 2).map(job_schedule).collect::<Option<Vec<_>>>()?;
	Some(JobDefinition {
		job_id: job.text("job_id"),
		version: int32(job, "version_number").unwrap_or_default(),
		name: job.text("name")?,
		enabled: job.flag("enabled"),
		description: job.text("description"),
		category: job.text("category"),
		owner: job.text("owner"),
		notify: JobNotify {
			eventlog: int32(job, "notify_level_eventlog")?,
			email: int32(job, "notify_level_email")?,
			page: int32(job, "notify_level_page")?,
			email_operator: job.text("email_operator"),
			page_operator: job.text("page_operator"),
		},
		delete_level: int32(job, "delete_level")?,
		start_step_id: int32(job, "start_step_id")?,
		on_local_server: job.flag("on_local_server"),
		multi_server: job.flag("multi_server"),
		steps,
		schedules,
	})
}

fn int32(row: Row<'_>, name: &str) -> Option<i32> {
	int_of(row, name).and_then(|n| i32::try_from(n).ok())
}

fn job_step(row: Row<'_>) -> Option<JobStep> {
	Some(JobStep {
		id: int32(row, "step_id")?,
		name: row.text("step_name")?,
		subsystem: row.text("subsystem")?,
		command: row.text("command"),
		success_code: int32(row, "cmdexec_success_code")?,
		on_success_action: int32(row, "on_success_action")?,
		on_success_step: int32(row, "on_success_step_id")?,
		on_fail_action: int32(row, "on_fail_action")?,
		on_fail_step: int32(row, "on_fail_step_id")?,
		retry_attempts: int32(row, "retry_attempts")?,
		retry_interval: int32(row, "retry_interval")?,
		os_run_priority: int32(row, "os_run_priority")?,
		database: row.text("database_name"),
		database_user: row.text("database_user_name"),
		output_file: row.text("output_file_name"),
		flags: int32(row, "flags")?,
		proxy: row.text("proxy"),
		server: row.text("server"),
	})
}

fn job_schedule(row: Row<'_>) -> Option<JobSchedule> {
	Some(JobSchedule {
		id: int32(row, "schedule_id").unwrap_or_default(),
		job_count: int32(row, "job_count").unwrap_or(1),
		version: int32(row, "schedule_version").unwrap_or_default(),
		name: row.text("name")?,
		enabled: row.flag("enabled"),
		freq_type: int32(row, "freq_type")?,
		freq_interval: int32(row, "freq_interval")?,
		freq_subday_type: int32(row, "freq_subday_type")?,
		freq_subday_interval: int32(row, "freq_subday_interval")?,
		freq_relative_interval: int32(row, "freq_relative_interval")?,
		freq_recurrence_factor: int32(row, "freq_recurrence_factor")?,
		active_start_date: int32(row, "active_start_date")?,
		active_end_date: int32(row, "active_end_date")?,
		active_start_time: int32(row, "active_start_time")?,
		active_end_time: int32(row, "active_end_time")?,
		uid: row.text("schedule_uid")?,
	})
}

fn role_row(row: Row<'_>, server: bool) -> Option<ScriptFacts> {
	Some(ScriptFacts::Role(RoleDefinition {
		name: row.text("name")?,
		owner: row.text("owner"),
		server,
		built_in: row.flag("built_in"),
	}))
}

fn schema_row(row: Row<'_>) -> Option<ScriptFacts> {
	Some(ScriptFacts::Schema(SchemaDefinition {
		name: row.text("name")?,
		owner: row.text("owner"),
		built_in: row.flag("built_in"),
	}))
}

fn synonym_row(row: Row<'_>) -> Option<ScriptFacts> {
	let parts = ["part_server", "part_database", "part_schema", "part_object"].map(|c| row.text(c));
	// From the outermost part given down to the object; left-out parts in between stay empty (`db..object`). None
	// read (PARSENAME takes 128 characters on older versions): an empty target, which the script refuses.
	let first = parts.iter().position(Option::is_some).unwrap_or(parts.len());
	Some(ScriptFacts::Synonym(SynonymDefinition {
		schema: row.text("schema_name")?,
		name: row.text("name")?,
		target: parts[first..].iter().map(|p| p.clone().unwrap_or_default()).collect(),
	}))
}

fn int_of(row: Row<'_>, name: &str) -> Option<i64> {
	row.0.column(name).and_then(|i| row.1[i].as_i64())
}

fn sequence_row(row: Row<'_>) -> Option<ScriptFacts> {
	let type_name = row.text("type_name")?;
	let type_sql = if row.flag("user_type") {
		format!(
			"{}.{}",
			quote_ident(&row.text("type_schema")?).ok()?,
			quote_ident(&type_name).ok()?
		)
	} else if matches!(type_name.as_str(), "decimal" | "numeric") {
		format!("{type_name}({}, {})", int_of(row, "precision")?, int_of(row, "scale")?)
	} else {
		type_name
	};
	let cache = row
		.flag("is_cached")
		.then(|| int_of(row, "cache_size").map(|n| n.to_string()));
	Some(ScriptFacts::Sequence(SequenceDefinition {
		schema: row.text("schema_name")?,
		name: row.text("name")?,
		type_sql,
		start: row.text("start_value")?,
		increment: row.text("increment")?,
		minimum: row.text("minimum_value")?,
		maximum: row.text("maximum_value")?,
		cycle: row.flag("is_cycling"),
		cache,
	}))
}

fn type_facts(sets: &[Rows]) -> Option<ScriptFacts> {
	let row = first_row(sets)?;
	let is_table = row.flag("is_table_type");
	let unsupported = if is_table {
		row.text("unsupported")
	} else if row.flag("is_assembly_type") {
		Some("CLR types (they come from an assembly)".to_owned())
	} else if row.flag("bound") {
		Some("types with a bound default or rule (sp_bindefault / sp_bindrule)".to_owned())
	} else {
		None
	};
	let table = (is_table && unsupported.is_none())
		.then(|| Box::new(table::assemble_type(row.flag("is_memory_optimized"), &sets[1..])));
	let base = row
		.text("base_name")
		.filter(|_| !is_table && unsupported.is_none())
		.map(|b| {
			let length = int_of(row, "max_length").unwrap_or_default();
			let size = |n: i64| if length == -1 { "max".to_owned() } else { n.to_string() };
			match b.as_str() {
				"varchar" | "char" | "varbinary" | "binary" => format!("{b}({})", size(length)),
				"nvarchar" | "nchar" => format!("{b}({})", size(length / 2)),
				"decimal" | "numeric" => format!(
					"{b}({}, {})",
					int_of(row, "precision").unwrap_or_default(),
					int_of(row, "scale").unwrap_or_default()
				),
				"datetime2" | "time" | "datetimeoffset" => format!("{b}({})", int_of(row, "scale").unwrap_or_default()),
				"float" => format!("{b}({})", int_of(row, "precision").unwrap_or(53)),
				_ => b,
			}
		});
	Some(ScriptFacts::Type(TypeDefinition {
		schema: row.text("schema_name")?,
		name: row.text("name")?,
		base,
		nullable: row.flag("is_nullable"),
		table,
		unsupported,
	}))
}

/// The first row of the first result set, with its column names.
fn first_row(sets: &[Rows]) -> Option<Row<'_>> {
	let rows = sets.first()?;
	Some(Row(rows, rows.rows.first()?))
}

/// One catalog row, read by column name.
#[derive(Clone, Copy)]
struct Row<'a>(&'a Rows, &'a [ssmw_application::ports::Value]);

impl Row<'_> {
	fn text(&self, name: &str) -> Option<String> {
		Some(self.1[self.0.column(name)?].as_str()?.to_owned()).filter(|s| !s.is_empty())
	}

	fn flag(&self, name: &str) -> bool {
		self.maybe(name).unwrap_or(false)
	}

	/// A bit that may be NULL.
	fn maybe(&self, name: &str) -> Option<bool> {
		self.0.column(name).and_then(|i| self.1[i].as_bool())
	}
}

fn login_row(row: Row<'_>) -> Option<LoginDefinition> {
	Some(LoginDefinition {
		name: row.text("name")?,
		kind: PrincipalType::from_code(&row.text("type")?)?,
		default_database: row.text("default_database"),
		default_language: row.text("default_language"),
		check_policy: row.flag("check_policy"),
		check_expiration: row.flag("check_expiration"),
		disabled: row.flag("is_disabled"),
		mapped_to: row.text("mapped_to"),
		built_in: row.flag("built_in"),
	})
}

fn user_row(row: Row<'_>) -> Option<UserDefinition> {
	let authentication = match row.0.column("authentication_type").and_then(|i| row.1[i].as_i64()) {
		Some(1) => UserAuthentication::Instance,
		Some(2) => UserAuthentication::Database,
		Some(3) => UserAuthentication::Windows,
		Some(4) => UserAuthentication::External,
		_ => UserAuthentication::None,
	};
	Some(UserDefinition {
		name: row.text("name")?,
		kind: PrincipalType::from_code(&row.text("type")?)?,
		authentication,
		login: row.text("login_name"),
		default_schema: row.text("default_schema"),
		default_language: row.text("default_language"),
		mapped_to: row.text("mapped_to"),
		built_in: row.flag("built_in"),
	})
}

/// A column's name as a script writes it. Graph tables (SQL Server 2017+), and views and functions over them, carry
/// internal columns named `<name>_<32 hex>` (`graph_id_…`, `from_id_…`, `obj_id_…`: not usable — left out; hidden, but
/// SQL Server 2019 doesn't say so for a view's)
/// and `$node_id_<hex>`, `$edge_id_<hex>`, `$from_id_<hex>`, `$to_id_<hex>` (used through the pseudo columns
/// `$node_id`, …). Other hidden columns — temporal `HIDDEN` periods, ledger columns — can be named in a query and stay.
fn usable_column(name: &str, hidden: bool) -> Option<String> {
	const PSEUDO: [&str; 4] = ["$node_id", "$edge_id", "$from_id", "$to_id"];
	const INTERNAL: [&str; 6] = ["graph_id", "obj_id", "from_id", "from_obj_id", "to_id", "to_obj_id"];
	let graph = name
		.rsplit_once('_')
		// SQL Server writes them in capitals.
		.filter(|(_, hex)| hex.len() == 32 && hex.chars().all(|c| matches!(c, '0'..='9' | 'A'..='F')))
		.map(|(prefix, _)| prefix);
	match graph {
		Some(prefix) if INTERNAL.contains(&prefix) => None,
		Some(prefix) if hidden && prefix.chars().all(|c| c.is_ascii_lowercase() || c == '_') => None,
		Some(prefix) if PSEUDO.contains(&prefix) => Some(prefix.to_owned()),
		_ => Some(name.to_owned()),
	}
}

fn cell_text(rows: &Rows, row: &[ssmw_application::ports::Value], name: &str) -> String {
	rows
		.column(name)
		.and_then(|i| row[i].as_str())
		.unwrap_or_default()
		.to_owned()
}

fn cell_int(rows: &Rows, row: &[ssmw_application::ports::Value], name: &str) -> i64 {
	rows.column(name).and_then(|i| row[i].as_i64()).unwrap_or_default()
}

fn cell_bool(rows: &Rows, row: &[ssmw_application::ports::Value], name: &str) -> bool {
	rows.column(name).and_then(|i| row[i].as_bool()).unwrap_or_default()
}

/// `msdb.dbo.backupset.type` in words.
fn kind_label(code: &str) -> &'static str {
	match code {
		"D" => "Full",
		"I" => "Differential",
		"L" => "Transaction log",
		"F" => "File or filegroup",
		"G" => "Differential file",
		"P" => "Partial",
		"Q" => "Differential partial",
		_ => "Other",
	}
}

/// `yyyy-mm-dd hh:mm:ss` (drops fractions) so times compare as text.
fn seconds(s: &str) -> String {
	s.chars().take(19).collect()
}

/// What a set belongs to: a differential, the one backup it is based on (none when a file backup in between gave some
/// files another base); a log backup, the last full backup.
fn base_lsn(kind: BackupType, differential_base: String, database_backup: String) -> String {
	if kind == BackupType::Differential {
		differential_base
	} else {
		database_backup
	}
}

/// `RESTORE HEADERONLY | FILELISTONLY FROM DISK = @f0, DISK = @f1 … [WITH FILE = @position]` with every path a
/// parameter (RESTORE accepts variables for devices), so no path text is ever spliced into SQL.
fn from_media(
	statement: &str,
	files: &[String],
	url: bool,
	position: Option<u32>,
) -> Result<(String, Vec<(String, SqlParam)>)> {
	if files.is_empty() || files.len() > 64 {
		return Err(Error::Invalid("give 1 to 64 backup files".into()));
	}
	let kind = if url { "URL" } else { "DISK" };
	let mut params: Vec<(String, SqlParam)> = Vec::new();
	let devices: Vec<String> = files
		.iter()
		.enumerate()
		.map(|(i, f)| {
			params.push((format!("f{i}"), SqlParam::Text(f.clone())));
			format!("{kind} = @f{i}")
		})
		.collect();
	let mut sql = format!("SET LOCK_TIMEOUT 5000;\n{statement} FROM {}", devices.join(", "));
	if let Some(p) = position {
		params.push(("position".into(), SqlParam::Int(i64::from(p))));
		sql.push_str(" WITH FILE = @position");
	}
	sql.push(';');
	Ok((sql, params))
}

/// Runs `plan` in `database`: directly when that is the session's database, otherwise through the
/// `[db].sys.sp_executesql` hop (which Azure SQL Database refuses with 40515 for other databases).
async fn run_in_database(
	session: &mut dyn SqlSession,
	database: &str,
	plan: &Plan,
	max_rows: usize,
) -> Result<Vec<Rows>> {
	let params: Vec<(&str, SqlParam)> = plan.params.iter().map(|(n, v)| (*n, v.clone())).collect();
	// Exact: a case-sensitive server may have both Shop and shop.
	if session.database() == database {
		return session.query(plan.sql, &params, max_rows).await;
	}
	let batch = in_database(database, plan)?;
	let mut hop: Vec<(&str, SqlParam)> = vec![("stmt", SqlParam::Text(plan.sql.to_owned()))];
	hop.extend(params);
	session.query(&batch, &hop, max_rows).await
}

/// How often a read is tried when SQL Server picks it as the victim of a deadlock.
const READ_TRIES: u32 = 3;

/// Whether to read again after `result`: the catalog is locked for a moment by whoever changes it.
fn reads_again<T>(result: &Result<T>, tried: u32) -> bool {
	tried < READ_TRIES && matches!(result, Err(Error::Sql { number: 1205, .. }))
}

/// [`run_in_database`] for what only reads: tried again after a deadlock.
async fn read_in_database(
	session: &mut dyn SqlSession,
	database: &str,
	plan: &Plan,
	max_rows: usize,
) -> Result<Vec<Rows>> {
	let mut tried = 1;
	loop {
		let result = run_in_database(session, database, plan, max_rows).await;
		if !reads_again(&result, tried) {
			return result;
		}
		tried += 1;
	}
}

/// SQL Server errors that just mean "you can't see this" — the folder shows empty instead of failing.
fn is_permission_error(err: &Error) -> bool {
	matches!(
		err,
		Error::Sql {
			number: 229 | 262 | 297 | 300 | 916 | 15_247 | 40_515,
			..
		}
	)
}

fn state(code: Option<i64>) -> NodeState {
	match code {
		Some(1) => NodeState::Disabled,
		Some(2) => NodeState::Offline,
		Some(3) => NodeState::Restoring,
		Some(4) => NodeState::ReadOnly,
		Some(5) => NodeState::SingleUser,
		_ => NodeState::Normal,
	}
}

fn nodes(folder: &ObjectRef, kind: ObjectKind, scope: Scope, rows: &Rows) -> Vec<ObjectNode> {
	let col = |name| rows.column(name);
	let (size_i, rows_i) = (col("size_kb"), col("row_count"));
	let (name_i, schema_i, id_i, detail_i, state_i) = (
		col("name"),
		col("schema_name"),
		col("object_id"),
		col("detail"),
		col("state"),
	);
	rows
		.rows
		.iter()
		.filter_map(|row| {
			let get = |i: Option<usize>| i.and_then(|i| row.get(i));
			let amount = |i| {
				get(i)
					.and_then(ssmw_application::ports::Value::as_i64)
					.and_then(|n| u64::try_from(n).ok())
			};
			let name = get(name_i)?.as_str()?.to_owned();
			let schema = get(schema_i).and_then(|v| v.as_str()).map(str::to_owned);
			let row_id = get(id_i).and_then(ssmw_application::ports::Value::as_i64);
			let label = schema.as_ref().map_or_else(|| name.clone(), |s| format!("{s}.{name}"));
			let reference = match scope {
				Scope::Object => ObjectRef {
					kind,
					child: Some(name),
					..folder.clone()
				},
				Scope::Database => ObjectRef {
					kind,
					schema,
					name: Some(name),
					child: None,
					object_id: row_id,
					..folder.clone()
				},
				Scope::Server if kind == ObjectKind::Database => ObjectRef {
					kind,
					database: Some(name.clone()),
					schema: None,
					name: Some(name),
					child: None,
					object_id: row_id,
				},
				Scope::Server => ObjectRef {
					kind,
					name: Some(name),
					object_id: row_id,
					..ObjectRef::server()
				},
			};
			Some(ObjectNode {
				reference,
				label,
				detail: get(detail_i).and_then(|v| v.as_str()).map(str::to_owned),
				measure: amount(size_i)
					.map(Measure::Kilobytes)
					.or_else(|| amount(rows_i).map(Measure::Rows)),
				expandable: kind.expandable(),
				state: state(get(state_i).and_then(ssmw_application::ports::Value::as_i64)),
			})
		})
		.collect()
}

/// Says of a T-SQL module's parameters which have a default, as SSMS does.
fn mark_defaults(parameters: &mut [ObjectNode], definition: &str) {
	let Some(defaults) = ssmw_tsql::parameter_defaults(definition) else {
		return;
	};
	for node in parameters {
		// `Returns` is no parameter.
		if !node.label.starts_with('@') {
			continue;
		}
		let has = defaults.iter().any(|(name, _)| name.eq_ignore_ascii_case(&node.label));
		if let Some(rest) = node.detail.as_deref().and_then(|d| d.strip_suffix(')')) {
			node.detail = Some(format!("{rest}, {})", if has { "Default" } else { "No default" }));
		}
	}
}

/// Object Explorer listings for SQL Server and Azure SQL.
#[derive(Debug, Clone, Copy, Default)]
pub struct MssqlBrowser;

#[async_trait]
impl ObjectBrowser for MssqlBrowser {
	async fn list(&self, session: &mut dyn SqlSession, folder: &ObjectRef) -> Result<Vec<ObjectNode>> {
		let (Some((kind, scope)), Some(plan)) = (folder.kind.listing(), plan(folder)) else {
			return Ok(Vec::new());
		};
		let result = match scope {
			Scope::Server => {
				let params: Vec<(&str, SqlParam)> = plan.params.iter().map(|(n, v)| (*n, v.clone())).collect();
				let mut tried = 1;
				loop {
					let result = session.query(plan.sql, &params, MAX_NODES).await;
					if !reads_again(&result, tried) {
						break result;
					}
					tried += 1;
				}
			}
			Scope::Database | Scope::Object => {
				let database = folder
					.database
					.as_deref()
					.ok_or_else(|| Error::Invalid("node has no database".into()))?;
				read_in_database(session, database, &plan, MAX_NODES).await
			}
		};
		match result {
			Ok(sets) => {
				let mut found = sets
					.first()
					.map(|rows| nodes(folder, kind, scope, rows))
					.unwrap_or_default();
				if kind == ObjectKind::Parameter
					&& let Some(definition) = rows_of(&sets, 1).next().and_then(|r| r.text("definition"))
				{
					mark_defaults(&mut found, &definition);
				}
				Ok(found)
			}
			Err(err) if is_permission_error(&err) => Ok(Vec::new()),
			Err(err) => Err(err),
		}
	}

	async fn find(&self, session: &mut dyn SqlSession, text: &str, cap: usize) -> Result<(Vec<ObjectNode>, bool)> {
		let sets = session
			.query(
				include_str!("../sql/explorer/find.sql"),
				&[
					("text", SqlParam::Text(text.to_owned())),
					("cap", SqlParam::Int(i64::try_from(cap).unwrap_or(i64::MAX))),
				],
				cap + 1,
			)
			.await?;
		let Some(rows) = sets.first() else {
			return Ok((Vec::new(), false));
		};
		let more = rows.rows.len() > cap;
		let found = rows
			.rows
			.iter()
			.take(cap)
			.filter_map(|r| {
				let kind = ObjectKind::from_object_type(&cell_text(rows, r, "type"))?;
				let (database, schema, name) = (
					cell_text(rows, r, "database_name"),
					cell_text(rows, r, "schema_name"),
					cell_text(rows, r, "name"),
				);
				Some(ObjectNode {
					label: format!("{schema}.{name}"),
					detail: Some(database.clone()),
					measure: None,
					expandable: kind.expandable(),
					state: NodeState::Normal,
					reference: ObjectRef {
						kind,
						database: Some(database),
						schema: Some(schema),
						name: Some(name),
						child: None,
						object_id: Some(cell_int(rows, r, "object_id")),
					},
				})
			})
			.collect();
		Ok((found, more))
	}

	async fn properties(&self, session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Vec<(String, String)>> {
		match properties(session, node).await {
			Err(err) if is_permission_error(&err) => Ok(Vec::new()),
			other => other,
		}
	}

	async fn metadata(&self, session: &mut dyn SqlSession, database: &str) -> Result<DatabaseMetadata> {
		let plan = Plan {
			sql: include_str!("../sql/intellisense/database.sql"),
			declare: "",
			params: Vec::new(),
		};
		// The version first: a change while the metadata loads shows as a newer version on the next check. Without
		// one (e.g. it waited too long behind DDL) the next check simply reloads.
		let version = self.metadata_version(session, database).await.unwrap_or_default();
		let sets = read_in_database(session, database, &plan, MAX_COLUMNS + 1).await?;
		// Server-wide, on its own: completion works without it when it fails.
		let databases = session
			.query(include_str!("../sql/intellisense/databases.sql"), &[], MAX_DATABASES)
			.await
			.ok()
			.and_then(|sets| sets.into_iter().next())
			.map(|rows| {
				rows
					.rows
					.iter()
					.filter_map(|r| r.first()?.as_str().map(str::to_owned))
					.collect()
			})
			.unwrap_or_default();
		Ok(DatabaseMetadata {
			version,
			databases,
			..assemble(database, &sets)
		})
	}

	async fn metadata_version(&self, session: &mut dyn SqlSession, database: &str) -> Result<String> {
		let plan = Plan {
			sql: include_str!("../sql/intellisense/version.sql"),
			declare: "",
			params: Vec::new(),
		};
		let sets = read_in_database(session, database, &plan, 1).await?;
		Ok(
			sets
				.first()
				.and_then(|rows| Some(rows.rows.first()?.first()?.as_str()?.to_owned()))
				.unwrap_or_default(),
		)
	}

	async fn table_definition(&self, session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Option<TableDefinition>> {
		let (Some(database), Some(name)) = (node.database.as_deref(), node.name.as_deref()) else {
			return Err(Error::Invalid("node has no table".into()));
		};
		let schema = node
			.schema
			.clone()
			.filter(|s| !s.is_empty())
			.ok_or_else(|| Error::Invalid("node has no schema".into()))?;
		let plan = Plan {
			sql: include_str!("../sql/script/table_definition.sql"),
			declare: "@schema sysname, @name sysname",
			params: vec![
				("schema", SqlParam::Text(schema.clone())),
				("name", SqlParam::Text(name.to_owned())),
			],
		};
		let sets = read_in_database(session, database, &plan, TABLE_ROW_CAP).await?;
		Ok(table::assemble(schema, name.to_owned(), &sets))
	}

	async fn outline(&self, session: &mut dyn SqlSession, database: &str) -> Result<ssmw_domain::outline::Outline> {
		let plan = Plan {
			sql: include_str!("../sql/script/outline.sql"),
			declare: "",
			params: Vec::new(),
		};
		let sets = read_in_database(session, database, &plan, outline::MAX_PARTS + 1).await?;
		Ok(outline::assemble(database, &sets))
	}

	async fn diagram(&self, session: &mut dyn SqlSession, database: &str) -> Result<ssmw_domain::diagram::Diagram> {
		let plan = Plan {
			sql: include_str!("../sql/script/diagram.sql"),
			declare: "",
			params: Vec::new(),
		};
		let sets = read_in_database(session, database, &plan, diagram::MOST + 1).await?;
		Ok(diagram::assemble(&sets))
	}

	async fn table_form(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		schema: &str,
		name: Option<&str>,
	) -> Result<ssmw_domain::design::TableForm> {
		let table = match name {
			Some(name) => {
				let node = ObjectRef {
					database: Some(database.to_owned()),
					schema: Some(schema.to_owned()),
					name: Some(name.to_owned()),
					..ObjectRef::server().with_kind(ObjectKind::Table)
				};
				self.table_definition(session, &node).await?
			}
			None => None,
		};
		let plan = Plan {
			sql: include_str!("../sql/script/table_design.sql"),
			declare: "@schema sysname, @name sysname",
			params: vec![
				("schema", SqlParam::Text(schema.to_owned())),
				("name", name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()))),
			],
		};
		let sets = read_in_database(session, database, &plan, TABLE_ROW_CAP).await?;
		Ok(table::form(table, &sets))
	}

	async fn definition(&self, session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Option<ModuleDefinition>> {
		let database_trigger = node.kind == ObjectKind::DatabaseTrigger;
		// DML triggers sit under their table: the trigger is the child, in the table's schema.
		let name = match node.kind {
			ObjectKind::Trigger => node.child.as_deref(),
			_ => node.name.as_deref(),
		}
		.ok_or_else(|| Error::Invalid("node has no name".into()))?;
		let database = node
			.database
			.as_deref()
			.ok_or_else(|| Error::Invalid("node has no database".into()))?;
		let plan = Plan {
			sql: include_str!("../sql/script/module_definition.sql"),
			declare: "@schema sysname, @name sysname, @database_trigger bit",
			params: vec![
				("schema", SqlParam::Text(node.schema.clone().unwrap_or_default())),
				("name", SqlParam::Text(name.to_owned())),
				("database_trigger", SqlParam::Bool(database_trigger)),
			],
		};
		let sets = read_in_database(session, database, &plan, 1).await?;
		let Some(rows) = sets.first() else {
			return Ok(None);
		};
		Ok(rows.rows.first().map(|row| {
			let flag = |name: &str, default: bool| rows.column(name).and_then(|i| row[i].as_bool()).unwrap_or(default);
			let text = |name: &str| rows.column(name).and_then(|i| row[i].as_str()).map(str::to_owned);
			ModuleDefinition {
				definition: text("definition"),
				ansi_nulls: flag("uses_ansi_nulls", true),
				quoted_identifier: flag("uses_quoted_identifier", true),
				clr: flag("is_clr", false),
				disabled: flag("is_disabled", false),
				parent: text("parent_schema").zip(text("parent_name")),
			}
		}))
	}

	async fn script_facts(&self, session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Option<ScriptFacts>> {
		script_facts(session, node).await
	}

	async fn edit_rows(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		schema: &str,
		table: &str,
		top: u32,
	) -> Result<ssmw_domain::edit::EditTable> {
		let plan = Plan {
			sql: include_str!("../sql/edit/rows.sql"),
			declare: "@schema sysname, @table sysname, @top int",
			params: vec![
				("schema", SqlParam::Text(schema.to_owned())),
				("table", SqlParam::Text(table.to_owned())),
				("top", SqlParam::Int(i64::from(top))),
			],
		};
		let sets = read_in_database(session, database, &plan, usize::try_from(top).unwrap_or(usize::MAX)).await?;
		Ok(edit::table(&sets))
	}

	async fn result_source(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		statement: &str,
	) -> Result<Option<ssmw_domain::edit::ResultSource>> {
		let plan = Plan {
			sql: include_str!("../sql/edit/result_source.sql"),
			declare: "@tsql nvarchar(max)",
			params: vec![("tsql", SqlParam::Text(statement.to_owned()))],
		};
		let sets = read_in_database(session, database, &plan, 4096).await?;
		let Some(described) = sets.first().and_then(|rows| edit::described(rows, database)) else {
			return Ok(None);
		};
		// Edit Top N Rows' facts without rows (the row limit is per result set: it must not cut the columns).
		let plan = Plan {
			sql: include_str!("../sql/edit/rows.sql"),
			declare: "@schema sysname, @table sysname, @top int",
			params: vec![
				("schema", SqlParam::Text(described.schema.clone())),
				("table", SqlParam::Text(described.table.clone())),
				("top", SqlParam::Int(0)),
			],
		};
		// Not a user table after all (a table-valued function, an external table): view only.
		let sets = match read_in_database(session, &described.database, &plan, 4096).await {
			Err(Error::Sql { number: 50_000, .. }) => return Ok(None),
			other => other?,
		};
		Ok(Some(ssmw_domain::edit::ResultSource {
			info: edit::table(&sets),
			..described
		}))
	}
}

#[async_trait]
impl BackupCatalog for MssqlBrowser {
	async fn backup_history(&self, session: &mut dyn SqlSession, database: &str) -> Result<Vec<BackupSet>> {
		let sets = session
			.query(
				include_str!("../sql/backup/history.sql"),
				&[("database", SqlParam::Text(database.to_owned()))],
				5000,
			)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		Ok(
			rows
				.rows
				.iter()
				.filter_map(|row| {
					let text = |name: &str| cell_text(&rows, row, name);
					let (kind, coverage) = match text("type").as_str() {
						"D" => (BackupType::Full, Coverage::Database),
						"I" => (BackupType::Differential, Coverage::Database),
						"L" => (BackupType::Log, Coverage::Database),
						"F" => (BackupType::Full, Coverage::Files),
						"G" => (BackupType::Differential, Coverage::Files),
						"P" => (BackupType::Full, Coverage::Partial),
						"Q" => (BackupType::Differential, Coverage::Partial),
						_ => return None,
					};
					Some(BackupSet {
						files: text("files")
							.split('|')
							.filter(|f| !f.is_empty())
							.map(str::to_owned)
							.collect(),
						position: u32::try_from(cell_int(&rows, row, "position")).unwrap_or(1),
						kind,
						database: text("database_name"),
						name: text("name"),
						started: seconds(&text("started")),
						finished: seconds(&text("finished")),
						first_lsn: text("first_lsn"),
						last_lsn: text("last_lsn"),
						copy_only: cell_bool(&rows, row, "is_copy_only"),
						server: text("server_name"),
						checkpoint_lsn: text("checkpoint_lsn"),
						database_backup_lsn: base_lsn(kind, text("differential_base_lsn"), text("database_backup_lsn")),
						url: cell_bool(&rows, row, "is_url"),
						family_guid: text("family_guid"),
						first_fork: text("first_fork"),
						last_fork: text("last_fork"),
						has_checksums: cell_bool(&rows, row, "has_backup_checksums"),
						coverage,
					})
				})
				.collect(),
		)
	}

	async fn suspect_pages(&self, session: &mut dyn SqlSession, database: &str) -> Result<Vec<SuspectPage>> {
		let sets = session
			.query(
				include_str!("../sql/backup/suspect_pages.sql"),
				&[("database", SqlParam::Text(database.to_owned()))],
				1000,
			)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		let number = |row: &[Value], name: &str| u32::try_from(cell_int(&rows, row, name)).unwrap_or(0);
		Ok(
			rows
				.rows
				.iter()
				.map(|row| SuspectPage {
					page: PageId {
						file: number(row, "file_id"),
						page: number(row, "page_id"),
					},
					event: cell_text(&rows, row, "event"),
					errors: number(row, "error_count"),
					last_seen: seconds(&cell_text(&rows, row, "last_update_date")),
				})
				.collect(),
		)
	}

	async fn database_files(&self, session: &mut dyn SqlSession, database: &str) -> Result<DatabaseFiles> {
		let plan = Plan {
			sql: include_str!("../sql/backup/database_files.sql"),
			declare: "",
			params: vec![],
		};
		let sets = read_in_database(session, database, &plan, 32_767).await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(DatabaseFiles::default());
		};
		let text = |row: &[Value], name: &str| cell_text(&rows, row, name);
		Ok(DatabaseFiles {
			files: rows
				.rows
				.iter()
				.map(|row| BackupFile {
					logical_name: text(row, "logical_name"),
					physical_name: text(row, "physical_name"),
					kind: match cell_int(&rows, row, "kind") {
						0 => FileKind::Data,
						1 => FileKind::Log,
						_ => FileKind::Other,
					},
					file_id: u32::try_from(cell_int(&rows, row, "file_id")).unwrap_or(0),
					filegroup: text(row, "filegroup"),
					read_only: cell_bool(&rows, row, "read_only"),
					present: cell_bool(&rows, row, "online"),
				})
				.collect(),
			simple_recovery: rows
				.rows
				.first()
				.is_some_and(|row| text(row, "recovery_model") == "SIMPLE"),
			memory_optimized: rows
				.rows
				.iter()
				.find(|row| text(row, "filegroup_type") == "FX")
				.map(|row| text(row, "filegroup")),
		})
	}

	async fn log_marks(&self, session: &mut dyn SqlSession, database: &str) -> Result<Vec<LogMark>> {
		let sets = session
			.query(
				include_str!("../sql/backup/marks.sql"),
				&[("database", SqlParam::Text(database.to_owned()))],
				500,
			)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		let text = |row: &[Value], name: &str| cell_text(&rows, row, name);
		Ok(
			rows
				.rows
				.iter()
				.map(|row| LogMark {
					name: text(row, "mark_name"),
					description: text(row, "description"),
					login: text(row, "user_name"),
					lsn: text(row, "lsn"),
					time: text(row, "mark_time"),
				})
				.collect(),
		)
	}

	async fn media_labels(&self, session: &mut dyn SqlSession, files: &[String], url: bool) -> Result<Vec<MediaLabel>> {
		// One file at a time: for several, SQL Server describes only the first.
		let mut labels = Vec::with_capacity(files.len());
		for file in files {
			let (sql, params) = from_media("RESTORE LABELONLY", std::slice::from_ref(file), url, None)?;
			let params: Vec<(&str, SqlParam)> = params.iter().map(|(n, v)| (n.as_str(), v.clone())).collect();
			let sets = session.query(&sql, &params, 1).await?;
			let Some((rows, row)) = sets.first().and_then(|rows| Some((rows, rows.rows.first()?))) else {
				continue;
			};
			let text = |name: &str| cell_text(rows, row, name);
			let number = |name: &str| u32::try_from(cell_int(rows, row, name)).unwrap_or(1);
			labels.push(MediaLabel {
				file: file.clone(),
				name: text("MediaName"),
				description: text("MediaDescription"),
				software: text("SoftwareName"),
				written: seconds(&text("MediaDate")),
				media_set: text("MediaSetId"),
				part: number("FamilySequenceNumber"),
				parts: number("FamilyCount"),
				mirrors: number("MirrorCount"),
			});
		}
		Ok(labels)
	}

	async fn backup_operations(&self, session: &mut dyn SqlSession) -> Result<BackupActivity> {
		let sets = session
			.query(include_str!("../sql/backup/progress.sql"), &[], 1000)
			.await?;
		let mut sets = sets.into_iter();
		let (Some(perms), Some(rows)) = (sets.next(), sets.next()) else {
			return Err(Error::Internal("backup progress: unexpected results".into()));
		};
		let flag = |name: &str| perms.rows.first().is_some_and(|row| cell_bool(&perms, row, name));
		let operations = rows
			.rows
			.iter()
			.map(|row| BackupOperation {
				session_id: i32::try_from(cell_int(&rows, row, "session_id")).unwrap_or(0),
				command: cell_text(&rows, row, "command"),
				database: cell_text(&rows, row, "database_name"),
				permille: u16::try_from(cell_int(&rows, row, "permille").clamp(0, 1000)).unwrap_or(0),
				eta_seconds: rows
					.column("eta_seconds")
					.and_then(|i| row[i].as_i64())
					.and_then(|s| u64::try_from(s).ok()),
				started: cell_text(&rows, row, "started"),
				user_process: cell_bool(&rows, row, "user_process"),
				login: cell_text(&rows, row, "login_name"),
				host: cell_text(&rows, row, "host_name"),
				program: cell_text(&rows, row, "program_name"),
			})
			.collect();
		Ok(BackupActivity {
			operations,
			can_view_all: flag("can_view_all"),
			can_stop: flag("can_stop"),
		})
	}

	async fn stop_backup_operation(
		&self,
		session: &mut dyn SqlSession,
		session_id: i32,
		started: &str,
	) -> Result<StopOutcome> {
		let sets = session
			.query(
				include_str!("../sql/backup/stop.sql"),
				&[
					("session_id", SqlParam::Int(i64::from(session_id))),
					("started", SqlParam::Text(started.to_owned())),
				],
				1,
			)
			.await?;
		let outcome = sets
			.first()
			.and_then(|r| r.rows.first().map(|row| cell_text(r, row, "outcome")))
			.unwrap_or_default();
		Ok(match outcome.as_str() {
			"stopped" => StopOutcome::Stopped,
			"no_permission" => StopOutcome::NoPermission,
			_ => StopOutcome::Gone,
		})
	}

	async fn backup_credentials(&self, session: &mut dyn SqlSession) -> Result<Vec<BackupCredential>> {
		let sets = session
			.query(include_str!("../sql/backup/credentials.sql"), &[], 1000)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		Ok(
			rows
				.rows
				.iter()
				.map(|row| BackupCredential {
					name: cell_text(&rows, row, "name"),
					identity: cell_text(&rows, row, "credential_identity"),
					created: seconds(&cell_text(&rows, row, "created")),
				})
				.collect(),
		)
	}

	async fn create_credential(&self, session: &mut dyn SqlSession, credential: &NewCredential) -> Result<()> {
		let found = session
			.query(
				"SELECT COUNT(*) AS n FROM sys.credentials WHERE name = @name;",
				&[("name", SqlParam::Text(credential.name.trim().to_owned()))],
				1,
			)
			.await?;
		let exists = found
			.first()
			.and_then(|r| r.rows.first().map(|row| cell_int(r, row, "n") > 0))
			.unwrap_or(false);
		// A plain batch, not sp_executesql: SQL Server masks CREATE CREDENTIAL in traces, while RPC parameters
		// would show (and could sit in cached plans). The text is wiped from memory afterwards.
		let sql = zeroize::Zeroizing::new(
			ssmw_scripting::credential::credential_statement(credential, exists)
				.map_err(|e| Error::Invalid(e.to_string()))?,
		);
		// A refusal that quotes the batch (or the secret) goes no further.
		session
			.query(&sql, &[], 0)
			.await
			.map_err(|e| security::scrub(e, Some(credential.secret.expose())))?;
		Ok(())
	}

	async fn backup_certificate(&self, session: &mut dyn SqlSession, backup: &CertificateBackup) -> Result<()> {
		let statement = zeroize::Zeroizing::new(
			ssmw_scripting::credential::certificate_backup_statement(backup).map_err(|e| Error::Invalid(e.to_string()))?,
		);
		// The certificate is in master; come back to the session's database afterwards, also when it failed.
		let current = session.database().clone();
		let back = ssmw_tsql::quote_ident(&current).map_err(|e| Error::Invalid(e.to_string()))?;
		let result = if current.eq_ignore_ascii_case("master") {
			session.query(&statement, &[], 0).await
		} else {
			let mut sql = zeroize::Zeroizing::new(String::with_capacity(statement.len() + back.len() + 32));
			sql.push_str("USE [master];\n");
			sql.push_str(&statement);
			sql.push_str("\nUSE ");
			sql.push_str(&back);
			sql.push(';');
			session.query(&sql, &[], 0).await
		};
		if !session.database().eq_ignore_ascii_case(&current) {
			let _ = session.query(&format!("USE {back};"), &[], 0).await;
		}
		result.map(|_| ())
	}

	async fn backup_encryptors(&self, session: &mut dyn SqlSession) -> Result<Vec<BackupEncryptor>> {
		let sets = session
			.query(include_str!("../sql/backup/encryptors.sql"), &[], 1000)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		Ok(
			rows
				.rows
				.iter()
				.map(|row| BackupEncryptor {
					name: cell_text(&rows, row, "name"),
					asymmetric_key: cell_text(&rows, row, "kind") == "asymmetric key",
					expires: rows.column("expires").and_then(|i| row[i].as_str()).map(seconds),
					private_key: match cell_text(&rows, row, "private_key").as_str() {
						"PW" => PrivateKey::Password,
						"NA" => PrivateKey::Absent,
						_ => PrivateKey::MasterKey,
					},
				})
				.collect(),
		)
	}

	async fn backup_report(&self, session: &mut dyn SqlSession) -> Result<Vec<BackupHealth>> {
		let sets = session
			.query(include_str!("../sql/backup/report.sql"), &[], 10_000)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		let opt_text = |row: &[Value], name: &str| rows.column(name).and_then(|i| row[i].as_str()).map(seconds);
		let opt_int = |row: &[Value], name: &str| rows.column(name).and_then(|i| row[i].as_i64());
		Ok(
			rows
				.rows
				.iter()
				.map(|row| BackupHealth {
					database: cell_text(&rows, row, "database_name"),
					recovery_model: cell_text(&rows, row, "recovery_model"),
					state: cell_text(&rows, row, "state"),
					read_only: cell_bool(&rows, row, "is_read_only"),
					standby: cell_bool(&rows, row, "is_in_standby"),
					in_availability_group: cell_bool(&rows, row, "in_availability_group"),
					preferred_backup_replica: cell_bool(&rows, row, "preferred_backup_replica"),
					log_chain_started: cell_bool(&rows, row, "log_chain_started"),
					log_reuse_wait: cell_text(&rows, row, "log_reuse_wait"),
					last_full: opt_text(row, "last_full"),
					last_differential: opt_text(row, "last_differential"),
					last_log: opt_text(row, "last_log"),
					restored: opt_text(row, "restored"),
					full_age_minutes: opt_int(row, "full_age_minutes"),
					differential_age_minutes: opt_int(row, "differential_age_minutes"),
					log_age_minutes: opt_int(row, "log_age_minutes"),
					history_readable: cell_bool(&rows, row, "history_readable"),
				})
				.collect(),
		)
	}

	async fn backup_records(
		&self,
		session: &mut dyn SqlSession,
		database: Option<&str>,
		days: u32,
	) -> Result<Vec<BackupRecord>> {
		let params = [
			(
				"database",
				database.map_or(SqlParam::Null, |d| SqlParam::Text(d.to_owned())),
			),
			("days", SqlParam::Int(i64::from(days))),
		];
		let sets = session
			.query(include_str!("../sql/backup/records.sql"), &params, 2000)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		Ok(
			rows
				.rows
				.iter()
				.map(|row| {
					let text = |name: &str| cell_text(&rows, row, name);
					let bytes = |name: &str| u64::try_from(cell_int(&rows, row, name)).unwrap_or(0);
					BackupRecord {
						database: text("database_name"),
						kind: kind_label(&text("type")).to_owned(),
						name: text("name"),
						description: text("description"),
						started: seconds(&text("started")),
						finished: seconds(&text("finished")),
						size: bytes("backup_size"),
						compressed_size: bytes("compressed_size"),
						user: text("user_name"),
						copy_only: cell_bool(&rows, row, "is_copy_only"),
						has_checksums: cell_bool(&rows, row, "has_backup_checksums"),
						damaged: cell_bool(&rows, row, "is_damaged"),
						encrypted: cell_bool(&rows, row, "encrypted"),
						recovery_model: text("recovery_model"),
						server: text("server_name"),
						files: text("files")
							.split('|')
							.filter(|f| !f.is_empty())
							.map(str::to_owned)
							.collect(),
					}
				})
				.collect(),
		)
	}

	async fn backup_sets(&self, session: &mut dyn SqlSession, files: &[String], url: bool) -> Result<Vec<BackupSet>> {
		let (sql, params) = from_media("RESTORE HEADERONLY", files, url, None)?;
		let params: Vec<(&str, SqlParam)> = params.iter().map(|(n, v)| (n.as_str(), v.clone())).collect();
		let sets = session.query(&sql, &params, 1000).await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		Ok(
			rows
				.rows
				.iter()
				.filter_map(|row| {
					let text = |name: &str| cell_text(&rows, row, name);
					let (kind, coverage) = match cell_int(&rows, row, "BackupType") {
						1 => (BackupType::Full, Coverage::Database),
						2 => (BackupType::Log, Coverage::Database),
						4 => (BackupType::Full, Coverage::Files),
						5 => (BackupType::Differential, Coverage::Database),
						6 => (BackupType::Differential, Coverage::Files),
						7 => (BackupType::Full, Coverage::Partial),
						8 => (BackupType::Differential, Coverage::Partial),
						_ => return None,
					};
					Some(BackupSet {
						files: files.to_vec(),
						position: u32::try_from(cell_int(&rows, row, "Position")).unwrap_or(1),
						kind,
						database: text("DatabaseName"),
						name: text("BackupName"),
						started: seconds(&text("BackupStartDate")),
						finished: seconds(&text("BackupFinishDate")),
						first_lsn: text("FirstLSN"),
						last_lsn: text("LastLSN"),
						copy_only: cell_bool(&rows, row, "IsCopyOnly"),
						server: text("ServerName"),
						checkpoint_lsn: text("CheckpointLSN"),
						database_backup_lsn: base_lsn(kind, text("DifferentialBaseLSN"), text("DatabaseBackupLSN")),
						url,
						family_guid: text("FamilyGUID"),
						first_fork: text("FirstRecoveryForkID"),
						last_fork: text("RecoveryForkID"),
						has_checksums: cell_bool(&rows, row, "HasBackupChecksums"),
						coverage,
					})
				})
				.collect(),
		)
	}

	async fn backup_files(
		&self,
		session: &mut dyn SqlSession,
		files: &[String],
		url: bool,
		position: u32,
	) -> Result<Vec<BackupFile>> {
		let (sql, params) = from_media("RESTORE FILELISTONLY", files, url, Some(position))?;
		let params: Vec<(&str, SqlParam)> = params.iter().map(|(n, v)| (n.as_str(), v.clone())).collect();
		let sets = session.query(&sql, &params, 1000).await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(Vec::new());
		};
		Ok(
			rows
				.rows
				.iter()
				.map(|row| BackupFile {
					logical_name: cell_text(&rows, row, "LogicalName"),
					physical_name: cell_text(&rows, row, "PhysicalName"),
					kind: match cell_text(&rows, row, "Type").as_str() {
						"D" => FileKind::Data,
						"L" => FileKind::Log,
						_ => FileKind::Other,
					},
					file_id: u32::try_from(cell_int(&rows, row, "FileId")).unwrap_or(0),
					filegroup: cell_text(&rows, row, "FileGroupName"),
					read_only: cell_bool(&rows, row, "IsReadOnly"),
					present: cell_bool(&rows, row, "IsPresent"),
				})
				.collect(),
		)
	}
}

#[async_trait]
impl ServerFiles for MssqlBrowser {
	async fn list_folder(&self, session: &mut dyn SqlSession, path: &str) -> Result<ssmw_domain::server::ServerFolder> {
		crate::files::list_folder(session, path).await
	}

	async fn drives(&self, session: &mut dyn SqlSession) -> Result<Vec<ssmw_domain::server::ServerDrive>> {
		crate::files::drives(session).await
	}

	async fn create_folder(&self, session: &mut dyn SqlSession, path: &str) -> Result<()> {
		crate::files::create_folder(session, path).await
	}

	async fn server_paths(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::server::ServerPaths> {
		let sets = session.query(include_str!("../sql/server/paths.sql"), &[], 1).await?;
		let Some(rows) = sets.first() else {
			return Ok(ssmw_domain::server::ServerPaths::default());
		};
		let Some(row) = rows.rows.first() else {
			return Ok(ssmw_domain::server::ServerPaths::default());
		};
		let text = |name: &str| {
			rows
				.column(name)
				.and_then(|i| row[i].as_str())
				.map(str::to_owned)
				.filter(|s| !s.is_empty())
		};
		Ok(ssmw_domain::server::ServerPaths {
			backup: text("backup_path"),
			data: text("data_path"),
			log: text("log_path"),
			linux: rows.column("is_linux").and_then(|i| row[i].as_bool()).unwrap_or(false),
		})
	}
}

#[async_trait]
impl ServerDiagnostics for MssqlBrowser {
	async fn processes(&self, session: &mut dyn SqlSession) -> Result<Processes> {
		let sets = session
			.query(include_str!("../sql/activity/processes.sql"), &[], 5000)
			.await?;
		let mut sets = sets.into_iter();
		let (Some(perms), Some(rows)) = (sets.next(), sets.next()) else {
			return Err(Error::Internal("activity: unexpected results".into()));
		};
		let flag = |name: &str| perms.rows.first().is_some_and(|row| cell_bool(&perms, row, name));
		let opt = |row: &[Value], name: &str| rows.column(name).and_then(|i| row[i].as_str()).map(str::to_owned);
		let int = |row: &[Value], name: &str| cell_int(&rows, row, name);
		let processes = rows
			.rows
			.iter()
			.map(|row| Process {
				session_id: i32::try_from(int(row, "session_id")).unwrap_or(0),
				login: cell_text(&rows, row, "login_name"),
				host: cell_text(&rows, row, "host_name"),
				program: cell_text(&rows, row, "program_name"),
				database: cell_text(&rows, row, "database_name"),
				status: cell_text(&rows, row, "status"),
				command: opt(row, "command"),
				wait_type: opt(row, "wait_type"),
				wait_ms: int(row, "wait_ms"),
				wait_resource: opt(row, "wait_resource").filter(|r| !r.is_empty()),
				blocked_by: i32::try_from(int(row, "blocked_by")).unwrap_or(0),
				blocker_kind: opt(row, "blocker_kind"),
				head_blocker: cell_bool(&rows, row, "head_blocker"),
				cpu_ms: int(row, "cpu_ms"),
				reads: int(row, "reads"),
				writes: int(row, "writes"),
				open_transactions: i32::try_from(int(row, "open_transactions")).unwrap_or(0),
				percent_complete: rows.column("percent_complete").and_then(|i| match &row[i] {
					Value::Float(f) => Some(*f),
					_ => None,
				}),
				requests: i32::try_from(int(row, "requests")).unwrap_or(0),
				login_time: cell_text(&rows, row, "login_time"),
				last_batch: seconds(&cell_text(&rows, row, "last_batch")),
				statement: opt(row, "statement"),
				statement_is_last: cell_bool(&rows, row, "statement_is_last"),
				request: opt(row, "request_start").map(|started| RequestCost {
					started,
					elapsed_ms: int(row, "request_elapsed_ms"),
					cpu_ms: int(row, "request_cpu_ms"),
					logical_reads: int(row, "request_reads"),
					writes: int(row, "request_writes"),
					rows: int(row, "request_rows"),
					memory_kb: int(row, "request_memory_kb"),
				}),
			})
			.collect();
		Ok(Processes {
			processes,
			can_view_all: flag("can_view_all"),
			can_kill: flag("can_kill"),
		})
	}

	async fn locks(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::activity::Locks> {
		let sets = session
			.query(include_str!("../sql/activity/locks.sql"), &[], LOCKS_LISTED + 1)
			.await?;
		Ok(activity::locks(&sets, LOCKS_LISTED))
	}

	async fn server_stats(
		&self,
		session: &mut dyn SqlSession,
		expensive: bool,
	) -> Result<ssmw_domain::activity::ServerStats> {
		let sets = session
			.query(
				include_str!("../sql/activity/stats.sql"),
				&[("expensive", SqlParam::Bool(expensive))],
				100_000,
			)
			.await?;
		Ok(activity::server_stats(&sets))
	}

	async fn live_plan(&self, session: &mut dyn SqlSession, session_id: i32) -> Result<Option<ssmw_domain::plan::Plan>> {
		let sets = session
			.query(
				include_str!("../sql/activity/live_plan.sql"),
				&[("session_id", SqlParam::Int(i64::from(session_id)))],
				1,
			)
			.await?;
		Ok(
			sets
				.first()
				.and_then(|r| r.rows.first().map(|row| cell_text(r, row, "plan_xml")))
				.filter(|xml| !xml.is_empty())
				.and_then(|xml| ssmw_showplan::parse(&xml).ok()),
		)
	}

	async fn kill_session(&self, session: &mut dyn SqlSession, session_id: i32, login_time: &str) -> Result<KillOutcome> {
		let sets = session
			.query(
				include_str!("../sql/activity/kill.sql"),
				&[
					("session_id", SqlParam::Int(i64::from(session_id))),
					("login_time", SqlParam::Text(login_time.to_owned())),
				],
				1,
			)
			.await?;
		let outcome = sets
			.first()
			.and_then(|r| r.rows.first().map(|row| cell_text(r, row, "outcome")))
			.unwrap_or_default();
		Ok(match outcome.as_str() {
			"killed" => KillOutcome::Killed,
			"rolling_back" => KillOutcome::RollingBack,
			"no_permission" => KillOutcome::NoPermission,
			_ => KillOutcome::Gone,
		})
	}

	async fn top_queries(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		report: Report,
		metric: Metric,
		hours: u32,
	) -> Result<TopQueries> {
		let metric = ("metric", SqlParam::Text(metric.code().to_owned()));
		let window = ("hours", SqlParam::Int(i64::from(hours)));
		let (sql, declare, params) = match report {
			Report::Top => (
				include_str!("../sql/querystore/top.sql"),
				"@metric nvarchar(10), @hours int",
				vec![metric, window],
			),
			Report::Regressed => (
				include_str!("../sql/querystore/regressed.sql"),
				"@metric nvarchar(10), @hours int, @history_hours int",
				vec![
					metric,
					window,
					("history_hours", SqlParam::Int(i64::from(Report::history_hours(hours)))),
				],
			),
			Report::Forced => (
				include_str!("../sql/querystore/queries.sql"),
				"@metric nvarchar(10), @hours int, @query_id bigint",
				vec![metric, window, ("query_id", SqlParam::Null)],
			),
			Report::Tracked { query_id } => (
				include_str!("../sql/querystore/queries.sql"),
				"@metric nvarchar(10), @hours int, @query_id bigint",
				vec![metric, window, ("query_id", SqlParam::Int(query_id))],
			),
			Report::Waits { category } => (
				include_str!("../sql/querystore/waits.sql"),
				"@hours int, @category int",
				vec![
					window,
					(
						"category",
						category.map_or(SqlParam::Null, |c| SqlParam::Int(i64::from(c))),
					),
				],
			),
		};
		let plan = Plan { sql, declare, params };
		let sets = read_in_database(session, database, &plan, 1000).await?;
		Ok(querystore::top(&sets))
	}

	async fn query_plans(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		query_id: i64,
		hours: u32,
	) -> Result<Vec<StoredPlan>> {
		let plan = Plan {
			sql: include_str!("../sql/querystore/plans.sql"),
			declare: "@query_id bigint, @hours int",
			params: vec![
				("query_id", SqlParam::Int(query_id)),
				("hours", SqlParam::Int(i64::from(hours))),
			],
		};
		let sets = read_in_database(session, database, &plan, 1000).await?;
		Ok(querystore::plans(&sets))
	}

	async fn force_plan(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		query_id: i64,
		plan_id: i64,
		force: bool,
	) -> Result<()> {
		let plan = Plan {
			sql: include_str!("../sql/querystore/force.sql"),
			declare: "@query_id bigint, @plan_id bigint, @force bit",
			params: vec![
				("query_id", SqlParam::Int(query_id)),
				("plan_id", SqlParam::Int(plan_id)),
				("force", SqlParam::Bool(force)),
			],
		};
		run_in_database(session, database, &plan, 1).await?;
		Ok(())
	}

	async fn cached_queries(&self, session: &mut dyn SqlSession, rank: CacheRank) -> Result<CachedQueries> {
		let sets = session
			.query(
				include_str!("../sql/reports/top_cached.sql"),
				&[("rank", SqlParam::Text(rank.code().to_owned()))],
				100,
			)
			.await?;
		Ok(reports::cached_queries(&sets))
	}

	async fn server_report(&self, session: &mut dyn SqlSession, report: ServerReport) -> Result<ServerReportData> {
		Ok(match report {
			ServerReport::Dashboard => {
				let sets = session
					.query(include_str!("../sql/reports/server_dashboard.sql"), &[], 1000)
					.await?;
				ServerReportData::Dashboard(reports::dashboard(&sets))
			}
			ServerReport::Memory { buffers } => {
				let sets = session
					.query(
						include_str!("../sql/reports/memory.sql"),
						&[("buffers", SqlParam::Int(i64::from(buffers)))],
						1000,
					)
					.await?;
				ServerReportData::Memory(reports::memory(&sets, buffers))
			}
			ServerReport::SchemaChanges => {
				let sets = session
					.query(include_str!("../sql/reports/schema_changes.sql"), &[], 1000)
					.await?;
				ServerReportData::SchemaChanges(reports::schema_changes(&sets))
			}
		})
	}

	async fn disk_usage(&self, session: &mut dyn SqlSession, database: &str) -> Result<DiskUsage> {
		let plan = Plan {
			sql: include_str!("../sql/reports/disk_usage.sql"),
			declare: "",
			params: vec![],
		};
		let sets = read_in_database(session, database, &plan, 1000).await?;
		Ok(reports::disk_usage(&sets))
	}

	async fn index_stats(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
		fragmentation: bool,
	) -> Result<IndexReport> {
		let plan = Plan {
			sql: include_str!("../sql/reports/index_stats.sql"),
			declare: "@fragmentation bit",
			params: vec![("fragmentation", SqlParam::Bool(fragmentation))],
		};
		let sets = read_in_database(session, database, &plan, 2000).await?;
		Ok(reports::index_stats(&sets))
	}

	async fn xe_session_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::xevents::XeSessionForm> {
		xevents::session_form(session, name).await
	}

	async fn xe_read(
		&self,
		session: &mut dyn SqlSession,
		name: &str,
		read: &ssmw_domain::xevents::XeRead,
	) -> Result<ssmw_domain::xevents::XeEventBatch> {
		xevents::read(session, name, read).await
	}

	async fn xe_state(&self, session: &mut dyn SqlSession, name: &str, start: bool) -> Result<()> {
		xevents::set_state(session, name, start).await
	}
}

#[async_trait]
impl AgentJobs for MssqlBrowser {
	async fn agent_running(&self, session: &mut dyn SqlSession) -> Result<Option<bool>> {
		let sets = session.query(include_str!("../sql/agent/status.sql"), &[], 1).await?;
		Ok(first_row(&sets).and_then(|row| row.0.column("running").and_then(|i| row.1[i].as_bool())))
	}

	async fn jobs(&self, session: &mut dyn SqlSession) -> Result<Vec<Job>> {
		let sets = session
			.query(include_str!("../sql/agent/jobs.sql"), &[], 10_000)
			.await?;
		Ok(agent::jobs(&sets))
	}

	async fn job_history(&self, session: &mut dyn SqlSession, job_id: &str) -> Result<Vec<JobRun>> {
		let sets = session
			.query(
				include_str!("../sql/agent/history.sql"),
				&[("job_id", SqlParam::Text(job_id.to_owned()))],
				agent::HISTORY_ROWS,
			)
			.await?;
		Ok(agent::history(&sets))
	}

	async fn control_job(
		&self,
		session: &mut dyn SqlSession,
		job_id: &str,
		action: JobAction,
		step: Option<&str>,
	) -> Result<()> {
		session
			.query(
				include_str!("../sql/agent/control.sql"),
				&[
					("job_id", SqlParam::Text(job_id.to_owned())),
					("action", SqlParam::Text(action.code().to_owned())),
					(
						"step_name",
						step.map_or(SqlParam::Null, |s| SqlParam::Text(s.to_owned())),
					),
				],
				0,
			)
			.await?;
		Ok(())
	}

	async fn job_form(
		&self,
		session: &mut dyn SqlSession,
		job_id: Option<&str>,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent::JobForm> {
		let text = |v: Option<&str>| v.map_or(SqlParam::Null, |j| SqlParam::Text(j.to_owned()));
		let sets = session
			.query(
				include_str!("../sql/agent/job_form.sql"),
				&[("job_id", text(job_id)), ("name", text(name))],
				10_000,
			)
			.await?;
		let wanted = job_id.is_some() || name.is_some();
		let job = wanted.then(|| job_facts(&sets)).flatten();
		if wanted && job.is_none() {
			return Err(Error::NotFound);
		}
		let names = |i: usize| rows_of(&sets, i).filter_map(|r| r.text("name")).collect::<Vec<_>>();
		let mut proxies: Vec<(String, Vec<String>)> = Vec::new();
		for r in rows_of(&sets, 5) {
			let Some(name) = r.text("name") else { continue };
			if proxies.last().is_none_or(|(n, _)| *n != name) {
				proxies.push((name, Vec::new()));
			}
			if let (Some(sub), Some(last)) = (r.text("subsystem"), proxies.last_mut()) {
				last.1.push(sub);
			}
		}
		let head = rows_of(&sets, 9).next();
		Ok(ssmw_domain::agent::JobForm {
			job,
			categories: names(3),
			operators: names(4),
			proxies,
			subsystems: names(6),
			databases: names(7),
			logins: names(8),
			linux: head.is_some_and(|h| h.flag("linux")),
			managed_instance: head.is_some_and(|h| h.flag("managed_instance")),
			me: head.and_then(|h| h.text("me")).unwrap_or_default(),
			job_names: names(10),
			sysadmin: head.is_some_and(|h| h.flag("sysadmin")),
			owned: rows_of(&sets, 0).next().is_some_and(|r| r.flag("owned")),
			running: rows_of(&sets, 0).next().is_some_and(|r| r.flag("running")),
		})
	}

	async fn job_steps(&self, session: &mut dyn SqlSession, job_id: &str) -> Result<Vec<(i32, String)>> {
		let sets = session
			.query(
				"SET LOCK_TIMEOUT 5000;\nEXEC msdb.dbo.sp_help_jobstep @job_id = @job_id;",
				&[("job_id", SqlParam::Text(job_id.to_owned()))],
				1_000,
			)
			.await?;
		Ok(
			rows_of(&sets, 0)
				.filter_map(|r| Some((int32(r, "step_id")?, r.text("step_name")?)))
				.collect(),
		)
	}
	async fn operator_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::OperatorForm> {
		use ssmw_domain::agent_objects::{OperatorDefinition, OperatorForm};
		let sets = session
			.query(
				include_str!("../sql/agent/operator_form.sql"),
				&[("name", optional_text(name))],
				10_000,
			)
			.await?;
		let operator = rows_of(&sets, 0).next().and_then(|r| {
			Some(OperatorDefinition {
				name: r.text("name")?,
				enabled: r.flag("enabled"),
				email: r.text("email_address").unwrap_or_default(),
				pager: r.text("pager_address").unwrap_or_default(),
				pager_days: int32(r, "pager_days").unwrap_or_default(),
				weekday_start: int32(r, "weekday_pager_start_time").unwrap_or_default(),
				weekday_end: int32(r, "weekday_pager_end_time").unwrap_or_default(),
				saturday_start: int32(r, "saturday_pager_start_time").unwrap_or_default(),
				saturday_end: int32(r, "saturday_pager_end_time").unwrap_or_default(),
				sunday_start: int32(r, "sunday_pager_start_time").unwrap_or_default(),
				sunday_end: int32(r, "sunday_pager_end_time").unwrap_or_default(),
			})
		});
		if name.is_some() && operator.is_none() {
			return Err(Error::NotFound);
		}
		Ok(OperatorForm {
			operator,
			alerts: rows_of(&sets, 1)
				.filter_map(|r| Some((r.text("name")?, int32(r, "notification_method")?)))
				.collect(),
			jobs: rows_of(&sets, 2).filter_map(|r| r.text("name")).collect(),
			names: rows_of(&sets, 3).filter_map(|r| r.text("name")).collect(),
			managed_instance: rows_of(&sets, 4).next().is_some_and(|r| r.flag("managed_instance")),
		})
	}

	async fn alert_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::AlertForm> {
		use ssmw_domain::agent_objects::{AlertDefinition, AlertForm, AlertKind, AlertNotification, PerformanceCondition};
		let sets = session
			.query(
				include_str!("../sql/agent/alert_form.sql"),
				&[("name", optional_text(name))],
				20_000,
			)
			.await?;
		let notifications: Vec<AlertNotification> = rows_of(&sets, 1)
			.filter_map(|r| {
				let method = int32(r, "notification_method")?;
				Some(AlertNotification {
					operator: r.text("operator")?,
					email: method & 1 != 0,
					pager: method & 2 != 0,
					net_send: method & 4 != 0,
				})
			})
			.collect();
		let alert = rows_of(&sets, 0).next().and_then(|r| {
			let condition = r.text("performance_condition").unwrap_or_default();
			let wmi = r.flag("wmi");
			let message_id = int32(r, "message_id").unwrap_or_default();
			let kind = if wmi {
				AlertKind::Wmi
			} else if !condition.is_empty() {
				AlertKind::Performance
			} else if message_id != 0 {
				AlertKind::Message
			} else {
				AlertKind::Severity
			};
			Some(AlertDefinition {
				name: r.text("name")?,
				enabled: r.flag("enabled"),
				message_id,
				severity: int32(r, "severity").unwrap_or_default(),
				database: (!wmi).then(|| r.text("database_name")).flatten(),
				keyword: r.text("event_description_keyword").unwrap_or_default(),
				condition: if kind == AlertKind::Performance {
					PerformanceCondition::parse(&condition)
				} else {
					PerformanceCondition::default()
				},
				wmi_namespace: if wmi {
					r.text("database_name").unwrap_or_default()
				} else {
					String::new()
				},
				wmi_query: if wmi { condition.clone() } else { String::new() },
				kind,
				job_id: r.text("job_id"),
				delay_seconds: int32(r, "delay_between_responses").unwrap_or_default(),
				include_description: int32(r, "include_event_description").unwrap_or_default(),
				message: r.text("notification_message").unwrap_or_default(),
				notifications: notifications.clone(),
			})
		});
		if name.is_some() && alert.is_none() {
			return Err(Error::NotFound);
		}
		let mut counters: Vec<(String, Vec<(String, Vec<String>)>)> = Vec::new();
		for r in rows_of(&sets, 5) {
			let (Some(object), Some(counter)) = (r.text("object_name"), r.text("counter_name")) else {
				continue;
			};
			let instance = r.text("instance_name");
			if counters.last().is_none_or(|(o, _)| *o != object) {
				counters.push((object, Vec::new()));
			}
			let Some((_, list)) = counters.last_mut() else { continue };
			if list.last().is_none_or(|(c, _)| *c != counter) {
				list.push((counter, Vec::new()));
			}
			if let (Some(instance), Some((_, instances))) = (instance, list.last_mut()) {
				instances.push(instance);
			}
		}
		let head = rows_of(&sets, 6).next();
		Ok(AlertForm {
			alert,
			operators: rows_of(&sets, 2).filter_map(|r| r.text("name")).collect(),
			jobs: rows_of(&sets, 3)
				.filter_map(|r| Some((r.text("job_id")?, r.text("name")?)))
				.collect(),
			databases: rows_of(&sets, 4).filter_map(|r| r.text("name")).collect(),
			counters,
			counter_prefix: head
				.and_then(|h| h.text("counter_prefix"))
				.unwrap_or_else(|| "SQLServer:".into()),
			names: rows_of(&sets, 7).filter_map(|r| r.text("name")).collect(),
			managed_instance: head.is_some_and(|h| h.flag("managed_instance")),
			linux: head.is_some_and(|h| h.flag("linux")),
		})
	}

	async fn proxy_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::agent_objects::ProxyForm> {
		use ssmw_domain::agent_objects::{ProxyDefinition, ProxyForm, ProxyPrincipal};
		let sets = session
			.query(
				include_str!("../sql/agent/proxy_form.sql"),
				&[("name", optional_text(name))],
				10_000,
			)
			.await?;
		let names = |i: usize| rows_of(&sets, i).filter_map(|r| r.text("name")).collect::<Vec<_>>();
		let proxy = rows_of(&sets, 0).next().and_then(|r| {
			Some(ProxyDefinition {
				name: r.text("name")?,
				credential: r.text("credential").unwrap_or_default(),
				description: r.text("description").unwrap_or_default(),
				enabled: r.flag("enabled"),
				subsystems: names(1),
				principals: rows_of(&sets, 2)
					.filter_map(|p| {
						let name = p.text("name")?;
						Some(match int32(p, "kind")? {
							0 => ProxyPrincipal::Login(name),
							1 => ProxyPrincipal::ServerRole(name),
							_ => ProxyPrincipal::MsdbRole(name),
						})
					})
					.collect(),
			})
		});
		if name.is_some() && proxy.is_none() {
			return Err(Error::NotFound);
		}
		Ok(ProxyForm {
			proxy,
			credentials: names(3),
			subsystems: names(4),
			logins: names(5),
			server_roles: names(6),
			msdb_roles: names(7),
			used_by: rows_of(&sets, 8)
				.filter_map(|r| Some((r.text("job")?, r.text("step")?)))
				.collect(),
			names: names(9),
		})
	}
}

/// An optional `nvarchar` parameter.
fn optional_text(value: Option<&str>) -> SqlParam {
	value.map_or(SqlParam::Null, |v| SqlParam::Text(v.to_owned()))
}

#[async_trait]
impl ServerManagement for MssqlBrowser {
	async fn configurations(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::server::Configurations> {
		let sets = session
			.query(include_str!("../sql/server/configurations.sql"), &[], 1000)
			.await?;
		let Some(rows) = sets.first() else {
			return Ok(ssmw_domain::server::Configurations::default());
		};
		Ok(ssmw_domain::server::Configurations {
			can_alter: rows.rows.first().is_some_and(|r| cell_bool(rows, r, "can_alter")),
			options: rows
				.rows
				.iter()
				.map(|r| ssmw_domain::server::Configuration {
					id: i32::try_from(cell_int(rows, r, "configuration_id")).unwrap_or(0),
					name: cell_text(rows, r, "name"),
					value: cell_int(rows, r, "value"),
					value_in_use: cell_int(rows, r, "value_in_use"),
					minimum: cell_int(rows, r, "minimum"),
					maximum: cell_int(rows, r, "maximum"),
					description: cell_text(rows, r, "description"),
					dynamic: cell_bool(rows, r, "is_dynamic"),
					advanced: cell_bool(rows, r, "is_advanced"),
				})
				.collect(),
		})
	}

	async fn log_archives(
		&self,
		session: &mut dyn SqlSession,
		kind: ssmw_domain::logs::LogKind,
	) -> Result<Vec<ssmw_domain::logs::LogArchive>> {
		let sets = session
			.query(
				include_str!("../sql/server/log_archives.sql"),
				&[("log_type", SqlParam::Int(kind.code()))],
				1000,
			)
			.await?;
		let mut archives: Vec<ssmw_domain::logs::LogArchive> = sets.first().map_or_else(Vec::new, |rows| {
			rows
				.rows
				.iter()
				.map(|r| ssmw_domain::logs::LogArchive {
					archive: i32::try_from(cell_int(rows, r, "archive")).unwrap_or(0),
					date: ssmw_domain::logs::iso_log_date(&cell_text(rows, r, "log_date")),
					size_bytes: cell_int(rows, r, "size_bytes"),
				})
				.collect()
		});
		// The current Agent log isn't always listed (SQL Server on Linux), but it can always be read.
		if !archives.iter().any(|a| a.archive == 0) {
			archives.insert(
				0,
				ssmw_domain::logs::LogArchive {
					archive: 0,
					date: String::new(),
					size_bytes: 0,
				},
			);
		}
		Ok(archives)
	}

	async fn read_log(
		&self,
		session: &mut dyn SqlSession,
		kind: ssmw_domain::logs::LogKind,
		archive: i32,
		search: Option<&str>,
		since_days: Option<u32>,
	) -> Result<ssmw_domain::logs::LogPage> {
		const CAP: usize = 20_000;
		let sets = session
			.query(
				include_str!("../sql/server/read_log.sql"),
				&[
					("log_type", SqlParam::Int(kind.code())),
					("archive", SqlParam::Int(i64::from(archive))),
					(
						"search",
						search
							.filter(|s| !s.is_empty())
							.map_or(SqlParam::Null, |s| SqlParam::Text(s.to_owned())),
					),
					("cap", SqlParam::Int(i64::try_from(CAP).unwrap_or(i64::MAX))),
					(
						"since_days",
						since_days.map_or(SqlParam::Null, |d| SqlParam::Int(i64::from(d))),
					),
				],
				CAP + 1,
			)
			.await?;
		let Some(rows) = sets.into_iter().next() else {
			return Ok(ssmw_domain::logs::LogPage::default());
		};
		let text = |v: &Value| match v {
			Value::Null => String::new(),
			Value::Int(n) => n.to_string(),
			v => v.as_str().unwrap_or_default().to_owned(),
		};
		let truncated = rows.rows.len() > CAP;
		let entries = rows
			.rows
			.iter()
			.take(CAP)
			.filter(|r| r.len() >= 3)
			.map(|r| ssmw_domain::logs::LogEntry {
				date: text(&r[0]),
				source: text(&r[1]),
				text: text(&r[2]),
			})
			.collect();
		Ok(ssmw_domain::logs::LogPage { entries, truncated })
	}

	async fn database_properties(
		&self,
		session: &mut dyn SqlSession,
		database: &str,
	) -> Result<ssmw_domain::database::DatabaseProperties> {
		databases::database_properties(session, database).await
	}

	async fn server_properties(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::server::ServerProperties> {
		databases::server_properties(session).await
	}

	async fn linked_server_form(
		&self,
		session: &mut dyn SqlSession,
		name: Option<&str>,
	) -> Result<ssmw_domain::linked::LinkedServerForm> {
		linked::linked_server_form(session, name).await
	}

	async fn save_linked_server(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::linked::LinkedServerChange,
		seen: Option<&ssmw_domain::linked::LinkedServer>,
	) -> Result<()> {
		linked::save_linked_server(session, change, seen).await
	}

	async fn test_linked_server(&self, session: &mut dyn SqlSession, name: &str) -> Result<()> {
		linked::test_linked_server(session, name).await
	}

	async fn drop_linked_server(&self, session: &mut dyn SqlSession, name: &str) -> Result<()> {
		linked::drop_linked_server(session, name).await
	}

	async fn mail_form(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::mail::MailForm> {
		mail::mail_form(session).await
	}

	async fn governor_form(&self, session: &mut dyn SqlSession) -> Result<ssmw_domain::governor::GovernorForm> {
		governor::governor_form(session).await
	}

	async fn save_mail_account(
		&self,
		session: &mut dyn SqlSession,
		change: &ssmw_domain::mail::MailAccountChange,
		seen: Option<&ssmw_domain::mail::MailAccount>,
	) -> Result<()> {
		mail::save_mail_account(session, change, seen).await
	}
}

fn pairs(rows: Option<&Rows>) -> Vec<(String, String)> {
	let Some(rows) = rows else { return Vec::new() };
	let (p, v) = (rows.column("property"), rows.column("value"));
	rows
		.rows
		.iter()
		.filter_map(|r| {
			let get = |i: Option<usize>| i.and_then(|i| r.get(i)).and_then(|v| v.as_str()).map(str::to_owned);
			Some((get(p)?, get(v)?))
		})
		.collect()
}

/// Object kinds whose properties come from `sys.objects`.
const fn is_schema_object(kind: ObjectKind) -> bool {
	use ObjectKind as K;
	matches!(
		kind,
		K::Table | K::View | K::StoredProcedure | K::Function | K::Synonym | K::Sequence
	)
}

async fn properties(session: &mut dyn SqlSession, node: &ObjectRef) -> Result<Vec<(String, String)>> {
	let sets = match node.kind {
		ObjectKind::Server => {
			session
				.query(include_str!("../sql/properties/server.sql"), &[], 100)
				.await?
		}
		ObjectKind::Database => {
			let name = node.database.clone().unwrap_or_default();
			session
				.query(
					include_str!("../sql/properties/database.sql"),
					&[("name", SqlParam::Text(name))],
					100,
				)
				.await?
		}
		kind if is_schema_object(kind) && node.child.is_none() => {
			let (Some(database), Some(id)) = (node.database.as_deref(), node.object_id) else {
				return Ok(Vec::new());
			};
			let plan = Plan {
				sql: include_str!("../sql/properties/object.sql"),
				declare: "@object_id int",
				params: vec![("object_id", SqlParam::Int(id))],
			};
			run_in_database(session, database, &plan, 100).await?
		}
		_ => return Ok(Vec::new()),
	};
	Ok(pairs(sets.first()))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn graph_internals_hidden_pseudo_columns_named() {
		let hex = "2A1B3C4D5E6F708192A3B4C5D6E7F801";
		assert_eq!(usable_column(&format!("graph_id_{hex}"), true), None);
		assert_eq!(usable_column(&format!("from_obj_id_{hex}"), true), None);
		assert_eq!(usable_column(&format!("obj_id_{hex}"), true), None);
		assert_eq!(
			usable_column(&format!("$node_id_{hex}"), false).as_deref(),
			Some("$node_id")
		);
		assert_eq!(
			usable_column(&format!("$to_id_{hex}"), false).as_deref(),
			Some("$to_id")
		);
		// SQL Server 2019 doesn't mark a view's as hidden.
		assert_eq!(usable_column(&format!("obj_id_{hex}"), false), None);
		// Ledger / temporal hidden columns and names that only look internal stay as they are.
		assert_eq!(
			usable_column("ledger_start_transaction_id", true).as_deref(),
			Some("ledger_start_transaction_id")
		);
		assert_eq!(
			usable_column(&format!("order_id_{hex}"), false).as_deref(),
			Some(format!("order_id_{hex}").as_str())
		);
	}

	#[test]
	fn every_listing_folder_has_a_query() {
		use ObjectKind as K;
		let all = [
			K::DatabasesFolder,
			K::SystemDatabasesFolder,
			K::DatabaseSnapshotsFolder,
			K::LoginsFolder,
			K::ServerRolesFolder,
			K::CredentialsFolder,
			K::LinkedServersFolder,
			K::EndpointsFolder,
			K::ServerTriggersFolder,
			K::BackupDevicesFolder,
			K::ExtendedEventsFolder,
			K::JobsFolder,
			K::AlertsFolder,
			K::OperatorsFolder,
			K::ProxiesFolder,
			K::TablesFolder,
			K::SystemTablesFolder,
			K::ViewsFolder,
			K::SynonymsFolder,
			K::StoredProceduresFolder,
			K::TableValuedFunctionsFolder,
			K::ScalarFunctionsFolder,
			K::AggregateFunctionsFolder,
			K::DatabaseTriggersFolder,
			K::UserDefinedDataTypesFolder,
			K::UserDefinedTableTypesFolder,
			K::SequencesFolder,
			K::AssembliesFolder,
			K::UsersFolder,
			K::DatabaseRolesFolder,
			K::SchemasFolder,
			K::ColumnsFolder,
			K::KeysFolder,
			K::ConstraintsFolder,
			K::TriggersFolder,
			K::IndexesFolder,
			K::StatisticsFolder,
			K::ParametersFolder,
		];
		for kind in all {
			assert!(kind.listing().is_some(), "{kind:?}");
			assert!(
				plan(&ObjectRef::server().with_kind(kind)).is_some(),
				"{kind:?} has no query"
			);
		}
	}

	#[test]
	fn database_hop_quotes_the_name() {
		let plan = Plan {
			sql: "",
			declare: "@object_id int",
			params: vec![("object_id", SqlParam::Int(1))],
		};
		assert_eq!(
			in_database("we]ird", &plan).expect("sql"),
			"EXEC [we]]ird].sys.sp_executesql @stmt, N'@object_id int', @object_id = @object_id;"
		);
	}
}
