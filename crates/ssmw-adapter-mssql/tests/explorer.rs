//! Object Explorer catalog queries against the seeded fixtures (`tests/fixtures/sql`). Skips without
//! `SSMW_TEST_SQL_SERVER` / `MSSQL_SA_PASSWORD`.

mod support;

use ssmw_adapter_mssql::{MssqlBrowser, MssqlFactory};
use ssmw_application::ports::{
	AgentJobs, ConnectRequest, ObjectBrowser, ServerDiagnostics, ServerFiles, ServerManagement, SqlCredential, SqlParam,
	SqlSession, SqlSessionFactory,
};
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::ConnectionOptions;
use ssmw_domain::objects::{Measure, NodeState, ObjectKind, ObjectNode, ObjectRef};

async fn connect(user: &str, password: &str) -> Option<Box<dyn SqlSession>> {
	let server = std::env::var("SSMW_TEST_SQL_SERVER").ok()?;
	let options = ConnectionOptions {
		trust_server_certificate: true,
		..ConnectionOptions::default()
	};
	let request = ConnectRequest {
		address: ServerAddress::parse(&server).expect("address"),
		options,
		credential: SqlCredential::SqlServer {
			user: user.into(),
			password: password.into(),
		},
		database: Some("master".into()),
	};
	Some(MssqlFactory::default().open(request).await.expect("connect"))
}

async fn sa() -> Option<Box<dyn SqlSession>> {
	let password = std::env::var("MSSQL_SA_PASSWORD").ok()?;
	connect("sa", &password).await
}

async fn list(s: &mut Box<dyn SqlSession>, folder: &ObjectRef) -> Vec<ObjectNode> {
	MssqlBrowser.list(&mut **s, folder).await.expect("list")
}

fn find<'a>(nodes: &'a [ObjectNode], label: &str) -> &'a ObjectNode {
	nodes
		.iter()
		.find(|n| n.label == label)
		.unwrap_or_else(|| panic!("{label} not in {:?}", labels(nodes)))
}

fn labels(nodes: &[ObjectNode]) -> Vec<&str> {
	nodes.iter().map(|n| n.label.as_str()).collect()
}

macro_rules! session {
	() => {
		match sa().await {
			Some(s) => s,
			None => {
				eprintln!("skipped: SSMW_TEST_SQL_SERVER / MSSQL_SA_PASSWORD not set");
				return;
			}
		}
	};
}

#[tokio::test]
async fn databases_and_system_databases() {
	let mut s = session!();
	let user_dbs = list(&mut s, &ObjectRef::server().with_kind(ObjectKind::DatabasesFolder)).await;
	let db = find(&user_dbs, "SsmwFixtures");
	assert_eq!(db.reference.kind, ObjectKind::Database);
	assert_eq!(db.reference.database.as_deref(), Some("SsmwFixtures"));
	assert!(db.expandable);
	assert!(
		matches!(db.measure, Some(Measure::Kilobytes(kb)) if kb > 1024),
		"says its size: {:?}",
		db.measure
	);
	let system = list(
		&mut s,
		&ObjectRef::server().with_kind(ObjectKind::SystemDatabasesFolder),
	)
	.await;
	assert_eq!(labels(&system), ["master", "model", "msdb", "tempdb"]);
}

fn in_db(kind: ObjectKind) -> ObjectRef {
	ObjectRef {
		kind,
		database: Some("SsmwFixtures".into()),
		..ObjectRef::server()
	}
}

#[tokio::test]
async fn tables_views_programmability() {
	let mut s = session!();
	let tables = list(&mut s, &in_db(ObjectKind::TablesFolder)).await;
	for t in [
		"sales.Customer",
		"sales.Order",
		"sales.OrderLine",
		"sales.Product",
		"audit.OrderChange",
		"weird ] name.select",
	] {
		let measure = find(&tables, t).measure;
		assert!(matches!(measure, Some(Measure::Rows(_))), "{t}: {measure:?}");
	}
	let views = list(&mut s, &in_db(ObjectKind::ViewsFolder)).await;
	assert_eq!(labels(&views), ["sales.vCustomerOrders", "sales.vProductPrice"]);
	let procs = list(&mut s, &in_db(ObjectKind::StoredProceduresFolder)).await;
	assert_eq!(labels(&procs), ["dbo.usp_Messages", "sales.usp_PlaceOrder"]);
	let tvf = list(&mut s, &in_db(ObjectKind::TableValuedFunctionsFolder)).await;
	assert_eq!(labels(&tvf), ["sales.fnCustomerOrders", "sales.fnTopProducts"]);
	let scalar = list(&mut s, &in_db(ObjectKind::ScalarFunctionsFolder)).await;
	assert_eq!(labels(&scalar), ["dbo.fnOrderTotal"]);
	let triggers = list(&mut s, &in_db(ObjectKind::DatabaseTriggersFolder)).await;
	assert_eq!(find(&triggers, "TR_Db_DdlLog").state, NodeState::Disabled);
	assert_eq!(
		labels(&list(&mut s, &in_db(ObjectKind::SynonymsFolder)).await),
		["dbo.Customers"]
	);
	assert_eq!(
		labels(&list(&mut s, &in_db(ObjectKind::SequencesFolder)).await),
		["sales.InvoiceNumber"]
	);
	let uddt = list(&mut s, &in_db(ObjectKind::UserDefinedDataTypesFolder)).await;
	assert_eq!(find(&uddt, "dbo.Email").detail.as_deref(), Some("nvarchar(320), null"));
	assert_eq!(
		labels(&list(&mut s, &in_db(ObjectKind::UserDefinedTableTypesFolder)).await),
		["sales.OrderLineList"]
	);
	let roles = list(&mut s, &in_db(ObjectKind::DatabaseRolesFolder)).await;
	find(&roles, "sales_reader");
	let schemas = list(&mut s, &in_db(ObjectKind::SchemasFolder)).await;
	find(&schemas, "weird ] name");
}

#[tokio::test]
async fn table_children_look_like_ssms() {
	let mut s = session!();
	let tables = list(&mut s, &in_db(ObjectKind::TablesFolder)).await;
	let customer = find(&tables, "sales.Customer").reference.clone();
	let folders = customer.folders();
	let folder = |k| {
		folders
			.iter()
			.find(|f| f.reference.kind == k)
			.expect("folder")
			.reference
			.clone()
	};

	let columns = list(&mut s, &folder(ObjectKind::ColumnsFolder)).await;
	assert_eq!(
		find(&columns, "CustomerId").detail.as_deref(),
		Some("(PK, int, not null)")
	);
	assert_eq!(
		find(&columns, "Email").detail.as_deref(),
		Some("(Email(nvarchar(320)), null)")
	);
	assert_eq!(
		find(&columns, "CreatedAt").detail.as_deref(),
		Some("(datetime2(3), not null)")
	);
	assert_eq!(columns[0].reference.child.as_deref(), Some("CustomerId"));
	assert_eq!(columns[0].reference.name.as_deref(), Some("Customer"));

	let keys = list(&mut s, &folder(ObjectKind::KeysFolder)).await;
	assert_eq!(find(&keys, "PK_Customer").detail.as_deref(), Some("primary key"));
	let constraints = list(&mut s, &folder(ObjectKind::ConstraintsFolder)).await;
	find(&constraints, "CK_Customer_Country");
	find(&constraints, "DF_Customer_Country");
	let indexes = list(&mut s, &folder(ObjectKind::IndexesFolder)).await;
	assert_eq!(
		find(&indexes, "PK_Customer").detail.as_deref(),
		Some("(Unique, Clustered)")
	);
	assert_eq!(
		find(&indexes, "UX_Customer_Email").detail.as_deref(),
		Some("(Unique, Non-Clustered, Filtered)")
	);
	let stats = list(&mut s, &folder(ObjectKind::StatisticsFolder)).await;
	find(&stats, "ST_Customer_Country");

	let order = find(&tables, "sales.Order").reference.clone();
	let keys = list(&mut s, &order.with_kind(ObjectKind::KeysFolder)).await;
	assert_eq!(
		find(&keys, "FK_Order_Customer").detail.as_deref(),
		Some("foreign key → sales.Customer")
	);
	let triggers = list(&mut s, &order.with_kind(ObjectKind::TriggersFolder)).await;
	find(&triggers, "TR_Order_Audit");
	let order_line = find(&tables, "sales.OrderLine").reference.clone();
	let indexes = list(&mut s, &order_line.with_kind(ObjectKind::IndexesFolder)).await;
	assert_eq!(
		find(&indexes, "NCCI_OrderLine").detail.as_deref(),
		Some("(Non-Clustered Columnstore)")
	);
}

#[tokio::test]
async fn procedure_parameters() {
	let mut s = session!();
	let procs = list(&mut s, &in_db(ObjectKind::StoredProceduresFolder)).await;
	let place = find(&procs, "sales.usp_PlaceOrder").reference.clone();
	let params = list(&mut s, &place.with_kind(ObjectKind::ParametersFolder)).await;
	assert_eq!(labels(&params), ["@CustomerId", "@Lines", "@Notes", "@OrderId"]);
	assert_eq!(
		find(&params, "@CustomerId").detail.as_deref(),
		Some("(int, Input, No default)")
	);
	assert_eq!(
		find(&params, "@Lines").detail.as_deref(),
		Some("(OrderLineList, Input, Read-only, No default)")
	);
	assert_eq!(
		find(&params, "@Notes").detail.as_deref(),
		Some("(nvarchar(1000), Input, Default)")
	);
	assert_eq!(
		find(&params, "@OrderId").detail.as_deref(),
		Some("(bigint, Input/Output, No default)")
	);
	let funcs = list(&mut s, &in_db(ObjectKind::ScalarFunctionsFolder)).await;
	let total = find(&funcs, "dbo.fnOrderTotal").reference.clone();
	let params = list(&mut s, &total.with_kind(ObjectKind::ParametersFolder)).await;
	assert_eq!(labels(&params), ["Returns", "@OrderId"]);
	assert_eq!(find(&params, "Returns").detail.as_deref(), Some("(money)"));
}

#[tokio::test]
async fn server_level_folders() {
	let mut s = session!();
	let logins = list(&mut s, &ObjectRef::server().with_kind(ObjectKind::LoginsFolder)).await;
	find(&logins, "sa");
	find(&logins, "ssmw_reader");
	let roles = list(&mut s, &ObjectRef::server().with_kind(ObjectKind::ServerRolesFolder)).await;
	find(&roles, "sysadmin");
	find(&roles, "ssmw_operators");
	let jobs = list(&mut s, &ObjectRef::server().with_kind(ObjectKind::JobsFolder)).await;
	assert_eq!(find(&jobs, "SSMW fixture job").state, NodeState::Disabled);
	let logs = list(&mut s, &ObjectRef::server().with_kind(ObjectKind::ErrorLogsFolder)).await;
	assert!(
		logs.first().is_some_and(|l| l.label.starts_with("Current - ")),
		"{:?}",
		labels(&logs)
	);
	for kind in [
		ObjectKind::CredentialsFolder,
		ObjectKind::LinkedServersFolder,
		ObjectKind::EndpointsFolder,
		ObjectKind::ServerTriggersFolder,
		ObjectKind::BackupDevicesFolder,
		ObjectKind::ExtendedEventsFolder,
		ObjectKind::AlertsFolder,
		ObjectKind::OperatorsFolder,
		ObjectKind::ProxiesFolder,
	] {
		let _ = list(&mut s, &ObjectRef::server().with_kind(kind)).await;
	}
	// The session's database didn't change while browsing other databases.
	let _ = list(&mut s, &in_db(ObjectKind::TablesFolder)).await;
	assert_eq!(s.database(), "master");
}

#[tokio::test]
async fn low_privilege_login_gets_empty_folders_not_errors() {
	if std::env::var("SSMW_TEST_SQL_SERVER").is_err() {
		eprintln!("skipped");
		return;
	}
	let mut s = connect("ssmw_reader", "Ssmw-Reader-Passw0rd!").await.expect("connect");
	let jobs = list(&mut s, &ObjectRef::server().with_kind(ObjectKind::JobsFolder)).await;
	assert_eq!(jobs, []);
	let tables = list(&mut s, &in_db(ObjectKind::TablesFolder)).await;
	find(&tables, "sales.Customer");
}

#[tokio::test]
async fn properties_of_server_database_and_table() {
	let mut s = session!();
	let value = |props: &[(String, String)], key: &str| {
		props
			.iter()
			.find(|(k, _)| k == key)
			.map_or_else(|| panic!("{key} missing: {props:?}"), |(_, v)| v.clone())
	};
	let server = MssqlBrowser
		.properties(&mut *s, &ObjectRef::server())
		.await
		.expect("server");
	assert_eq!(value(&server, "Connected as"), "sa");
	let db = MssqlBrowser
		.properties(&mut *s, &in_db(ObjectKind::Database))
		.await
		.expect("db");
	assert_eq!(value(&db, "Recovery model"), "FULL");
	let tables = list(&mut s, &in_db(ObjectKind::TablesFolder)).await;
	let customer = find(&tables, "sales.Customer").reference.clone();
	let props = MssqlBrowser.properties(&mut *s, &customer).await.expect("table");
	assert_eq!(value(&props, "Row count"), "3");
	assert_eq!(value(&props, "Description"), "People who buy things.");
	assert_eq!(value(&props, "Type"), "user table");
}

#[tokio::test]
async fn intellisense_version_changes_with_the_schema() {
	let _fixtures = support::turn(support::Turn::ReadsFixtures).await;
	let mut s = session!();
	let meta = MssqlBrowser.metadata(&mut *s, "SsmwFixtures").await.expect("metadata");
	assert_ne!(meta.version, "");
	// tempdb: other sessions' temp tables don't count, so only these steps change it.
	let steps = [
		"CREATE TABLE tempdb.dbo.ssmw_version_probe (id int);",
		"ALTER TABLE tempdb.dbo.ssmw_version_probe ADD note nvarchar(10);",
		"EXEC tempdb.sys.sp_rename N'dbo.ssmw_version_probe.note', N'remark', N'COLUMN';",
		"DROP TABLE tempdb.dbo.ssmw_version_probe;",
	];
	let mut before = MssqlBrowser.metadata_version(&mut *s, "tempdb").await.expect("version");
	for step in steps {
		// modify_date has millisecond steps on some versions: make sure the next change is later.
		tokio::time::sleep(std::time::Duration::from_millis(20)).await;
		s.query(step, &[], 0).await.expect(step);
		let after = MssqlBrowser.metadata_version(&mut *s, "tempdb").await.expect("version");
		assert_ne!(before, after, "{step}");
		before = after;
	}
	// Temp tables don't change it. Other tests change tempdb at the same time: one quiet try out of five is enough.
	let mut quiet = false;
	for i in 0..5 {
		let before = MssqlBrowser.metadata_version(&mut *s, "tempdb").await.expect("version");
		s.query(&format!("CREATE TABLE #ssmw_scratch{i} (id int);"), &[], 0)
			.await
			.expect("temp");
		let after = MssqlBrowser.metadata_version(&mut *s, "tempdb").await.expect("version");
		if before == after {
			quiet = true;
			break;
		}
	}
	assert!(quiet, "a temp table changed the version every time");
}

#[tokio::test]
async fn intellisense_offers_graph_pseudo_columns_and_keeps_hidden_periods() {
	let mut s = session!();
	s.query(
		"DROP TABLE IF EXISTS tempdb.dbo.ssmw_likes, tempdb.dbo.ssmw_person, tempdb.dbo.ssmw_history;
		 EXEC tempdb.sys.sp_executesql N'DROP VIEW IF EXISTS dbo.ssmw_people;';
		 EXEC tempdb.sys.sp_executesql N'CREATE TABLE dbo.ssmw_person (id int PRIMARY KEY, name nvarchar(50)) AS NODE;
		 CREATE TABLE dbo.ssmw_likes (since date) AS EDGE;
		 CREATE TABLE dbo.ssmw_history (id int PRIMARY KEY,
		   valid_from datetime2 GENERATED ALWAYS AS ROW START HIDDEN NOT NULL,
		   valid_to datetime2 GENERATED ALWAYS AS ROW END HIDDEN NOT NULL,
		   PERIOD FOR SYSTEM_TIME (valid_from, valid_to));';
		 EXEC tempdb.sys.sp_executesql N'CREATE VIEW dbo.ssmw_people AS SELECT * FROM dbo.ssmw_person;';",
		&[],
		0,
	)
	.await
	.expect("fixtures");
	let meta = MssqlBrowser.metadata(&mut *s, "tempdb").await;
	s.query(
		"EXEC tempdb.sys.sp_executesql N'DROP VIEW IF EXISTS dbo.ssmw_people;';
		 DROP TABLE IF EXISTS tempdb.dbo.ssmw_likes, tempdb.dbo.ssmw_person, tempdb.dbo.ssmw_history;",
		&[],
		0,
	)
	.await
	.expect("cleanup");
	let meta = meta.expect("metadata");
	let columns = |table: &str| -> Vec<String> {
		meta
			.objects
			.iter()
			.find(|o| o.name == table)
			.expect(table)
			.columns
			.iter()
			.map(|c| c.name.clone())
			.collect()
	};
	assert_eq!(columns("ssmw_person"), ["$node_id", "id", "name"]);
	assert_eq!(columns("ssmw_likes"), ["$edge_id", "$from_id", "$to_id", "since"]);
	assert_eq!(columns("ssmw_history"), ["id", "valid_from", "valid_to"]);
	assert_eq!(columns("ssmw_people"), ["$node_id", "id", "name"]);
}

#[tokio::test]
async fn intellisense_metadata_lists_schemas_objects_and_columns() {
	use ssmw_domain::metadata::ObjectType;
	let _fixtures = support::turn(support::Turn::ReadsFixtures).await;
	let mut s = session!();
	let meta = MssqlBrowser.metadata(&mut *s, "SsmwFixtures").await.expect("metadata");
	assert_eq!(meta.database, "SsmwFixtures");
	assert!(meta.schemas.iter().any(|x| x == "sales"));
	for db in ["master", "tempdb", "SsmwFixtures"] {
		assert!(meta.databases.iter().any(|d| d == db), "{db} in {:?}", meta.databases);
	}
	let customer = meta
		.objects
		.iter()
		.find(|o| o.schema == "sales" && o.name == "Customer")
		.expect("sales.Customer");
	assert_eq!(customer.kind, ObjectType::Table);
	let email = customer.columns.iter().find(|c| c.name == "Email").expect("Email");
	// An alias type has no length of its own.
	assert!(!email.type_name.contains('('), "{}", email.type_name);
	assert!(customer.columns.iter().all(|c| !c.type_name.starts_with('(')));
	assert!(
		meta
			.objects
			.iter()
			.any(|o| o.schema == "sys" && o.name == "tables" && o.kind == ObjectType::View)
	);
	assert!(meta.objects.iter().any(|o| o.kind == ObjectType::Procedure));
	assert!(
		meta.objects.iter().any(|o| o.schema == "sys" && o.name == "sp_who"),
		"system procedures"
	);
	assert!(!meta.truncated);
	let place = meta
		.objects
		.iter()
		.find(|o| o.schema == "sales" && o.name == "usp_PlaceOrder")
		.expect("procedure");
	let params: Vec<(&str, &str, bool)> = place
		.parameters
		.iter()
		.map(|p| (p.name.as_str(), p.type_name.as_str(), p.output))
		.collect();
	assert_eq!(
		params,
		vec![
			("@CustomerId", "int", false),
			("@Lines", "OrderLineList", false),
			("@Notes", "nvarchar(1000)", false),
			("@OrderId", "bigint", true),
		]
	);
	// The session's database didn't change.
	assert_eq!(s.database(), "master");
	s.close().await;
}

#[tokio::test]
async fn a_diagram_has_the_tables_and_their_keys() {
	let mut s = session!();
	let d = MssqlBrowser.diagram(&mut *s, "SsmwFixtures").await.expect("diagram");
	assert!(!d.truncated);
	let at = |label: &str| {
		let place = d.tables.iter().position(|t| t.label() == label);
		place.unwrap_or_else(|| panic!("no {label}"))
	};
	let customer = &d.tables[at("sales.Customer")];
	let id = &customer.columns[0];
	assert_eq!((id.name.as_str(), id.type_name.as_str()), ("CustomerId", "int"));
	assert!(id.primary && !id.nullable);
	let key = d
		.relations
		.iter()
		.find(|r| r.name == "FK_Order_Customer")
		.expect("the key");
	assert_eq!(
		(key.from as usize, key.to as usize),
		(at("sales.Order"), at("sales.Customer"))
	);
	assert_eq!(key.columns, [(1, 0)]);
	assert!(!key.one && !key.disabled && !d.is_optional(key));
	// One row for each line of an order: a key of two columns, neither of them alone.
	let line = &d.tables[at("sales.OrderLine")];
	let primary = line.columns.iter().filter(|c| c.primary).count();
	assert_eq!(primary, 2);
}

#[tokio::test]
async fn module_definitions_for_script_as() {
	let mut s = session!();
	let node = |kind, name: &str| ObjectRef {
		kind,
		database: Some("SsmwFixtures".into()),
		schema: Some("dbo".into()),
		name: Some(name.into()),
		child: None,
		object_id: None,
	};
	let def = MssqlBrowser
		.definition(&mut *s, &node(ObjectKind::StoredProcedure, "usp_Messages"))
		.await
		.expect("definition")
		.expect("exists");
	let text = def.definition.expect("readable");
	assert!(text.to_uppercase().contains("CREATE PROC"), "{text}");
	assert!(def.ansi_nulls && def.quoted_identifier);
	let missing = MssqlBrowser
		.definition(&mut *s, &node(ObjectKind::StoredProcedure, "no_such_proc"))
		.await
		.expect("definition");
	assert_eq!(missing, None);
	assert_eq!(s.database(), "master");
	s.close().await;
}

#[tokio::test]
async fn server_paths_for_backups() {
	let mut s = session!();
	let paths = MssqlBrowser.server_paths(&mut *s).await.expect("paths");
	assert!(paths.linux, "the dev server runs on Linux");
	assert!(paths.backup_folder().starts_with("/var/opt/mssql"), "{paths:?}");
	assert!(paths.data.is_some());
	// Before 2019 (no InstanceDefaultBackupPath) the folder comes from the registry, like SSMS reads it.
	let older = include_str!("../sql/server/paths.sql").replace(
		"CAST(SERVERPROPERTY('InstanceDefaultBackupPath') AS nvarchar(4000))",
		"CAST(NULL AS nvarchar(4000))",
	);
	assert_ne!(older, include_str!("../sql/server/paths.sql"));
	let rows = s.query(&older, &[], 1).await.expect("paths before 2019");
	let backup = rows[0].rows[0][0].as_str().map(str::to_owned);
	assert_eq!(backup.as_deref(), paths.backup.as_deref(), "the registry says the same");
	s.close().await;
}

#[tokio::test]
async fn server_file_browser_lists_folders() {
	let mut s = session!();
	let folder = MssqlBrowser.list_folder(&mut *s, "/var/opt/mssql").await.expect("list");
	assert!(
		folder.entries.iter().any(|e| e.directory && e.name == "data"),
		"{:?}",
		folder.entries
	);
	// SQL Server's list ends early when a file goes while it is read (other tests drop databases): ask again.
	let mut mdf = None;
	for _ in 0..10 {
		let data = MssqlBrowser
			.list_folder(&mut *s, "/var/opt/mssql/data")
			.await
			.expect("data");
		mdf = data.entries.into_iter().find(|e| e.name == "SsmwFixtures.mdf");
		if mdf.is_some() {
			break;
		}
	}
	let mdf = mdf.expect("mdf");
	assert!(!mdf.directory && mdf.size > 0 && mdf.modified.len() == 19);
	assert!(MssqlBrowser.list_folder(&mut *s, "").await.is_err());

	// SQL Server 2016 has no sys.dm_os_enumerate_filesystem / _fixed_drives: xp_dirtree and xp_fixeddrives instead.
	let list = include_str!("../sql/files/list.sql");
	let older = list.replace("OBJECT_ID(N'sys.dm_os_enumerate_filesystem') IS NOT NULL", "1 = 0");
	assert_ne!(older, list);
	let older_list = older.clone();
	let path = [("path", SqlParam::Text("/var/opt/mssql".into()))];
	let rows = s.query(&older, &path, 5001).await.expect("xp_dirtree");
	let names = |sets: &[ssmw_application::ports::Rows]| {
		sets[0]
			.rows
			.iter()
			.map(|r| {
				(
					r[0].as_str().unwrap_or_default().to_owned(),
					r[1].as_bool() == Some(true),
				)
			})
			.collect::<Vec<_>>()
	};
	assert!(names(&rows).contains(&("data".to_owned(), true)), "{:?}", names(&rows));
	let path = [("path", SqlParam::Text("/var/opt/mssql/data".into()))];
	let rows = s.query(&older, &path, 5001).await.expect("xp_dirtree files");
	assert!(
		names(&rows).contains(&("SsmwFixtures.mdf".to_owned(), false)),
		"{:?}",
		names(&rows)
	);
	let drives = include_str!("../sql/files/drives.sql");
	let older = drives.replace("OBJECT_ID(N'sys.dm_os_enumerate_fixed_drives') IS NOT NULL", "1 = 0");
	assert_ne!(older, drives);
	let rows = s.query(&older, &[], 100).await.expect("xp_fixeddrives");
	assert!(
		!rows[0].rows.is_empty()
			&& rows[0]
				.rows
				.iter()
				.all(|r| r[0].as_str().is_some_and(|d| d.ends_with(":\\")) && r[1].as_i64().is_some()),
		"{:?}",
		rows[0].rows
	);
	let drives = MssqlBrowser.drives(&mut *s).await.expect("drives");
	assert!(
		ssmw_domain::server::free_space(&drives, "/var/opt/mssql").is_some_and(|b| b > 0),
		"{drives:?}"
	);

	// Create folder: parents too, and again is no error.
	for _ in 0..2 {
		MssqlBrowser
			.create_folder(&mut *s, "/tmp/ssmw-create-folder/a/b")
			.await
			.expect("create folder");
	}
	let made = MssqlBrowser
		.list_folder(&mut *s, "/tmp/ssmw-create-folder/a")
		.await
		.expect("list made");
	assert!(made.entries.iter().any(|e| e.directory && e.name == "b"), "{made:?}");
	assert!(
		MssqlBrowser
			.create_folder(&mut *s, "/proc/ssmw-not-here")
			.await
			.is_err(),
		"a folder that can't be made is an error"
	);
	s.close().await;

	// On 2016 a login that isn't sysadmin is told why, instead of seeing empty folders.
	let mut reader = connect("ssmw_reader", "Ssmw-Reader-Passw0rd!").await.expect("connect");
	let path = [("path", SqlParam::Text("/var/opt/mssql".into()))];
	let refused = reader.query(&older_list, &path, 5001).await;
	assert!(
		refused.as_ref().is_err_and(|e| e.to_string().contains("sysadmin")),
		"{refused:?}"
	);
	assert!(
		MssqlBrowser
			.create_folder(&mut *reader, "/tmp/ssmw-create-folder/c")
			.await
			.is_err()
	);
	reader.close().await;
}

#[tokio::test]
async fn disk_usage_and_index_stats_of_the_fixtures() {
	let _fixtures = support::turn(support::Turn::ReadsFixtures).await;
	let mut s = session!();
	let usage = MssqlBrowser
		.disk_usage(&mut *s, "SsmwFixtures")
		.await
		.expect("disk usage");
	assert!(
		usage
			.files
			.iter()
			.any(|f| f.kind == "ROWS" && f.size_mb > 0.0 && f.used_mb.is_some())
	);
	assert!(usage.files.iter().any(|f| f.kind == "LOG"));
	let customer = usage
		.tables
		.iter()
		.find(|t| t.schema == "sales" && t.table == "Customer")
		.expect("Customer");
	assert!(
		customer.rows >= 1 && customer.reserved_kb > 0 && customer.data_kb > 0,
		"{customer:?}"
	);
	let stats = MssqlBrowser
		.index_stats(&mut *s, "SsmwFixtures", true)
		.await
		.expect("index stats");
	assert!(usage.tables_visible && stats.sizes_visible && stats.usage_visible);
	let pk = stats
		.indexes
		.iter()
		.find(|i| i.index == "PK_Customer")
		.expect("PK_Customer");
	assert!(
		pk.primary_key && pk.pages >= 1 && pk.fragmentation.is_some() && !pk.disabled && pk.page_locks,
		"{pk:?}"
	);
	let quick = MssqlBrowser
		.index_stats(&mut *s, "SsmwFixtures", false)
		.await
		.expect("index stats");
	assert!(quick.indexes.iter().all(|i| i.fragmentation.is_none()));
	s.close().await;

	// Without VIEW DATABASE STATE / VIEW SERVER STATE / CONTROL the reports degrade instead of failing.
	let mut reader = connect("ssmw_reader", "Ssmw-Reader-Passw0rd!").await.expect("connect");
	let usage = MssqlBrowser
		.disk_usage(&mut *reader, "SsmwFixtures")
		.await
		.expect("disk usage");
	assert!(
		!usage.files.is_empty() && usage.tables.is_empty() && !usage.tables_visible,
		"{usage:?}"
	);
	let stats = MssqlBrowser
		.index_stats(&mut *reader, "SsmwFixtures", true)
		.await
		.expect("index stats");
	assert!(!stats.sizes_visible && !stats.usage_visible, "{stats:?}");
	assert!(stats.indexes.iter().any(|i| i.index == "PK_Customer"));
	assert!(stats.indexes.iter().all(|i| i.fragmentation.is_none() && i.pages == 0));
	reader.close().await;
}

async fn job(s: &mut Box<dyn SqlSession>, name: &str) -> Option<ssmw_domain::agent::Job> {
	MssqlBrowser
		.jobs(&mut **s)
		.await
		.expect("jobs")
		.into_iter()
		.find(|j| j.name == name)
}

/// Polls the job list until `done` holds (Agent runs jobs asynchronously).
async fn wait_for_job(
	s: &mut Box<dyn SqlSession>,
	name: &str,
	done: impl Fn(&ssmw_domain::agent::Job) -> bool,
) -> ssmw_domain::agent::Job {
	for _ in 0..120 {
		let j = job(s, name).await.expect("job listed");
		if done(&j) {
			return j;
		}
		tokio::time::sleep(std::time::Duration::from_millis(250)).await;
	}
	panic!("{name}: {:?}", job(s, name).await);
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one job's life, step by step")]
async fn agent_jobs_run_stop_history_and_disable() {
	use ssmw_domain::agent::JobAction;
	let _agent = support::turn(support::Turn::Agent).await;
	let mut s = session!();
	let agent = s
		.query(
			"SELECT COUNT(*) AS n FROM sys.dm_server_services WHERE servicename LIKE N'SQL Server Agent%' AND status = 4;",
			&[],
			1,
		)
		.await
		.expect("agent status");
	if agent[0].rows[0][0].as_i64() != Some(1) {
		eprintln!("skipped: SQL Server Agent is not running");
		return;
	}
	let name = "ssmw test job";
	s.query(
		"IF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs WHERE name = N'ssmw test job') EXEC msdb.dbo.sp_delete_job @job_name = N'ssmw test job';
		EXEC msdb.dbo.sp_add_job @job_name = N'ssmw test job', @description = N'made by the explorer tests';
		EXEC msdb.dbo.sp_add_jobstep @job_name = N'ssmw test job', @step_name = N'wait', @subsystem = N'TSQL',
			@command = N'WAITFOR DELAY ''00:00:30'';', @on_success_action = 3;
		EXEC msdb.dbo.sp_add_jobstep @job_name = N'ssmw test job', @step_name = N'done', @subsystem = N'TSQL',
			@command = N'SELECT 1;';
		EXEC msdb.dbo.sp_add_jobserver @job_name = N'ssmw test job';",
		&[],
		0,
	)
	.await
	.expect("create job");
	let j = job(&mut s, name).await.expect("listed");
	assert!(
		j.enabled && !j.running && j.last_outcome.is_none() && j.next_run.is_none(),
		"{j:?}"
	);
	assert_eq!(j.description, "made by the explorer tests");
	assert_eq!(j.id.len(), 36);

	// Start at the second step: it finishes at once.
	MssqlBrowser
		.control_job(&mut *s, &j.id, JobAction::Start, Some("done"))
		.await
		.expect("start at step");
	let finished = wait_for_job(&mut s, name, |j| j.last_outcome.is_some() && !j.running).await;
	assert_eq!(finished.last_outcome.as_deref(), Some("Succeeded"), "{finished:?}");
	let history = MssqlBrowser.job_history(&mut *s, &j.id).await.expect("history");
	assert_eq!(history.first().map(|r| r.step_id), Some(0), "{history:?}");
	assert!(
		history
			.iter()
			.any(|r| r.step_name == "done" && r.outcome == "Succeeded")
	);
	assert!(!history.iter().any(|r| r.step_name == "wait"));

	// From the first step: it runs `wait` until stopped.
	MssqlBrowser
		.control_job(&mut *s, &j.id, JobAction::Start, None)
		.await
		.expect("start");
	let running = wait_for_job(&mut s, name, |j| j.running && j.current_step.is_some()).await;
	assert_eq!(running.current_step, Some((1, "wait".to_owned())), "{running:?}");
	assert_eq!(running.status, "Executing");
	assert!(
		MssqlBrowser
			.control_job(&mut *s, &j.id, JobAction::Start, None)
			.await
			.is_err(),
		"already running"
	);
	MssqlBrowser
		.control_job(&mut *s, &j.id, JobAction::Stop, None)
		.await
		.expect("stop");
	let stopped = wait_for_job(&mut s, name, |j| {
		!j.running && j.last_outcome.as_deref() == Some("Canceled")
	})
	.await;
	assert!(
		stopped.last_run.is_some() && stopped.last_duration_s.is_some(),
		"{stopped:?}"
	);

	// SQLAgentReaderRole sees every job and its history through the msdb procedures (no table access).
	s.query(
		"IF SUSER_ID(N'ssmw_agent_reader') IS NULL
			CREATE LOGIN ssmw_agent_reader WITH PASSWORD = N'Ssmw-Agent-Reader-Passw0rd!', CHECK_POLICY = OFF;
		EXEC (N'USE msdb; IF USER_ID(N''ssmw_agent_reader'') IS NULL CREATE USER ssmw_agent_reader;
			ALTER ROLE SQLAgentReaderRole ADD MEMBER ssmw_agent_reader;');",
		&[],
		0,
	)
	.await
	.expect("agent reader login");
	let mut reader = connect("ssmw_agent_reader", "Ssmw-Agent-Reader-Passw0rd!")
		.await
		.expect("connect");
	let seen = job(&mut reader, name).await.expect("reader sees the job");
	assert_eq!(seen.last_outcome.as_deref(), Some("Canceled"));
	let history = MssqlBrowser
		.job_history(&mut *reader, &j.id)
		.await
		.expect("reader history");
	assert!(history.iter().any(|r| r.step_id == 0), "{history:?}");
	reader.close().await;

	MssqlBrowser
		.control_job(&mut *s, &j.id, JobAction::Disable, None)
		.await
		.expect("disable");
	assert!(!job(&mut s, name).await.expect("listed").enabled);
	MssqlBrowser
		.control_job(&mut *s, &j.id, JobAction::Enable, None)
		.await
		.expect("enable");
	assert!(job(&mut s, name).await.expect("listed").enabled);
	s.query("EXEC msdb.dbo.sp_delete_job @job_name = N'ssmw test job';", &[], 0)
		.await
		.expect("delete job");
	s.close().await;
}

#[tokio::test]
async fn activity_monitor_server_counters() {
	let mut s = session!();
	let first = MssqlBrowser.server_stats(&mut *s, true).await.expect("stats");
	assert!(
		first.visible && first.sampled_ms > 0 && first.batch_requests > 0,
		"{first:?}"
	);
	assert!(first.cpu_ms.is_some() && first.schedulers > 0);
	assert!(
		first
			.files
			.iter()
			.any(|f| f.database == "SsmwFixtures" && f.kind == "ROWS")
	);
	assert!(first.files.iter().any(|f| f.kind == "LOG"));
	// The batch counter can lag a moment behind under load: poll briefly.
	let mut second = first.clone();
	let mut rates = None;
	for _ in 0..20 {
		s.query("SELECT COUNT(*) FROM sys.objects;", &[], 1)
			.await
			.expect("work");
		tokio::time::sleep(std::time::Duration::from_millis(100)).await;
		second = MssqlBrowser.server_stats(&mut *s, true).await.expect("stats");
		rates = second.rates_since(&first).filter(|r| r.batch_requests > 0.0);
		if rates.is_some() {
			break;
		}
	}
	let rates = rates.expect("the batch counter moved");
	assert!(rates.batch_requests > 0.0 && rates.cpu_percent.is_some(), "{rates:?}");
	assert!(
		second
			.expensive
			.iter()
			.all(|q| q.executions > 0 && !q.text.starts_with("-- name: activity."))
	);
	let without = MssqlBrowser.server_stats(&mut *s, false).await.expect("stats");
	assert_eq!(without.expensive, []);
	s.close().await;

	// Without VIEW SERVER STATE: only the flag.
	let mut reader = connect("ssmw_reader", "Ssmw-Reader-Passw0rd!").await.expect("connect");
	let hidden = MssqlBrowser.server_stats(&mut *reader, true).await.expect("stats");
	assert!(
		!hidden.visible && hidden.waits.is_empty() && hidden.files.is_empty(),
		"{hidden:?}"
	);
	reader.close().await;
}

#[tokio::test]
async fn edit_top_rows_round_trip() {
	use ssmw_domain::edit::RowEdit;
	let _fixtures = support::turn(support::Turn::ChangesFixtures).await;
	let mut s = session!();
	s.query(
		"IF OBJECT_ID(N'SsmwFixtures.dbo.EditMe') IS NOT NULL DROP TABLE SsmwFixtures.dbo.EditMe;
		CREATE TABLE SsmwFixtures.dbo.EditMe (Id int IDENTITY PRIMARY KEY, Name nvarchar(20) NULL,
			At datetime NOT NULL DEFAULT '20240101', Flag bit NOT NULL DEFAULT 0, Total AS Id * 2, Data varbinary(4) NULL);
		INSERT SsmwFixtures.dbo.EditMe (Name, Data) VALUES (N'a', 0x01), (N'O''b', NULL);",
		&[],
		0,
	)
	.await
	.expect("table");
	let t = MssqlBrowser
		.edit_rows(&mut *s, "SsmwFixtures", "dbo", "EditMe", 200)
		.await
		.expect("rows");
	assert!(t.key.as_deref().is_some_and(|k| k.starts_with("PK")), "{t:?}");
	let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
	assert_eq!(names, ["Id", "Name", "At", "Flag", "Total", "Data"]);
	assert!(!t.columns[0].editable() && t.columns[0].in_key() && !t.columns[4].editable() && t.columns[1].editable());
	assert_eq!(t.rows.len(), 2);
	assert_eq!(t.rows[0][1].as_deref(), Some("a"));
	assert_eq!(t.rows[0][3].as_deref(), Some("False"));
	assert_eq!(t.rows[0][5].as_deref(), Some("0x01"));

	// The editor's script, run as written: update, insert, delete — then read back.
	let edits = [
		RowEdit::Update {
			original: t.rows[0].clone(),
			changes: vec![
				(1, Some("changed".into())),
				(2, t.rows[0][2].clone()),
				(3, Some("True".into())),
			],
			opaque: vec![],
		},
		RowEdit::Insert {
			values: vec![(1, Some("new".into())), (5, Some("0xBEEF".into()))],
		},
		RowEdit::Delete {
			original: t.rows[1].clone(),
			opaque: vec![],
		},
	];
	let script = ssmw_scripting::edit::edit_script(None, "dbo", "EditMe", &t, &edits).expect("script");
	let batch = format!("USE SsmwFixtures;\n{}", script.replace("GO\n", ""));
	s.query(&batch, &[], 0).await.expect("apply");
	let after = MssqlBrowser
		.edit_rows(&mut *s, "SsmwFixtures", "dbo", "EditMe", 200)
		.await
		.expect("rows");
	let names: Vec<Option<&str>> = after.rows.iter().map(|r| r[1].as_deref()).collect();
	assert_eq!(names, [Some("changed"), Some("new")]);
	assert_eq!(after.rows[0][2], t.rows[0][2], "datetime survives the round trip");
	assert_eq!(after.rows[1][5].as_deref(), Some("0xBEEF"));

	// A row someone else removed: nothing is saved.
	let stale = [
		RowEdit::Update {
			original: after.rows[0].clone(),
			changes: vec![(1, Some("again".into()))],
			opaque: vec![],
		},
		RowEdit::Delete {
			original: t.rows[1].clone(),
			opaque: vec![],
		},
	];
	let script = ssmw_scripting::edit::edit_script(None, "dbo", "EditMe", &after, &stale).expect("script");
	let batch = format!("USE SsmwFixtures;\n{}", script.replace("GO\n", ""));
	assert!(s.query(&batch, &[], 0).await.is_err(), "stale delete must fail");
	let unchanged = MssqlBrowser
		.edit_rows(&mut *s, "SsmwFixtures", "dbo", "EditMe", 200)
		.await
		.expect("rows");
	assert_eq!(unchanged.rows[0][1].as_deref(), Some("changed"), "rolled back");

	// Someone else changed the value since it was read: the update doesn't overwrite it (optimistic concurrency).
	s.query(
		"UPDATE SsmwFixtures.dbo.EditMe SET Name = N'theirs' WHERE Name = N'changed';",
		&[],
		0,
	)
	.await
	.expect("their change");
	let lost = [RowEdit::Update {
		original: unchanged.rows[0].clone(),
		changes: vec![(1, Some("mine".into()))],
		opaque: vec![],
	}];
	let script = ssmw_scripting::edit::edit_script(None, "dbo", "EditMe", &unchanged, &lost).expect("script");
	let batch = format!("USE SsmwFixtures;\n{}", script.replace("GO\n", ""));
	assert!(
		s.query(&batch, &[], 0).await.is_err(),
		"their change must not be overwritten"
	);
	s.query("USE master; DROP TABLE SsmwFixtures.dbo.EditMe;", &[], 0)
		.await
		.expect("drop");
	s.close().await;
}

#[tokio::test]
async fn error_logs_of_sql_server_and_agent() {
	use ssmw_domain::logs::LogKind;
	let mut s = session!();
	let archives = MssqlBrowser
		.log_archives(&mut *s, LogKind::SqlServer)
		.await
		.expect("archives");
	assert!(
		archives
			.iter()
			.any(|a| a.archive == 0 && a.size_bytes > 0 && a.date.starts_with("20")),
		"{archives:?}"
	);
	let all = MssqlBrowser
		.read_log(&mut *s, LogKind::SqlServer, 0, None, None)
		.await
		.expect("log");
	assert!(!all.entries.is_empty() && all.entries.iter().all(|e| !e.date.is_empty()));
	assert!(all.entries.windows(2).all(|w| w[0].date >= w[1].date), "newest first");
	let found = MssqlBrowser
		.read_log(&mut *s, LogKind::SqlServer, 0, Some("microsoft SQL server"), Some(3650))
		.await
		.expect("search");
	// The search is case-insensitive, like SSMS's filter.
	assert!(
		found
			.entries
			.iter()
			.all(|e| e.text.to_lowercase().contains("microsoft sql server"))
			&& !found.entries.is_empty()
	);
	let agent = MssqlBrowser
		.log_archives(&mut *s, LogKind::Agent)
		.await
		.expect("agent archives");
	assert!(agent.iter().any(|a| a.archive == 0));
	MssqlBrowser
		.read_log(&mut *s, LogKind::Agent, 0, None, Some(7))
		.await
		.expect("agent log");
	s.close().await;
}

#[tokio::test]
async fn server_configuration_options_and_a_change() {
	let _configuration = support::turn(support::Turn::Configuration).await;
	let mut s = session!();
	let before = MssqlBrowser.configurations(&mut *s).await.expect("options");
	assert!(before.can_alter && before.options.len() > 50);
	let cost = before
		.options
		.iter()
		.find(|o| o.name == "cost threshold for parallelism")
		.expect("cost threshold")
		.clone();
	assert!(cost.advanced && cost.dynamic && cost.maximum > cost.minimum);
	// The generated script, run as written; put back before checking, so a failed check leaves the server as it was.
	let run = |script: String| script.replace("GO\n", "");
	let changed =
		ssmw_scripting::configure::configure_script(&before.options, &[(cost.name.clone(), cost.value + 1)], false);
	s.query(&run(changed), &[], 0).await.expect("configure");
	let after = MssqlBrowser.configurations(&mut *s).await.expect("options");
	let back = ssmw_scripting::configure::configure_script(&after.options, &[(cost.name.clone(), cost.value)], false);
	s.query(&run(back), &[], 0).await.expect("put back");
	let now = after.options.iter().find(|o| o.id == cost.id).expect("option");
	assert_eq!((now.value, now.value_in_use), (cost.value + 1, cost.value + 1));
	let shown = |c: &ssmw_domain::server::Configurations| {
		c.options
			.iter()
			.find(|o| o.name == "show advanced options")
			.map(|o| o.value_in_use)
	};
	assert_eq!(shown(&after), shown(&before), "show advanced options as it was");
	// A value RECONFIGURE refuses is put back: nothing stays pending. 'allow updates' is refused once changed and has
	// done nothing since SQL Server 2005, so the test can't hurt the server even if it went through.
	let refused = ssmw_scripting::configure::configure_script(&before.options, &[("allow updates".into(), 1)], false);
	let outcome = s.query(&run(refused), &[], 0).await;
	let unchanged = MssqlBrowser.configurations(&mut *s).await.expect("options");
	let allow = |c: &ssmw_domain::server::Configurations| {
		c.options
			.iter()
			.find(|o| o.name == "allow updates")
			.map(|o| (o.value, o.value_in_use))
	};
	assert_eq!(allow(&unchanged), allow(&before), "the refused value was put back");
	assert!(outcome.is_err(), "RECONFIGURE refuses a change to allow updates");
	s.close().await;
}

#[tokio::test]
async fn new_database_script_creates_it() {
	use ssmw_domain::database::{Growth, NewDatabase, NewFile, RecoveryModel};
	let mut s = session!();
	let paths = MssqlBrowser.server_paths(&mut *s).await.expect("paths");
	let dir = paths.data.clone().expect("default data path");
	let sep = paths.separator();
	let name = format!("SsmwNew{}", std::process::id());
	let file = |logical: String, log: bool, ext: &str| NewFile {
		path: format!("{}{sep}{logical}.{ext}", dir.trim_end_matches(['/', '\\'])),
		logical_name: logical,
		log,
		size_mb: 8,
		growth: if log {
			Growth::Percent(10)
		} else {
			Growth::Megabytes(16)
		},
		max_size_mb: None,
	};
	let db = NewDatabase {
		name: name.clone(),
		owner: Some("sa".into()),
		files: vec![
			file(name.clone(), false, "mdf"),
			file(format!("{name}_log"), true, "ldf"),
		],
		collation: Some("Latin1_General_100_CI_AS_SC".into()),
		recovery: Some(RecoveryModel::Simple),
		compatibility: Some(140),
	};
	assert_eq!(db.problems(), Vec::<String>::new());
	let script = ssmw_scripting::database::create_database_script(&db).expect("script");
	for batch in script.split("GO\n").filter(|b| !b.trim().is_empty()) {
		s.query(batch, &[], 0).await.expect("batch");
	}
	let sets = s
		.query(
			"SELECT recovery_model_desc, compatibility_level, collation_name, SUSER_SNAME(owner_sid) AS owner FROM sys.databases WHERE name = @name;",
			&[("name", ssmw_application::ports::SqlParam::Text(name.clone()))],
			1,
		)
		.await
		.expect("check");
	let row: Vec<String> = sets[0].rows[0]
		.iter()
		.map(|v| v.as_str().map_or_else(|| format!("{v:?}"), str::to_owned))
		.collect();
	assert_eq!(row[0], "SIMPLE");
	assert!(row[1].contains("140"), "{row:?}");
	assert_eq!(row[2], "Latin1_General_100_CI_AS_SC");
	assert_eq!(row[3], "sa");
	s.query(&format!("DROP DATABASE [{name}];"), &[], 0)
		.await
		.expect("drop");
	s.close().await;
}

#[tokio::test]
async fn find_objects_across_databases() {
	let _databases = support::turn(support::Turn::ReadsDatabases).await;
	let mut s = session!();
	let (found, more) = MssqlBrowser.find(&mut *s, "custom", 500).await.expect("find");
	assert!(!more);
	let customer = found
		.iter()
		.find(|n| n.reference.database.as_deref() == Some("SsmwFixtures") && n.label == "sales.Customer")
		.unwrap_or_else(|| panic!("sales.Customer in {found:?}"));
	assert_eq!(customer.reference.kind, ObjectKind::Table);
	assert!(customer.reference.object_id.is_some() && customer.expandable);
	// LIKE wildcards in the text are literal.
	let (none, _) = MssqlBrowser.find(&mut *s, "%", 500).await.expect("find");
	assert_eq!(none, Vec::new());
	let (one, more) = MssqlBrowser.find(&mut *s, "e", 1).await.expect("find");
	assert!(one.len() == 1 && more, "capped");
	s.close().await;
}

#[tokio::test]
async fn service_broker_storage_replication_and_always_on_nodes() {
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let mut s = session!();
	let db = format!("SsmwNodes{}", std::process::id());
	s.query(&format!("CREATE DATABASE [{db}];"), &[], 0)
		.await
		.expect("database");
	s.query(
		&format!(
			"EXEC [{db}].sys.sp_executesql N'
			CREATE MESSAGE TYPE [//ssmw/Ping] VALIDATION = WELL_FORMED_XML;
			CREATE CONTRACT [//ssmw/Contract] ([//ssmw/Ping] SENT BY INITIATOR);
			CREATE QUEUE dbo.PingQueue;
			CREATE SERVICE [//ssmw/Service] ON QUEUE dbo.PingQueue ([//ssmw/Contract]);
			CREATE PARTITION FUNCTION pf_year (int) AS RANGE RIGHT FOR VALUES (2024, 2025);
			CREATE PARTITION SCHEME ps_year AS PARTITION pf_year ALL TO ([PRIMARY]);';"
		),
		&[],
		0,
	)
	.await
	.expect("objects");
	let folder = |kind: ObjectKind| ObjectRef {
		kind,
		database: Some(db.clone()),
		schema: None,
		name: None,
		child: None,
		object_id: None,
	};
	let labels_of = |nodes: Vec<ObjectNode>| nodes.into_iter().map(|n| n.label).collect::<Vec<_>>();
	assert_eq!(
		labels_of(list(&mut s, &folder(ObjectKind::MessageTypesFolder)).await),
		["//ssmw/Ping"]
	);
	assert_eq!(
		labels_of(list(&mut s, &folder(ObjectKind::ContractsFolder)).await),
		["//ssmw/Contract"]
	);
	assert_eq!(
		labels_of(list(&mut s, &folder(ObjectKind::QueuesFolder)).await),
		["dbo.PingQueue"]
	);
	let services = list(&mut s, &folder(ObjectKind::BrokerServicesFolder)).await;
	assert_eq!(services[0].detail.as_deref(), Some("dbo.PingQueue"));
	let filegroups = list(&mut s, &folder(ObjectKind::FilegroupsFolder)).await;
	assert_eq!(filegroups[0].label, "PRIMARY");
	assert_eq!(filegroups[0].detail.as_deref(), Some("default, 1 file"));
	let functions = list(&mut s, &folder(ObjectKind::PartitionFunctionsFolder)).await;
	assert_eq!(functions[0].detail.as_deref(), Some("3 partitions, range right"));
	assert_eq!(
		labels_of(list(&mut s, &folder(ObjectKind::PartitionSchemesFolder)).await),
		["ps_year"]
	);
	assert_eq!(list(&mut s, &folder(ObjectKind::FullTextCatalogsFolder)).await, []);
	// Server level: listed without error (none on the dev server).
	let server = |kind: ObjectKind| ObjectRef {
		kind,
		..ObjectRef::server()
	};
	assert_eq!(list(&mut s, &server(ObjectKind::AvailabilityGroupsFolder)).await, []);
	assert_eq!(list(&mut s, &server(ObjectKind::PublicationsFolder)).await, []);
	s.query(
		&format!("ALTER DATABASE [{db}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE [{db}];"),
		&[],
		0,
	)
	.await
	.expect("drop");
	s.close().await;
}

/// Runs a script batch by batch, failing on any error.
async fn run_batches(s: &mut Box<dyn SqlSession>, script: &str) {
	for batch in ssmw_tsql::split_batches(script, &ssmw_tsql::SplitOptions::default()).expect("split") {
		s.query(&batch.text, &[], 0)
			.await
			.unwrap_or_else(|e| panic!("{e}\n---\n{}", batch.text));
	}
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn logins_and_users_script_back() {
	use ssmw_domain::metadata::{ScriptAction, ScriptFacts, UserAuthentication};
	use ssmw_scripting::principal::{login_script, user_script};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let login = format!("ssmw_login_{stamp}");
	let loose = format!("ssmw_loose_{stamp}");
	run_batches(
		&mut s,
		&format!(
			"CREATE LOGIN [{login}] WITH PASSWORD = N'Pw-{stamp}-xY1!', DEFAULT_DATABASE = [tempdb], CHECK_POLICY = OFF;\n\
			 GO\nUSE [tempdb];\nGO\nCREATE USER [{login}] FOR LOGIN [{login}] WITH DEFAULT_SCHEMA = [guest];\n\
			 GO\nCREATE USER [{loose}] WITHOUT LOGIN;\nGO\nUSE [master];"
		),
	)
	.await;
	let login_node = ObjectRef {
		kind: ObjectKind::Login,
		name: Some(login.clone()),
		..ObjectRef::server()
	};
	let user_node = |name: &str| ObjectRef {
		kind: ObjectKind::User,
		database: Some("tempdb".into()),
		name: Some(name.to_owned()),
		..ObjectRef::server()
	};
	let principal = |p: Option<ScriptFacts>| p.expect("found");
	// Users first: dropping the login leaves its user orphaned.
	let Some(ScriptFacts::User(user)) = MssqlBrowser
		.script_facts(&mut *s, &user_node(&login))
		.await
		.expect("user")
	else {
		panic!("a user");
	};
	assert_eq!(user.authentication, UserAuthentication::Instance);
	assert_eq!(user.login.as_deref(), Some(login.as_str()));
	assert_eq!(user.default_schema.as_deref(), Some("guest"));
	let ScriptFacts::Login(def) = principal(MssqlBrowser.script_facts(&mut *s, &login_node).await.expect("login")) else {
		panic!("a login");
	};
	assert_eq!(def.default_database.as_deref(), Some("tempdb"));
	assert!(!def.check_policy && !def.disabled);
	// DROP and CREATE of each runs, and they come back the same (the login now disabled, as scripted).
	run_batches(
		&mut s,
		&format!(
			"USE [tempdb];\nGO\n{}",
			user_script(&user, ScriptAction::Drop, None).expect("drop user")
		),
	)
	.await;
	run_batches(
		&mut s,
		&login_script(&def, ScriptAction::DropAndCreate, None).expect("login script"),
	)
	.await;
	run_batches(
		&mut s,
		&format!(
			"USE [tempdb];\nGO\n{}",
			user_script(&user, ScriptAction::Create, None).expect("user script")
		),
	)
	.await;
	let ScriptFacts::Login(again) = principal(MssqlBrowser.script_facts(&mut *s, &login_node).await.expect("login"))
	else {
		panic!("a login");
	};
	assert_eq!(again, ssmw_domain::metadata::LoginDefinition { disabled: true, ..def });
	assert_eq!(
		MssqlBrowser
			.script_facts(&mut *s, &user_node(&login))
			.await
			.expect("user"),
		Some(ScriptFacts::User(user))
	);
	let Some(ScriptFacts::User(loose_user)) = MssqlBrowser
		.script_facts(&mut *s, &user_node(&loose))
		.await
		.expect("loose")
	else {
		panic!("a user");
	};
	assert_eq!(
		user_script(&loose_user, ScriptAction::Create, None).expect("loose"),
		format!("CREATE USER [{loose}] WITHOUT LOGIN WITH DEFAULT_SCHEMA = [dbo];\nGO\n")
	);
	let dbo = MssqlBrowser
		.script_facts(&mut *s, &user_node("dbo"))
		.await
		.expect("dbo");
	assert!(matches!(dbo, Some(ScriptFacts::User(u)) if u.built_in));
	let sa = ObjectRef {
		name: Some("sa".into()),
		..login_node.clone()
	};
	let sa = MssqlBrowser.script_facts(&mut *s, &sa).await.expect("sa");
	assert!(matches!(sa, Some(ScriptFacts::Login(l)) if l.built_in));
	run_batches(
		&mut s,
		&format!(
			"USE [tempdb];\nGO\nDROP USER [{login}];\nGO\nDROP USER [{loose}];\nGO\nUSE [master];\nGO\nDROP LOGIN [{login}];"
		),
	)
	.await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one end-to-end scenario")]
async fn schemas_synonyms_sequences_types_and_roles_script_back() {
	use ssmw_domain::metadata::{ScriptAction, ScriptFacts};
	use ssmw_scripting::object::script_object;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let schema = format!("ssmw_s{stamp}");
	let role = format!("ssmw_r{stamp}");
	let server_role = format!("ssmw_sr{stamp}");
	// Types of tables have it since SQL Server 2019.
	let major = "SELECT CAST(SERVERPROPERTY('ProductMajorVersion') AS int);";
	let major = s.query(major, &[], 1).await.expect("version")[0].rows[0][0].as_i64();
	let include = |column: &str| match major {
		Some(15..) => format!(" INCLUDE ({column})"),
		_ => String::new(),
	};
	run_batches(
		&mut s,
		&format!(
			"USE [tempdb];\nGO\nCREATE ROLE [{role}];\nGO\nCREATE SCHEMA [{schema}] AUTHORIZATION [{role}];\nGO\n\
			 CREATE TYPE [{schema}].[Email] FROM nvarchar(320) NOT NULL;\nGO\nCREATE TYPE [{schema}].[Counter] FROM bigint;\nGO\n\
			 CREATE TYPE [{schema}].[Rows] AS TABLE (id int IDENTITY(5, 2) NOT NULL PRIMARY KEY CLUSTERED (id DESC) \
			 WITH (IGNORE_DUP_KEY = ON), g uniqueidentifier ROWGUIDCOL NOT NULL DEFAULT (NEWID()), n nvarchar(20) COLLATE \
			 Latin1_General_BIN2 NULL CHECK (n <> N''), a int NOT NULL, b [{schema}].[Counter] NULL, c AS (a * 2) \
			 PERSISTED NOT NULL, UNIQUE NONCLUSTERED (a, g DESC), INDEX [by b] UNIQUE NONCLUSTERED (b DESC){} \
			 WHERE b > 1, CHECK (a < 10));\nGO\n\
			 CREATE SEQUENCE [{schema}].[Seq] AS decimal(12, 0) START WITH 5 INCREMENT BY -2 MINVALUE -100 MAXVALUE 100 CYCLE CACHE 7;\nGO\n\
			 CREATE SEQUENCE [{schema}].[Plain] AS [{schema}].[Counter];\nGO\n\
			 CREATE SYNONYM [{schema}].[Far] FOR [SsmwFixtures]..[Customer];\nGO\n\
			 USE [master];\nGO\nCREATE SERVER ROLE [{server_role}];",
			include("n")
		),
	)
	.await;
	let node = |kind: ObjectKind, schema_name: Option<&str>, name: &str| ObjectRef {
		kind,
		database: (!matches!(kind, ObjectKind::ServerRole)).then(|| "tempdb".to_owned()),
		schema: schema_name.map(str::to_owned),
		name: Some(name.to_owned()),
		..ObjectRef::server()
	};
	let mut nodes = vec![
		node(ObjectKind::Type, Some(&schema), "Email"),
		node(ObjectKind::Sequence, Some(&schema), "Seq"),
		node(ObjectKind::Synonym, Some(&schema), "Far"),
		node(ObjectKind::ServerRole, None, &server_role),
	];
	// The schema and its role last: they are dropped and created once the objects in them are back.
	let mut facts = Vec::new();
	for n in &nodes {
		facts.push(
			MssqlBrowser
				.script_facts(&mut *s, n)
				.await
				.expect("facts")
				.expect("found"),
		);
	}
	for (n, f) in nodes.iter().zip(&facts) {
		let place = n.database.as_deref().or(Some("master"));
		run_batches(
			&mut s,
			&script_object(f, ScriptAction::DropAndCreate, place).expect("script"),
		)
		.await;
		let again = MssqlBrowser
			.script_facts(&mut *s, n)
			.await
			.expect("facts")
			.expect("back");
		assert_eq!(&again, f, "{:?} scripts back the same", n.kind);
	}
	let Some(ScriptFacts::Sequence(seq)) = facts.get(1) else {
		panic!("a sequence");
	};
	assert_eq!(
		(
			seq.type_sql.as_str(),
			seq.start.as_str(),
			seq.increment.as_str(),
			seq.cycle
		),
		("decimal(12, 0)", "5", "-2", true)
	);
	let plain = MssqlBrowser
		.script_facts(&mut *s, &node(ObjectKind::Sequence, Some(&schema), "Plain"))
		.await
		.expect("plain")
		.expect("found");
	let plain = script_object(&plain, ScriptAction::Create, None).expect("plain");
	assert!(
		plain.contains(&format!("AS [{schema}].[Counter]")) && plain.contains("\n\tCACHE;"),
		"{plain}"
	);
	let table_type = MssqlBrowser
		.script_facts(&mut *s, &node(ObjectKind::Type, Some(&schema), "Rows"))
		.await
		.expect("rows")
		.expect("found");
	let script = script_object(&table_type, ScriptAction::DropAndCreate, Some("tempdb")).expect("script");
	run_batches(&mut s, &script).await;
	let again = MssqlBrowser
		.script_facts(&mut *s, &node(ObjectKind::Type, Some(&schema), "Rows"))
		.await
		.expect("rows")
		.expect("back");
	assert_eq!(
		script,
		script_object(&again, ScriptAction::DropAndCreate, Some("tempdb")).expect("script")
	);
	for part in [
		"\t[id] int IDENTITY(5, 2) NOT NULL,\n".to_owned(),
		"\t[g] uniqueidentifier ROWGUIDCOL NOT NULL DEFAULT (newid()),\n".to_owned(),
		"\t[n] nvarchar(20) COLLATE Latin1_General_BIN2 NULL,\n".to_owned(),
		format!("\t[b] [{schema}].[Counter] NULL,\n"),
		"\t[c] AS ([a]*(2)) PERSISTED NOT NULL,\n".to_owned(),
		"\tPRIMARY KEY CLUSTERED ([id] DESC) WITH (IGNORE_DUP_KEY = ON),\n".to_owned(),
		"\tUNIQUE NONCLUSTERED ([a] ASC, [g] DESC),\n".to_owned(),
		format!(
			"\tINDEX [by b] UNIQUE NONCLUSTERED ([b] DESC){} WHERE ([b]>(1)),\n",
			include("[n]")
		),
		"\tCHECK ([a]<(10)),\n\tCHECK ([n]<>N'')\n);".to_owned(),
	] {
		assert!(script.contains(&part), "{part}\n---\n{script}");
	}
	for (kind, name) in [(ObjectKind::Schema, "dbo"), (ObjectKind::DatabaseRole, "db_owner")] {
		let f = MssqlBrowser
			.script_facts(&mut *s, &node(kind, None, name))
			.await
			.expect("facts")
			.expect("found");
		assert!(
			script_object(&f, ScriptAction::Create, None).is_err(),
			"{name} is built in"
		);
	}
	// Schema and role: script them, drop everything, and bring both back from the scripts.
	nodes = vec![
		node(ObjectKind::Schema, None, &schema),
		node(ObjectKind::DatabaseRole, None, &role),
	];
	let mut scripts = Vec::new();
	for n in &nodes {
		let f = MssqlBrowser
			.script_facts(&mut *s, n)
			.await
			.expect("facts")
			.expect("found");
		scripts.push((
			f.clone(),
			script_object(&f, ScriptAction::Create, Some("tempdb")).expect("script"),
		));
	}
	assert!(
		scripts[0].1.contains(&format!("AUTHORIZATION [{role}]")),
		"{}",
		scripts[0].1
	);
	run_batches(
		&mut s,
		&format!(
			"USE [tempdb];\nGO\nDROP SYNONYM [{schema}].[Far];\nDROP SEQUENCE [{schema}].[Seq];\n\
			 DROP SEQUENCE [{schema}].[Plain];\nDROP TYPE [{schema}].[Email];\nDROP TYPE [{schema}].[Rows];\nDROP TYPE [{schema}].[Counter];\n\
			 DROP SCHEMA [{schema}];\nDROP ROLE [{role}];"
		),
	)
	.await;
	run_batches(&mut s, &scripts[1].1).await;
	run_batches(&mut s, &scripts[0].1).await;
	for (n, (f, _)) in nodes.iter().zip(&scripts) {
		let again = MssqlBrowser
			.script_facts(&mut *s, n)
			.await
			.expect("facts")
			.expect("back");
		assert_eq!(&again, f);
	}
	run_batches(
		&mut s,
		&format!("USE [tempdb];\nGO\nDROP SCHEMA [{schema}];\nDROP ROLE [{role}];\nGO\nUSE [master];\nGO\nDROP SERVER ROLE [{server_role}];"),
	)
	.await;
}

#[tokio::test]
async fn jobs_script_back() {
	use ssmw_domain::metadata::{ScriptAction, ScriptFacts};
	use ssmw_scripting::object::script_object;
	let _agent = support::turn(support::Turn::Agent).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let name = format!("ssmw_job'{stamp}");
	let quoted = name.replace('\'', "''");
	run_batches(
		&mut s,
		&format!(
			"USE [msdb];\nGO\nDECLARE @id uniqueidentifier;\n\
			 EXEC msdb.dbo.sp_add_job @job_name = N'{quoted}', @enabled = 0, @description = N'Nightly ''work''',\n\
			 \t@category_name = N'Database Maintenance', @notify_level_eventlog = 3, @job_id = @id OUTPUT;\n\
			 EXEC msdb.dbo.sp_add_jobstep @job_id = @id, @step_name = N'First', @subsystem = N'TSQL',\n\
			 \t@command = N'SELECT N''it''s'';', @database_name = N'tempdb', @on_success_action = 4,\n\
			 \t@on_success_step_id = 2, @retry_attempts = 2, @retry_interval = 5;\n\
			 EXEC msdb.dbo.sp_add_jobstep @job_id = @id, @step_name = N'Second', @subsystem = N'CmdExec',\n\
			 \t@command = N'echo done', @cmdexec_success_code = 1;\n\
			 EXEC msdb.dbo.sp_add_jobschedule @job_id = @id, @name = N'Weekdays', @freq_type = 8, @freq_interval = 62,\n\
			 \t@freq_recurrence_factor = 1, @active_start_time = 23000;\n\
			 EXEC msdb.dbo.sp_add_jobserver @job_id = @id, @server_name = N'(local)';\n\
			 EXEC msdb.dbo.sp_add_job @job_name = N'{quoted}_other';\n\
			 EXEC msdb.dbo.sp_attach_schedule @job_name = N'{quoted}_other', @schedule_name = N'Weekdays';\nGO\nUSE [master];"
		),
	)
	.await;
	let node = ObjectRef {
		kind: ObjectKind::Job,
		name: Some(name.clone()),
		..ObjectRef::server()
	};
	let facts = MssqlBrowser
		.script_facts(&mut *s, &node)
		.await
		.expect("facts")
		.expect("found");
	let ScriptFacts::Job(job) = &facts else {
		panic!("a job");
	};
	assert_eq!(
		(
			job.steps.len(),
			job.schedules.len(),
			job.enabled,
			job.on_local_server,
			job.multi_server
		),
		(2, 1, false, true, false)
	);
	assert_eq!(job.steps[0].on_success_step, 2);
	let script = script_object(&facts, ScriptAction::DropAndCreate, Some("msdb")).expect("script");
	run_batches(&mut s, &script).await;
	let again = MssqlBrowser
		.script_facts(&mut *s, &node)
		.await
		.expect("facts")
		.expect("back");
	assert_eq!(again, facts, "the job scripts back the same");
	// The schedule it shares with the other job is still one schedule.
	let shared = s
		.query(
			"SELECT COUNT(*) FROM msdb.dbo.sysschedules WHERE name = N'Weekdays' AND schedule_uid = @uid",
			&[(
				"uid",
				ssmw_application::ports::SqlParam::Text(job.schedules[0].uid.clone()),
			)],
			1,
		)
		.await
		.expect("count");
	assert_eq!(shared[0].rows[0][0].as_i64(), Some(1));
	run_batches(
		&mut s,
		&script_object(&facts, ScriptAction::Drop, Some("msdb")).expect("drop"),
	)
	.await;
	assert_eq!(MssqlBrowser.script_facts(&mut *s, &node).await.expect("facts"), None);
	run_batches(
		&mut s,
		&format!("EXEC msdb.dbo.sp_delete_job @job_name = N'{quoted}_other', @delete_unused_schedule = 1;"),
	)
	.await;
}

async fn found_facts(s: &mut Box<dyn SqlSession>, node: &ObjectRef) -> ssmw_domain::metadata::ScriptFacts {
	MssqlBrowser
		.script_facts(&mut **s, node)
		.await
		.expect("facts")
		.expect("found")
}

/// A script with its template parameters filled in: values as `DEFAULT`, search conditions as `1 = 0`.
fn filled(script: &str) -> String {
	let mut out = String::new();
	let mut rest = script;
	while let Some(start) = rest.find('<') {
		let end = rest[start..].find('>').map_or(rest.len(), |e| start + e + 1);
		out.push_str(&rest[..start]);
		out.push_str(if rest[start..end].starts_with("<Search Conditions") {
			"1 = 0"
		} else {
			"DEFAULT"
		});
		rest = &rest[end..];
	}
	out.push_str(rest);
	out
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "every kind of script against one fixture")]
async fn insert_update_delete_and_execute_scripts_run() {
	use ssmw_domain::metadata::{ScriptAction, ScriptFacts};
	use ssmw_scripting::object::script_object;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let schema = format!("ssmw_d{stamp}");
	run_batches(
		&mut s,
		&format!(
			"USE [tempdb];\nGO\nCREATE SCHEMA [{schema}];\nGO\n\
			 CREATE TABLE [{schema}].[Item] (Id int IDENTITY PRIMARY KEY, [Na,me] nvarchar(40) NULL DEFAULT N'x',\n\
			 \tPrice decimal(10, 2) NULL, Doubled AS Price * 2, Version rowversion);\nGO\n\
			 CREATE TABLE [{schema}].[Counter] (Id int IDENTITY);\nGO\n\
			 CREATE TABLE [{schema}].[Wide] (Id int, A int SPARSE NULL, Props xml COLUMN_SET FOR ALL_SPARSE_COLUMNS);\nGO\n\
			 CREATE TABLE [{schema}].[Person] (Name nvarchar(40) NULL) AS NODE;\nGO\nCREATE TABLE [{schema}].[Knows] AS EDGE;\nGO\n\
			 CREATE VIEW [{schema}].[Cheap] AS SELECT Id, [Na,me], Price FROM [{schema}].[Item];\nGO\n\
			 CREATE VIEW [{schema}].[People] AS SELECT * FROM [{schema}].[Person];\nGO\n\
			 CREATE TYPE [{schema}].[Ids] AS TABLE (Id int);\nGO\n\
			 CREATE PROCEDURE [{schema}].[Add] @Name nvarchar(40), @Ids [{schema}].[Ids] READONLY, @Total decimal(10, 2) = 0.5 OUTPUT\n\
			 AS SET @Total = (SELECT COUNT(*) FROM @Ids);\nGO\nUSE [master];"
		),
	)
	.await;
	let node = |kind: ObjectKind, name: &str| ObjectRef {
		kind,
		database: Some("tempdb".into()),
		schema: Some(schema.clone()),
		name: Some(name.to_owned()),
		..ObjectRef::server()
	};
	let item = found_facts(&mut s, &node(ObjectKind::Table, "Item")).await;
	let ScriptFacts::Columns(columns) = &item else {
		panic!("columns");
	};
	assert_eq!(
		columns
			.columns
			.iter()
			.map(|c| (c.name.as_str(), c.type_sql.as_str(), c.writable))
			.collect::<Vec<_>>(),
		[
			("Id", "int", false),
			("Na,me", "nvarchar(40)", true),
			("Price", "decimal(10, 2)", true),
			("Doubled", "decimal(12, 2)", false),
			("Version", "timestamp", false),
		]
	);
	let view = found_facts(&mut s, &node(ObjectKind::View, "Cheap")).await;
	// A view over a graph table: SQL Server 2019 doesn't mark its internal columns hidden.
	let people = found_facts(&mut s, &node(ObjectKind::View, "People")).await;
	let ScriptFacts::Columns(columns) = &people else {
		panic!("columns");
	};
	assert_eq!(
		columns.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
		["Name"]
	);
	let counter = found_facts(&mut s, &node(ObjectKind::Table, "Counter")).await;
	let wide = found_facts(&mut s, &node(ObjectKind::Table, "Wide")).await;
	let person = found_facts(&mut s, &node(ObjectKind::Table, "Person")).await;
	let knows = found_facts(&mut s, &node(ObjectKind::Table, "Knows")).await;
	let insert = script_object(&knows, ScriptAction::Insert, None).expect("edge insert");
	assert!(insert.contains("(\n\t$from_id,\n\t$to_id\n)"), "{insert}");
	for (f, actions) in [
		(
			&item,
			&[ScriptAction::Insert, ScriptAction::Update, ScriptAction::Delete][..],
		),
		(
			&view,
			&[ScriptAction::Insert, ScriptAction::Update, ScriptAction::Delete][..],
		),
		(&counter, &[ScriptAction::Insert, ScriptAction::Delete][..]),
		(
			&wide,
			&[ScriptAction::Insert, ScriptAction::Update, ScriptAction::Delete][..],
		),
		(&person, &[ScriptAction::Insert, ScriptAction::Delete][..]),
		(&knows, &[ScriptAction::Delete][..]),
	] {
		for &action in actions {
			let script = script_object(f, action, Some("tempdb")).expect("script");
			run_batches(&mut s, &filled(&script)).await;
		}
	}
	assert!(script_object(&counter, ScriptAction::Update, Some("tempdb")).is_err());
	let add = found_facts(&mut s, &node(ObjectKind::StoredProcedure, "Add")).await;
	let script = script_object(&add, ScriptAction::Execute, Some("tempdb")).expect("execute");
	assert!(
		script.contains(&format!("DECLARE @Ids [{schema}].[Ids];\n")) && script.contains("\t@Total = @Total OUTPUT;"),
		"{script}"
	);
	assert!(
		script.contains("DECLARE @Name nvarchar(40);\n") && script.contains("DECLARE @Total decimal(10, 2) = 0.5;\n"),
		"{script}"
	);
	run_batches(&mut s, &script).await;
	assert!(script_object(&add, ScriptAction::Insert, None).is_err());
	run_batches(
		&mut s,
		&format!(
			"USE [tempdb];\nGO\nDROP PROCEDURE [{schema}].[Add];\nDROP TYPE [{schema}].[Ids];\nDROP VIEW [{schema}].[Cheap], [{schema}].[People];\n\
			 DROP TABLE [{schema}].[Item], [{schema}].[Counter], [{schema}].[Wide], [{schema}].[Knows], [{schema}].[Person];\nDROP SCHEMA [{schema}];\nGO\nUSE [master];"
		),
	)
	.await;
}

#[tokio::test]
async fn templates_parse_once_filled_with_their_values() {
	use ssmw_tsql::template::{fill_template, template_parameters};
	let mut s = session!();
	s.query("SET PARSEONLY ON;", &[], 0).await.expect("parseonly");
	for &(folder, name, text) in ssmw_application::templates::BUILT_IN {
		// USE runs even when parsing only: a database that exists.
		let values = template_parameters(text)
			.into_iter()
			.map(|p| {
				let value = if p.name == "database_name" {
					"tempdb".to_owned()
				} else {
					p.value
				};
				(p.name, value)
			})
			.collect::<Vec<_>>();
		let filled = fill_template(text, &values);
		assert!(template_parameters(&filled).is_empty(), "{folder}/{name}: all filled");
		for batch in ssmw_tsql::split_batches(&filled, &ssmw_tsql::SplitOptions::default()).expect("split") {
			s.query(&batch.text, &[], 0)
				.await
				.unwrap_or_else(|e| panic!("{folder}/{name}: {e}\n---\n{}", batch.text));
		}
	}
	s.query("SET PARSEONLY OFF;", &[], 0).await.expect("parseonly off");
}

#[tokio::test]
async fn plan_cache_top_queries() {
	use ssmw_domain::reports::CacheRank;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	// A statement that costs some CPU, run a few times, so it ranks high by total CPU.
	let marker = format!(
		"SELECT COUNT_BIG(*) AS ssmw_cache_{stamp} FROM sys.all_objects AS a CROSS JOIN sys.all_objects AS b \
		 WHERE a.object_id % 7 = b.object_id % 5;"
	);
	for _ in 0..3 {
		s.query(&marker, &[], 1).await.expect("marker");
	}
	let mut found = None;
	for rank in CacheRank::ALL {
		let top = MssqlBrowser
			.cached_queries(&mut *s, rank)
			.await
			.expect("cached queries");
		assert!(
			top.visible && !top.queries.is_empty() && top.queries.len() <= 50,
			"{rank:?}"
		);
		assert!(
			top
				.queries
				.iter()
				.all(|q| q.executions > 0 && !q.cached_since.is_empty() && !q.text.starts_with("-- name:")),
			"{top:?}"
		);
		// None of SSMW's own statements: this report's is cached by the first pass (its statements are pieces of the
		// file; ad hoc copies of them, run by hand, may rank).
		let own = include_str!("../sql/reports/top_cached.sql");
		assert!(
			!top
				.queries
				.iter()
				.any(|q| q.text.len() > 100 && own.contains(q.text.as_str())),
			"{rank:?}: {top:?}"
		);
		if rank == CacheRank::TotalCpu {
			found = top
				.queries
				.into_iter()
				.find(|q| q.text.contains(&format!("ssmw_cache_{stamp}")));
		}
	}
	let q = found.expect("the marker ranks among the top 50 by total CPU");
	assert!(q.executions >= 3 && q.cpu_ms >= 0.0 && q.plans >= 1, "{q:?}");
	assert_eq!(q.object, None);
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "the reports of one server, read one after the other"
)]
async fn server_dashboard_memory_and_schema_changes() {
	use ssmw_domain::reports::{SchemaAction, ServerReport, ServerReportData};
	let _fixtures = support::turn(support::Turn::ChangesFixtures).await;
	let mut s = session!();
	let ServerReportData::Dashboard(d) = MssqlBrowser
		.server_report(&mut *s, ServerReport::Dashboard)
		.await
		.expect("dashboard")
	else {
		panic!("not a dashboard");
	};
	assert!(
		d.visible && d.cpus > 0 && d.physical_memory_kb > 0 && !d.started.is_empty(),
		"{d:?}"
	);
	assert!(
		d.sessions >= 1 && d.databases >= 4 && d.databases_online <= d.databases,
		"{d:?}"
	);
	assert!(d.by_database.iter().any(|b| b.database == "master"), "{d:?}");

	for buffers in [false, true] {
		let ServerReportData::Memory(m) = MssqlBrowser
			.server_report(&mut *s, ServerReport::Memory { buffers })
			.await
			.expect("memory")
		else {
			panic!("not memory");
		};
		assert!(m.visible && m.total_kb.is_some_and(|k| k > 0), "{m:?}");
		assert!(!m.clerks.is_empty() && m.clerks.len() <= 15, "{m:?}");
		assert_eq!(m.buffers.is_some(), buffers);
		if let Some(b) = m.buffers {
			assert!(b.iter().any(|b| b.database == "master" && b.pages > 0), "{b:?}");
		}
	}

	// A view created and dropped: both are in the default trace, newest first.
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let view = format!("ssmw_schema_probe_{stamp}");
	s.query(
		&format!(
			"EXEC SsmwFixtures.sys.sp_executesql N'CREATE VIEW dbo.{view} AS SELECT 1 AS one;'; \
			 EXEC SsmwFixtures.sys.sp_executesql N'DROP VIEW dbo.{view};';"
		),
		&[],
		0,
	)
	.await
	.expect("probe view");
	// The trace writes in buffers: the changes show up within a few seconds.
	let mut c = ssmw_domain::reports::SchemaChanges::default();
	for _ in 0..40 {
		let ServerReportData::SchemaChanges(read) = MssqlBrowser
			.server_report(&mut *s, ServerReport::SchemaChanges)
			.await
			.expect("schema changes")
		else {
			panic!("not schema changes");
		};
		c = read;
		if c
			.changes
			.iter()
			.filter(|x| x.object.as_deref() == Some(view.as_str()))
			.count()
			>= 2
		{
			break;
		}
		tokio::time::sleep(std::time::Duration::from_millis(250)).await;
	}
	assert!(c.supported && c.enabled && c.visible, "{c:?}");
	assert!(c.changes.len() <= 1000 && c.changes.iter().all(|x| x.database != "tempdb"));
	assert!(c.changes.windows(2).all(|w| w[0].changed >= w[1].changed));
	let probe: Vec<_> = c
		.changes
		.iter()
		.filter(|x| x.object.as_deref() == Some(view.as_str()))
		.collect();
	assert!(
		probe
			.iter()
			.any(|x| x.action == SchemaAction::Created && x.kind == "V" && x.database == "SsmwFixtures"),
		"{probe:?}"
	);
	assert!(probe.iter().any(|x| x.action == SchemaAction::Dropped), "{probe:?}");
	s.close().await;

	// Without VIEW SERVER STATE / ALTER TRACE every report says so instead of failing.
	let mut reader = connect("ssmw_reader", "Ssmw-Reader-Passw0rd!").await.expect("connect");
	for report in [
		ServerReport::Dashboard,
		ServerReport::Memory { buffers: true },
		ServerReport::SchemaChanges,
	] {
		let data = MssqlBrowser.server_report(&mut *reader, report).await.expect("report");
		let hidden = match &data {
			ServerReportData::Dashboard(d) => !d.visible && d.by_database.is_empty(),
			ServerReportData::Memory(m) => !m.visible && m.clerks.is_empty() && m.buffers.is_none(),
			ServerReportData::SchemaChanges(c) => !c.visible && c.changes.is_empty(),
		};
		assert!(hidden, "{data:?}");
	}
	reader.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one schema, moved away in steps")]
async fn objects_types_and_xml_schemas_move_to_another_schema() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::schemas::{MovableClass, SchemaMove};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (from, to) = (format!("Ssmw]from{stamp}"), format!("Ssmw]to{stamp}"));
	let (f, t) = (from.replace(']', "]]"), to.replace(']', "]]"));
	for sql in [
		format!("CREATE SCHEMA [{f}];"),
		format!("CREATE SCHEMA [{t}];"),
		format!(
			"CREATE TABLE [{f}].Orders (id int PRIMARY KEY CHECK (id > 0), twice AS id * 2); \
			 CREATE TABLE [{f}].Held (id int); CREATE SEQUENCE [{f}].Numbers; CREATE TYPE [{f}].Phone FROM varchar(20); \
			 CREATE XML SCHEMA COLLECTION [{f}].Shape AS \
			 N'<xsd:schema xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\"><xsd:element name=\"a\"/></xsd:schema>'; \
			 GRANT SELECT ON [{f}].Orders TO guest;"
		),
		format!("CREATE VIEW [{f}].HeldView WITH SCHEMABINDING AS SELECT id FROM [{f}].Held;"),
		format!("CREATE PROCEDURE [{f}].ReadOrders AS SELECT id FROM [{f}].Orders;"),
	] {
		s.query(
			"EXEC tempdb.sys.sp_executesql @stmt;",
			&[("stmt", ssmw_application::ports::SqlParam::Text(sql))],
			0,
		)
		.await
		.expect("fixture");
	}

	let now = MssqlBrowser
		.schema_contents(&mut *s, "tempdb", &from)
		.await
		.expect("contents");
	let find = |name: &str| now.items.iter().find(|m| m.name == name).expect("listed").clone();
	assert_eq!(now.items.len(), 7, "{now:?}");
	assert!(now.schemas.contains(&to) && now.schemas.contains(&"dbo".to_owned()));
	assert!(!now.schemas.contains(&from) && !now.schemas.contains(&"sys".to_owned()));
	let orders = find("Orders");
	assert_eq!(
		(orders.kind.as_str(), orders.grants, orders.used_by, orders.bound),
		("U", 1, 1, false),
		"its own check constraint and computed column don't count"
	);
	assert!(find("Held").bound && !find("HeldView").bound);
	assert!(find("ReadOrders").keeps_its_text() && !orders.keeps_its_text());
	assert_eq!(find("Phone").class, MovableClass::Type);
	assert_eq!(find("Shape").class, MovableClass::XmlSchemaCollection);

	let mut change = SchemaMove {
		database: "tempdb".into(),
		from: from.clone(),
		to: to.clone(),
		items: vec![(MovableClass::Object, "Held".into())],
	};
	assert!(matches!(
		MssqlBrowser.move_objects(&mut *s, &change).await,
		Err(ssmw_application::Error::Invalid(_))
	));
	// All or none: a table of that name is already there.
	s.query(
		"EXEC tempdb.sys.sp_executesql @stmt;",
		&[(
			"stmt",
			ssmw_application::ports::SqlParam::Text(format!("CREATE TABLE [{t}].Orders (id int);")),
		)],
		0,
	)
	.await
	.expect("same name");
	change.items = vec![
		(MovableClass::Type, "Phone".into()),
		(MovableClass::Object, "Orders".into()),
	];
	assert!(MssqlBrowser.move_objects(&mut *s, &change).await.is_err());
	let same = MssqlBrowser
		.schema_contents(&mut *s, "tempdb", &from)
		.await
		.expect("contents");
	assert_eq!(same.items, now.items, "nothing moved");
	s.query(&format!("DROP TABLE tempdb.[{t}].Orders;"), &[], 0)
		.await
		.expect("free the name");

	change.items = now
		.items
		.iter()
		.filter(|m| !m.bound)
		.map(|m| (m.class, m.name.clone()))
		.collect();
	MssqlBrowser.move_objects(&mut *s, &change).await.expect("move");
	let left = MssqlBrowser
		.schema_contents(&mut *s, "tempdb", &from)
		.await
		.expect("contents");
	assert_eq!(left.items.len(), 1);
	let there = MssqlBrowser
		.schema_contents(&mut *s, "tempdb", &to)
		.await
		.expect("contents");
	assert_eq!(there.items.len(), 6);
	assert!(
		there.items.iter().all(|m| m.grants == 0),
		"a move drops the permissions"
	);
	assert_eq!(s.database(), "master");

	s.query(
		"EXEC tempdb.sys.sp_executesql @stmt;",
		&[(
			"stmt",
			ssmw_application::ports::SqlParam::Text(format!(
				"DROP VIEW [{t}].HeldView; DROP PROCEDURE [{t}].ReadOrders; DROP TABLE [{t}].Orders, [{f}].Held; \
				 DROP SEQUENCE [{t}].Numbers; DROP TYPE [{t}].Phone; DROP XML SCHEMA COLLECTION [{t}].Shape; \
				 DROP SCHEMA [{f}]; DROP SCHEMA [{t}];"
			)),
		)],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one fixture table, every case against it")]
async fn a_query_result_of_one_table_is_edited_in_place() {
	use ssmw_domain::edit::NotEditable;
	let _fixtures = support::turn(support::Turn::ChangesFixtures).await;
	let mut s = session!();
	s.query(
		"EXEC SsmwFixtures.sys.sp_executesql N'DROP VIEW IF EXISTS dbo.ResultMeView; DROP TABLE IF EXISTS dbo.ResultMe;';
		CREATE TABLE SsmwFixtures.dbo.ResultMe (Id int PRIMARY KEY, Name nvarchar(20) NULL, Qty int NOT NULL,
			Version rowversion);
		INSERT SsmwFixtures.dbo.ResultMe (Id, Name, Qty) VALUES (1, N'a', 3), (2, N'b', 4);",
		&[],
		0,
	)
	.await
	.expect("table");
	let source = MssqlBrowser
		.result_source(
			&mut *s,
			"SsmwFixtures",
			"DECLARE @least int = 0;\nSELECT Name AS Label, Id, Qty * 2 AS Twice FROM dbo.ResultMe WHERE Qty > @least ORDER BY Id;",
		)
		.await
		.expect("described")
		.expect("one table");
	assert_eq!((source.schema.as_str(), source.table.as_str()), ("dbo", "ResultMe"));
	assert_eq!(source.columns, [Some("Name".to_owned()), Some("Id".to_owned()), None]);
	let shape: Vec<(&str, &str)> = source.shape.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
	assert_eq!(shape, [("Label", "nvarchar(20)"), ("Id", "int"), ("Twice", "int")]);
	let edit = source.editing().expect("editable");
	assert!(edit.column(0).is_some() && edit.column(2).is_none(), "{edit:?}");

	// The change as the grid makes it, run as written.
	let change = edit.update(
		&[Some("a".into()), Some("1".into()), Some("6".into())],
		&[(0, Some("renamed".into()))],
	);
	let script =
		ssmw_scripting::edit::edit_script(Some("SsmwFixtures"), "dbo", "ResultMe", &edit.table, &[change]).expect("script");
	s.query(&script.replace("GO\n", ""), &[], 0).await.expect("apply");
	let names = s
		.query("SELECT Name FROM SsmwFixtures.dbo.ResultMe ORDER BY Id;", &[], 10)
		.await
		.expect("read");
	assert_eq!(names[0].rows[0][0].as_str(), Some("renamed"));
	s.query("USE master;", &[], 0).await.expect("back");

	// Through a view: its base table.
	s.query(
		"EXEC SsmwFixtures.sys.sp_executesql N'CREATE VIEW dbo.ResultMeView AS SELECT Id, Qty FROM dbo.ResultMe;';",
		&[],
		0,
	)
	.await
	.expect("view");
	let view = MssqlBrowser
		.result_source(&mut *s, "SsmwFixtures", "SELECT * FROM dbo.ResultMeView;")
		.await
		.expect("described")
		.expect("the base table");
	assert_eq!(view.table, "ResultMe");

	// Without the key, joins, temporary tables and statements that don't compile: view only.
	let keyless = MssqlBrowser
		.result_source(&mut *s, "SsmwFixtures", "SELECT Name FROM dbo.ResultMe;")
		.await
		.expect("described")
		.expect("one table");
	assert_eq!(keyless.editing(), Err(NotEditable::KeyMissing(vec!["Id".into()])));
	for statement in [
		"SELECT a.Id, a.Name, c.CustomerId FROM dbo.ResultMe AS a JOIN sales.Customer AS c ON c.CustomerId = a.Id;",
		"SELECT a.Id, b.Name FROM dbo.ResultMe AS a JOIN dbo.ResultMe AS b ON b.Id = a.Id + 1;",
		"SELECT a.Id, x.Name FROM dbo.ResultMe AS a OUTER APPLY (SELECT TOP (1) b.Name FROM dbo.ResultMe AS b) AS x;",
		"SELECT name, object_id FROM sys.objects;",
		"SELECT a.Id, b.Name FROM dbo.ResultMe AS a CROSS JOIN sys.objects AS b;",
		"SELECT * FROM #nowhere;",
		"SELECT 1 AS One;",
		"SELECT FROM WHERE",
	] {
		let found = MssqlBrowser
			.result_source(&mut *s, "SsmwFixtures", statement)
			.await
			.expect("described");
		assert_eq!(found, None, "{statement}");
	}

	// Every value shown must still be as read: someone else's change of another column stops the update.
	s.query("UPDATE SsmwFixtures.dbo.ResultMe SET Qty = 30 WHERE Id = 2;", &[], 0)
		.await
		.expect("their change");
	let both = MssqlBrowser
		.result_source(&mut *s, "SsmwFixtures", "SELECT Id, Name, Qty FROM dbo.ResultMe;")
		.await
		.expect("described")
		.expect("one table")
		.editing()
		.expect("editable");
	let stale = both.update(
		&[Some("2".into()), Some("b".into()), Some("4".into())],
		&[(1, Some("mine".into()))],
	);
	let script =
		ssmw_scripting::edit::edit_script(Some("SsmwFixtures"), "dbo", "ResultMe", &both.table, &[stale]).expect("script");
	assert!(
		s.query(&script.replace("GO\n", ""), &[], 0).await.is_err(),
		"a stale row must not be overwritten"
	);
	s.query(
		"USE master; EXEC SsmwFixtures.sys.sp_executesql N'DROP VIEW IF EXISTS dbo.ResultMeView; DROP TABLE IF EXISTS dbo.ResultMe;';",
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one login through its whole life")]
async fn logins_are_created_changed_and_dropped() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::Secret;
	use ssmw_domain::security::LoginChange;
	use ssmw_scripting::login::{Password, login_script};
	let _databases = support::turn(support::Turn::ReadsDatabases).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let name = format!("ssmw_login_{stamp}");
	let credential = format!("ssmw_cred_{stamp}");
	s.query(
		&format!("CREATE CREDENTIAL [{credential}] WITH IDENTITY = N'probe', SECRET = N'probe';"),
		&[],
		0,
	)
	.await
	.expect("credential");

	let blank = MssqlBrowser.login_form(&mut *s, None).await.expect("form");
	assert!(blank.login.is_none());
	assert!(blank.databases.iter().any(|d| d == "tempdb"), "{:?}", blank.databases);
	assert!(blank.languages.iter().any(|l| l == "us_english"));
	assert!(blank.credentials.contains(&credential));

	let password = format!("Pw-{stamp}-xY1!");
	let mut new = LoginChange::new_sql(&name);
	new.password = Some(Secret(password.clone()));
	new.check_policy = false;
	new.default_database = Some("tempdb".into());
	new.default_language = Some("Deutsch".into());
	new.credential = Some(credential.clone());
	MssqlBrowser.save_login(&mut *s, &new, None).await.expect("create");
	assert!(
		MssqlBrowser.save_login(&mut *s, &new, None).await.is_err(),
		"it exists already"
	);
	let made = MssqlBrowser
		.login_form(&mut *s, Some(&name))
		.await
		.expect("form")
		.login
		.expect("login");
	assert_eq!(made.definition.default_database.as_deref(), Some("tempdb"));
	assert_eq!(made.definition.default_language.as_deref(), Some("Deutsch"));
	assert_eq!(made.credential.as_deref(), Some(credential.as_str()));
	assert!(!made.definition.check_policy && !made.definition.disabled && made.may_connect());
	// User Mapping: a user in tempdb, renamed, then gone again.
	let mapped = |form: &ssmw_domain::security::LoginForm| {
		form
			.mappings
			.iter()
			.find(|m| m.database == "tempdb")
			.expect("tempdb listed")
			.user
			.clone()
	};
	let user = |name: &str| {
		Some(ssmw_domain::security::DbUser {
			name: name.into(),
			default_schema: Some("dbo".into()),
		})
	};
	let form = MssqlBrowser.login_form(&mut *s, Some(&name)).await.expect("form");
	assert_eq!(mapped(&form), None);
	let mut map = LoginChange::from_details(&made);
	map.mappings = vec![ssmw_domain::security::MappingChange {
		database: "tempdb".into(),
		seen: None,
		want: user(&name),
	}];
	MssqlBrowser.save_login(&mut *s, &map, Some(&made)).await.expect("map");
	let form = MssqlBrowser.login_form(&mut *s, Some(&name)).await.expect("form");
	assert_eq!(mapped(&form), user(&name));
	assert!(
		MssqlBrowser.save_login(&mut *s, &map, Some(&made)).await.is_err(),
		"the mapping moved since"
	);
	map.mappings[0].seen = user(&name);
	map.mappings[0].want = user(&format!("{name}_user"));
	MssqlBrowser
		.save_login(&mut *s, &map, Some(&made))
		.await
		.expect("rename user");
	map.mappings[0].seen = user(&format!("{name}_user"));
	map.mappings[0].want = None;
	MssqlBrowser
		.save_login(&mut *s, &map, Some(&made))
		.await
		.expect("unmap");
	let form = MssqlBrowser.login_form(&mut *s, Some(&name)).await.expect("form");
	assert_eq!(mapped(&form), None);
	assert!(
		form.mappings.iter().any(|m| m.database == "master"),
		"{:?}",
		form.mappings
	);
	// Server Roles: into dbcreator and out again; sa stays in sysadmin.
	let roles_of = |form: &ssmw_domain::security::LoginForm| {
		form
			.server_roles
			.iter()
			.filter(|r| r.member)
			.map(|r| r.role.clone())
			.collect::<Vec<_>>()
	};
	assert_eq!(roles_of(&form), Vec::<String>::new());
	assert!(!form.server_roles.iter().any(|r| r.role == "public"));
	let mut join = LoginChange::from_details(&made);
	join.server_roles = vec![ssmw_domain::roles::RoleMembership {
		role: "dbcreator".into(),
		member: true,
	}];
	MssqlBrowser
		.save_login(&mut *s, &join, Some(&made))
		.await
		.expect("join");
	assert_eq!(
		roles_of(&MssqlBrowser.login_form(&mut *s, Some(&name)).await.expect("form")),
		["dbcreator"]
	);
	join.server_roles[0].member = false;
	MssqlBrowser
		.save_login(&mut *s, &join, Some(&made))
		.await
		.expect("leave");
	let sa = MssqlBrowser.login_form(&mut *s, Some("sa")).await.expect("sa");
	assert!(roles_of(&sa).contains(&"sysadmin".to_owned()));
	let mut out = LoginChange::from_details(sa.login.as_ref().expect("sa login"));
	out.server_roles = vec![ssmw_domain::roles::RoleMembership {
		role: "sysadmin".into(),
		member: false,
	}];
	assert!(matches!(
		MssqlBrowser.save_login(&mut *s, &out, sa.login.as_ref()).await,
		Err(ssmw_application::Error::Invalid(_))
	));
	let sa = MssqlBrowser.login_form(&mut *s, Some("sa")).await.expect("sa");
	assert!(
		sa.mappings
			.iter()
			.any(|m| m.database == "master" && m.user.as_ref().is_some_and(ssmw_domain::security::DbUser::is_owner)),
		"sa owns master: {:?}",
		sa.mappings
	);
	assert!(form.mappings.iter().any(|m| m.database == "tempdb" && m.note.is_none()));
	// A read-only database is listed, marked, and its user isn't changed.
	let read_only = format!("{name}_ro");
	s.query(
		&format!("CREATE DATABASE [{read_only}];\nALTER DATABASE [{read_only}] SET READ_ONLY;"),
		&[],
		0,
	)
	.await
	.expect("read-only database");
	let form = MssqlBrowser.login_form(&mut *s, Some(&name)).await.expect("form");
	assert!(
		form
			.mappings
			.iter()
			.any(|m| m.database == read_only && m.note == Some(ssmw_domain::security::MappingNote::ReadOnly)),
		"{:?}",
		form.mappings
	);
	map.mappings[0].database.clone_from(&read_only);
	map.mappings[0].seen = None;
	map.mappings[0].want = user(&name);
	let refused = MssqlBrowser.save_login(&mut *s, &map, Some(&made)).await;
	s.query(&format!("DROP DATABASE [{read_only}];"), &[], 0)
		.await
		.expect("drop read-only database");
	assert!(
		matches!(refused, Err(ssmw_application::Error::Invalid(_))),
		"{refused:?}"
	);
	map.mappings.clear();
	let mut signed_in = connect(&name, &password).await.expect("server");
	signed_in.query("SELECT 1;", &[], 1).await.expect("signed in");
	drop(signed_in);

	let renamed = format!("{name}_b");
	let mut change = LoginChange::from_details(&made);
	change.name.clone_from(&renamed);
	change.password = Some(Secret(format!("Pw2-{stamp}-xY1!")));
	change.check_policy = true;
	change.check_expiration = true;
	change.must_change = true;
	change.enabled = false;
	change.connect = false;
	change.credential = None;
	change.default_language = Some("us_english".into());
	// Someone else's change since the page loaded it isn't undone.
	let mut stale = made.clone();
	stale.definition.default_language = Some("us_english".into());
	assert!(matches!(
		MssqlBrowser.save_login(&mut *s, &change, Some(&stale)).await,
		Err(ssmw_application::Error::Conflict(_))
	));
	MssqlBrowser
		.save_login(&mut *s, &change, Some(&made))
		.await
		.expect("change");
	let changed = MssqlBrowser
		.login_form(&mut *s, Some(&renamed))
		.await
		.expect("form")
		.login
		.expect("renamed login");
	assert!(changed.definition.disabled && changed.connect_denied && changed.must_change);
	assert!(changed.definition.check_policy && changed.definition.check_expiration);
	assert_eq!(changed.credential, None);
	assert_eq!(changed.definition.default_language.as_deref(), Some("us_english"));
	// Nothing changed: nothing is sent.
	let same = LoginChange::from_details(&changed);
	MssqlBrowser
		.save_login(&mut *s, &same, Some(&changed))
		.await
		.expect("no change");
	// Unlocking without a password turns the policy off and on again (the login isn't really locked here: SQL Server
	// on Linux has no lockout, so only the statements are checked).
	let mut back = LoginChange::from_details(&changed);
	back.password = Some(Secret(format!("Pw3-{stamp}-xY1!")));
	back.must_change = false;
	back.enabled = true;
	back.connect = true;
	MssqlBrowser
		.save_login(&mut *s, &back, Some(&changed))
		.await
		.expect("back");
	let mut locked = MssqlBrowser
		.login_form(&mut *s, Some(&renamed))
		.await
		.expect("form")
		.login
		.expect("login");
	assert!(!locked.must_change && !locked.definition.disabled && !locked.connect_denied);
	locked.locked = true;
	let mut unlock = LoginChange::from_details(&locked);
	unlock.unlock = true;
	let toggle = login_script(&unlock, Some(&locked), Password::Typed).expect("unlock");
	s.query(&toggle, &[], 0).await.expect("unlock runs");

	// A revoked CONNECT SQL shows as "may not connect", and ticking it grants it again.
	s.query(&format!("REVOKE CONNECT SQL FROM [{renamed}];"), &[], 0)
		.await
		.expect("revoke");
	let revoked = MssqlBrowser
		.login_form(&mut *s, Some(&renamed))
		.await
		.expect("form")
		.login
		.expect("login");
	assert!(!revoked.connect_granted && !revoked.connect_denied && !revoked.may_connect());
	let mut grant = LoginChange::from_details(&revoked);
	grant.connect = true;
	MssqlBrowser
		.save_login(&mut *s, &grant, Some(&revoked))
		.await
		.expect("grant");
	let granted = MssqlBrowser
		.login_form(&mut *s, Some(&renamed))
		.await
		.expect("form")
		.login
		.expect("login");
	assert!(granted.may_connect());

	// The window's script makes up its own password and runs as it is.
	let shown_name = format!("{name}_c");
	let mut shown = LoginChange::new_sql(&shown_name);
	shown.password = Some(Secret("never in the script".into()));
	shown.enabled = false;
	let script = login_script(&shown, None, Password::Hidden).expect("script");
	assert!(!script.contains("never"), "{script}");
	s.query(&script, &[], 0).await.expect("script runs");
	let made = MssqlBrowser
		.login_form(&mut *s, Some(&shown_name))
		.await
		.expect("form")
		.login
		.expect("scripted login");
	assert!(made.definition.disabled && made.definition.check_policy);

	for login in [&renamed, &shown_name] {
		MssqlBrowser.drop_login(&mut *s, login).await.expect("drop");
		let gone = MssqlBrowser.login_form(&mut *s, Some(login)).await.expect("form");
		assert!(gone.login.is_none());
	}
	assert!(MssqlBrowser.drop_login(&mut *s, "sa").await.is_err(), "sa stays");
	assert!(
		MssqlBrowser.drop_login(&mut *s, &renamed).await.is_err(),
		"already gone"
	);
	s.query(&format!("DROP CREDENTIAL [{credential}];"), &[], 0)
		.await
		.expect("drop credential");
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "one user through its life, with its role membership"
)]
async fn database_users_are_created_changed_and_dropped() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::Secret;
	use ssmw_domain::database_user::{UserChange, UserKind};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let login = format!("ssmw_ulogin_{stamp}");
	let schema = format!("ssmw_uschema_{stamp}");
	s.query(
		&format!(
			"CREATE LOGIN [{login}] WITH PASSWORD = N'Pw-{stamp}-xY1!', CHECK_POLICY = OFF;\n\
			 EXEC tempdb.sys.sp_executesql N'CREATE SCHEMA [{schema}];';"
		),
		&[],
		0,
	)
	.await
	.expect("login and schema");

	let blank = MssqlBrowser.user_form(&mut *s, "tempdb", None).await.expect("form");
	assert!(blank.user.is_none());
	assert!(blank.logins.contains(&login), "{:?}", blank.logins);
	assert!(blank.schemas.contains(&schema));
	assert!(blank.languages.iter().any(|l| l == "us_english"));
	assert!(!blank.contained, "tempdb isn't contained");

	// A user of the login, with a default schema; made again, SQL Server refuses.
	let name = format!("ssmw_user_{stamp}");
	let mut new = UserChange::new_in("tempdb");
	new.name.clone_from(&name);
	new.login = Some(login.clone());
	new.default_schema = Some(schema.clone());
	let role = |role: &str, member| ssmw_domain::roles::RoleMembership {
		role: role.into(),
		member,
	};
	let member_of = |form: &ssmw_domain::database_user::UserForm| {
		form
			.roles
			.iter()
			.filter(|r| r.member)
			.map(|r| r.role.clone())
			.collect::<Vec<_>>()
	};
	assert!(blank.roles.iter().any(|r| r.role == "db_datareader" && !r.member));
	assert!(!blank.roles.iter().any(|r| r.role == "public"));
	new.roles = vec![role("db_datareader", true)];
	MssqlBrowser.save_user(&mut *s, &new, None).await.expect("create");
	assert!(MssqlBrowser.save_user(&mut *s, &new, None).await.is_err(), "it exists");
	let form = MssqlBrowser
		.user_form(&mut *s, "tempdb", Some(&name))
		.await
		.expect("form");
	let made = form.user.clone().expect("user");
	assert_eq!(made.login.as_deref(), Some(login.as_str()));
	assert_eq!(made.default_schema.as_deref(), Some(schema.as_str()));
	assert_eq!(UserKind::of(&made), UserKind::Login);
	assert_eq!(form.owned_schemas, Vec::<String>::new());
	assert_eq!(member_of(&form), ["db_datareader"]);

	// Renamed, back to dbo, out of db_datareader into db_datawriter; a stale page is refused.
	let mut change = UserChange::from_user("tempdb", &made);
	change.name = format!("{name}_b");
	change.default_schema = Some("dbo".into());
	change.roles = vec![role("db_datareader", false), role("db_datawriter", true)];
	MssqlBrowser
		.save_user(&mut *s, &change, Some(&made))
		.await
		.expect("change");
	change.original = Some(format!("{name}_b"));
	assert!(matches!(
		MssqlBrowser.save_user(&mut *s, &change, Some(&made)).await,
		Err(ssmw_application::Error::Conflict(_))
	));
	let form = MssqlBrowser
		.user_form(&mut *s, "tempdb", Some(&format!("{name}_b")))
		.await
		.expect("form");
	assert_eq!(member_of(&form), ["db_datawriter"]);
	let changed = form.user.expect("user");
	assert_eq!(changed.default_schema.as_deref(), Some("dbo"));
	MssqlBrowser
		.drop_user(&mut *s, "tempdb", &format!("{name}_b"))
		.await
		.expect("drop");

	// Without a login; a password needs a contained database.
	let mut loose = UserChange::new_in("tempdb");
	loose.name = format!("{name}_loose");
	loose.kind = UserKind::NoLogin;
	MssqlBrowser
		.save_user(&mut *s, &loose, None)
		.await
		.expect("without login");
	MssqlBrowser
		.drop_user(&mut *s, "tempdb", &loose.name)
		.await
		.expect("drop loose");
	loose.kind = UserKind::Password;
	loose.password = Some(Secret(format!("Pw-{stamp}-u1!")));
	assert!(matches!(
		MssqlBrowser.save_user(&mut *s, &loose, None).await,
		Err(ssmw_application::Error::Invalid(_))
	));
	assert!(
		MssqlBrowser.drop_user(&mut *s, "tempdb", "guest").await.is_err(),
		"built in"
	);
	assert!(
		MssqlBrowser.drop_user(&mut *s, "tempdb", &loose.name).await.is_err(),
		"gone"
	);

	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'DROP SCHEMA [{schema}];';\nDROP LOGIN [{login}];"),
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "one contained user through its life, and the setting put back"
)]
async fn contained_users_get_their_password_from_another_database() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::Secret;
	use ssmw_domain::database_user::{UserChange, UserKind};
	let _configuration = support::turn(support::Turn::Configuration).await;
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let db = format!("ssmw_contained_{stamp}");
	// The server setting goes back to what it was.
	let was = s
		.query(
			"SELECT CAST(value_in_use AS int) AS v FROM sys.configurations WHERE name = N'contained database authentication';",
			&[],
			1,
		)
		.await
		.expect("setting");
	let was_on = was[0].rows[0][0].as_i64() == Some(1);
	s.query(
		&format!(
			"EXEC sys.sp_configure N'contained database authentication', 1;\nRECONFIGURE;\n\
			 CREATE DATABASE [{db}] CONTAINMENT = PARTIAL;"
		),
		&[],
		0,
	)
	.await
	.expect("contained database");
	assert_eq!(s.database(), "master");
	let form = MssqlBrowser.user_form(&mut *s, &db, None).await.expect("form");
	assert!(form.contained);

	// Made from master: the batch runs in the database and comes back; the quote in the password survives.
	let name = format!("ssmw_cuser_{stamp}");
	let password = format!("Pw'-{stamp}-x1!");
	let mut new = UserChange::new_in(&db);
	new.name.clone_from(&name);
	new.kind = UserKind::Password;
	new.password = Some(Secret(password.clone()));
	new.default_language = Some("Deutsch".into());
	MssqlBrowser.save_user(&mut *s, &new, None).await.expect("create");
	assert_eq!(s.database(), "master", "back in its own database");
	let made = MssqlBrowser
		.user_form(&mut *s, &db, Some(&name))
		.await
		.expect("form")
		.user
		.expect("user");
	assert_eq!(UserKind::of(&made), UserKind::Password);
	assert_eq!(made.default_language.as_deref(), Some("Deutsch"));
	let sign_in = |user: String, password: String, database: String| async move {
		let request = ConnectRequest {
			address: ServerAddress::parse(&std::env::var("SSMW_TEST_SQL_SERVER").expect("server")).expect("address"),
			options: ConnectionOptions {
				trust_server_certificate: true,
				..ConnectionOptions::default()
			},
			credential: SqlCredential::SqlServer { user, password },
			database: Some(database),
		};
		MssqlFactory::default().open(request).await
	};
	let mut signed_in = sign_in(name.clone(), password.clone(), db.clone())
		.await
		.expect("signs in");
	signed_in.query("SELECT 1;", &[], 1).await.expect("query");
	signed_in.close().await;

	// A new password; a failing change comes back without it and leaves the session in master.
	let mut change = UserChange::from_user(&db, &made);
	let renewed = format!("Nw'-{stamp}-y2!");
	change.password = Some(Secret(renewed.clone()));
	MssqlBrowser
		.save_user(&mut *s, &change, Some(&made))
		.await
		.expect("new password");
	assert!(sign_in(name.clone(), renewed, db.clone()).await.is_ok());
	s.query(
		&format!("EXEC [{db}].sys.sp_executesql N'CREATE USER [{name}_other] WITHOUT LOGIN;';"),
		&[],
		0,
	)
	.await
	.expect("another user");
	change.name = format!("{name}_other");
	change.password = Some(Secret(format!("Th'rd-{stamp}-z3!")));
	let refused = MssqlBrowser.save_user(&mut *s, &change, Some(&made)).await;
	assert!(refused.is_err());
	assert!(!format!("{refused:?}").contains("Th'rd"), "{refused:?}");
	assert_eq!(s.database(), "master");

	s.query(
		&format!(
			"ALTER DATABASE [{db}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;\nDROP DATABASE [{db}];\n{}",
			if was_on {
				""
			} else {
				"EXEC sys.sp_configure N'contained database authentication', 0;\nRECONFIGURE;"
			}
		),
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "a server role and a database role through their lives"
)]
async fn roles_are_created_changed_and_dropped() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::roles::RoleChange;
	let _databases = support::turn(support::Turn::ReadsDatabases).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let login = format!("ssmw_rlogin_{stamp}");
	let user = format!("ssmw_ruser_{stamp}");
	s.query(
		&format!(
			"CREATE LOGIN [{login}] WITH PASSWORD = N'Pw-{stamp}-xY1!', CHECK_POLICY = OFF;\n\
			 EXEC tempdb.sys.sp_executesql N'CREATE USER [{user}] WITHOUT LOGIN;';"
		),
		&[],
		0,
	)
	.await
	.expect("login and user");

	// A server role with the login in it, then renamed, owned by sa, emptied, dropped.
	let blank = MssqlBrowser.role_form(&mut *s, None, None).await.expect("form");
	assert!(blank.role.is_none() && blank.principals.contains(&login) && blank.owners.iter().any(|o| o == "sa"));
	let role = format!("ssmw_srole_{stamp}");
	let mut new = RoleChange::new_in(None);
	new.name.clone_from(&role);
	new.members = vec![login.clone()];
	MssqlBrowser.save_role(&mut *s, &new, None).await.expect("create");
	let made = MssqlBrowser
		.role_form(&mut *s, None, Some(&role))
		.await
		.expect("form")
		.role
		.expect("role");
	assert_eq!(made.members, vec![login.clone()]);
	assert!(!made.definition.built_in && !made.public);
	let mut change = RoleChange::from_role(None, &made);
	change.name = format!("{role}_b");
	change.owner = Some("sa".into());
	change.members.clear();
	MssqlBrowser
		.save_role(&mut *s, &change, Some(&made))
		.await
		.expect("change");
	change.original = Some(format!("{role}_b"));
	assert!(matches!(
		MssqlBrowser.save_role(&mut *s, &change, Some(&made)).await,
		Err(ssmw_application::Error::Conflict(_))
	));
	let changed = MssqlBrowser
		.role_form(&mut *s, None, Some(&format!("{role}_b")))
		.await
		.expect("form")
		.role
		.expect("role");
	assert_eq!(changed.definition.owner.as_deref(), Some("sa"));
	assert_eq!(changed.members, Vec::<String>::new());
	MssqlBrowser
		.drop_role(&mut *s, None, &format!("{role}_b"))
		.await
		.expect("drop");
	assert!(
		MssqlBrowser.drop_role(&mut *s, None, "sysadmin").await.is_err(),
		"fixed"
	);

	// A fixed server role: only its members change.
	let fixed = MssqlBrowser
		.role_form(&mut *s, None, Some("dbcreator"))
		.await
		.expect("form")
		.role
		.expect("dbcreator");
	assert!(fixed.definition.built_in);
	let mut join = RoleChange::from_role(None, &fixed);
	join.members.push(login.clone());
	MssqlBrowser
		.save_role(&mut *s, &join, Some(&fixed))
		.await
		.expect("join dbcreator");
	let joined = MssqlBrowser
		.role_form(&mut *s, None, Some("dbcreator"))
		.await
		.expect("form")
		.role
		.expect("dbcreator");
	assert!(joined.members.contains(&login));
	let mut leave = RoleChange::from_role(None, &joined);
	leave.members.retain(|m| m != &login);
	MssqlBrowser
		.save_role(&mut *s, &leave, Some(&joined))
		.await
		.expect("leave dbcreator");

	// A database role in tempdb (the session stays in master): the user in it, then dropped.
	let db_role = format!("ssmw_drole_{stamp}");
	let mut new = RoleChange::new_in(Some("tempdb"));
	new.name.clone_from(&db_role);
	new.owner = Some("dbo".into());
	new.members = vec![user.clone()];
	MssqlBrowser
		.save_role(&mut *s, &new, None)
		.await
		.expect("create db role");
	let form = MssqlBrowser
		.role_form(&mut *s, Some("tempdb"), Some(&db_role))
		.await
		.expect("form");
	let made = form.role.expect("role");
	assert_eq!(made.members, vec![user.clone()]);
	assert_eq!(made.definition.owner.as_deref(), Some("dbo"));
	assert!(form.principals.contains(&user) && !form.principals.iter().any(|p| p == "db_owner" || p == "dbo"));
	assert!(
		MssqlBrowser.drop_role(&mut *s, Some("tempdb"), &db_role).await.is_err(),
		"it has a member"
	);
	let mut empty = RoleChange::from_role(Some("tempdb"), &made);
	empty.members.clear();
	MssqlBrowser
		.save_role(&mut *s, &empty, Some(&made))
		.await
		.expect("empty");
	MssqlBrowser
		.drop_role(&mut *s, Some("tempdb"), &db_role)
		.await
		.expect("drop db role");
	assert!(
		MssqlBrowser
			.drop_role(&mut *s, Some("tempdb"), "db_owner")
			.await
			.is_err()
	);
	assert_eq!(s.database(), "master");

	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'DROP USER [{user}];';\nDROP LOGIN [{login}];"),
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one schema through its life")]
async fn schemas_are_created_given_away_and_dropped() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::schemas::SchemaChange;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let owner = format!("ssmw_sowner_{stamp}");
	let name = format!("ssmw_schema_{stamp}");
	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'CREATE USER [{owner}] WITHOUT LOGIN;';"),
		&[],
		0,
	)
	.await
	.expect("owner");

	let blank = MssqlBrowser.schema_form(&mut *s, "tempdb", None).await.expect("form");
	assert!(blank.schema.is_none());
	assert!(blank.owners.contains(&owner) && blank.owners.iter().any(|o| o == "dbo"));
	assert!(!blank.owners.iter().any(|o| o == "public" || o == "guest"));

	// Created for the user (CREATE SCHEMA runs as a batch of its own); made again, SQL Server refuses.
	let mut new = SchemaChange::new_in("tempdb");
	new.name.clone_from(&name);
	new.owner = Some(owner.clone());
	MssqlBrowser.save_schema(&mut *s, &new, None).await.expect("create");
	assert!(
		MssqlBrowser.save_schema(&mut *s, &new, None).await.is_err(),
		"it exists"
	);
	let form = MssqlBrowser
		.schema_form(&mut *s, "tempdb", Some(&name))
		.await
		.expect("form");
	let made = form.schema.clone().expect("schema");
	assert_eq!(made.owner.as_deref(), Some(owner.as_str()));
	assert!(!made.built_in);
	assert_eq!(form.objects, 0);
	assert_eq!(form.grants, 0);
	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'GRANT SELECT ON SCHEMA::[{name}] TO guest;';"),
		&[],
		0,
	)
	.await
	.expect("grant");
	let form = MssqlBrowser
		.schema_form(&mut *s, "tempdb", Some(&name))
		.await
		.expect("form");
	assert_eq!(form.grants, 1);

	// Given to dbo (which drops the schema's own grant); a stale page is refused.
	let mut change = SchemaChange::from_schema("tempdb", &made);
	change.owner = Some("dbo".into());
	MssqlBrowser
		.save_schema(&mut *s, &change, Some(&made))
		.await
		.expect("new owner");
	assert!(matches!(
		MssqlBrowser.save_schema(&mut *s, &change, Some(&made)).await,
		Err(ssmw_application::Error::Conflict(_))
	));
	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'CREATE TABLE [{name}].t (id int);';"),
		&[],
		0,
	)
	.await
	.expect("table");
	let form = MssqlBrowser
		.schema_form(&mut *s, "tempdb", Some(&name))
		.await
		.expect("form");
	assert_eq!(form.schema.and_then(|s| s.owner).as_deref(), Some("dbo"));
	assert_eq!((form.objects, form.grants), (1, 0));
	assert!(
		MssqlBrowser.drop_schema(&mut *s, "tempdb", &name).await.is_err(),
		"it holds a table"
	);
	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'DROP TABLE [{name}].t;';"),
		&[],
		0,
	)
	.await
	.expect("drop table");
	MssqlBrowser.drop_schema(&mut *s, "tempdb", &name).await.expect("drop");
	assert!(matches!(
		MssqlBrowser.schema_contents(&mut *s, "tempdb", &name).await,
		Err(ssmw_application::Error::NotFound)
	));
	assert!(
		MssqlBrowser.drop_schema(&mut *s, "tempdb", &name).await.is_err(),
		"gone"
	);
	assert!(
		MssqlBrowser.drop_schema(&mut *s, "tempdb", "dbo").await.is_err(),
		"built in"
	);
	let dbo = MssqlBrowser
		.schema_form(&mut *s, "tempdb", Some("dbo"))
		.await
		.expect("dbo")
		.schema
		.expect("dbo schema");
	assert!(dbo.built_in);
	assert_eq!(s.database(), "master");

	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'DROP USER [{owner}];';"),
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

/// The explicit permissions of `grantee`.
async fn permissions(
	s: &mut dyn SqlSession,
	database: Option<&str>,
	grantee: &str,
) -> ssmw_application::Result<ssmw_domain::permissions::PermissionsForm> {
	use ssmw_application::ports::ServerSecurity;
	MssqlBrowser
		.permissions_form(s, database, &ssmw_domain::permissions::Subject::Grantee(grantee.into()))
		.await
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "each permission transition, against the catalog")]
async fn permissions_are_granted_denied_and_revoked() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::permissions::{
		PermissionChange, PermissionState as S, PermissionsChange, Refusal, Securable, SecurableKind, Subject,
	};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (grantee, other, table, proc) = (
		format!("ssmw_pg_{stamp}"),
		format!("ssmw_pg2_{stamp}"),
		format!("ssmw_pt_{stamp}"),
		format!("ssmw_pp_{stamp}"),
	);
	s.query(
		&format!(
			"EXEC tempdb.sys.sp_executesql N'CREATE USER [{grantee}] WITHOUT LOGIN; CREATE USER [{other}] WITHOUT LOGIN; \
			 CREATE TABLE dbo.[{table}] (id int, secret int); GRANT SELECT ON dbo.[{table}] ([secret]) TO [{grantee}];';\n\
			 EXEC tempdb.sys.sp_executesql N'CREATE PROCEDURE dbo.[{proc}] AS SELECT 1;';"
		),
		&[],
		0,
	)
	.await
	.expect("fixtures");
	let form = permissions(&mut *s, Some("tempdb"), &grantee).await.expect("form");
	assert_eq!(form.principal(&grantee).expect("grantee").refused, None);
	assert!(form.sees_all);
	let t = Securable::object(SecurableKind::Table, "dbo", &table);
	let p = form
		.securables
		.iter()
		.find(|o| o.name.as_deref() == Some(proc.as_str()))
		.expect("procedure listed")
		.clone();
	assert_eq!(p.kind, SecurableKind::Procedure);
	assert!(form.permissions_of(&p).contains(&"EXECUTE".to_owned()));
	assert!(!form.permissions_of(&p).contains(&"SELECT".to_owned()));
	assert!(
		form
			.permissions_of(&Securable::database())
			.contains(&"CREATE TABLE".to_owned())
	);
	// A new user has CONNECT, and the column grant shows as a column entry.
	assert!(
		form
			.entry(&grantee, &Securable::database(), None, "CONNECT", "dbo")
			.is_some()
	);
	assert!(
		form
			.entries
			.iter()
			.any(|e| e.securable.same(&t) && e.column.as_deref() == Some("secret") && e.state == S::Grant)
	);
	assert_eq!(
		form.entry(&grantee, &t, None, "SELECT", "dbo"),
		None,
		"the column grant isn't the table's"
	);

	let state = |form: &ssmw_domain::permissions::PermissionsForm, sec: &Securable, perm: &str, grantor: &str| {
		form.state(&grantee, sec, None, perm, grantor)
	};
	let save = |changes: Vec<PermissionChange>| PermissionsChange {
		database: Some("tempdb".into()),
		subject: Subject::Grantee(grantee.clone()),
		changes,
	};
	let step = |sec: &Securable, perm: &str, grantor: Option<&str>, from, to| PermissionChange {
		grantee: grantee.clone(),
		securable: sec.clone(),
		column: None,
		permission: perm.into(),
		grantor: grantor.map(Into::into),
		whole: S::None,
		from,
		to,
	};
	// New grants in one save; then each transition.
	MssqlBrowser
		.save_permissions(
			&mut *s,
			&save(vec![
				step(&t, "SELECT", None, S::None, S::WithGrant),
				step(&p, "EXECUTE", None, S::None, S::Grant),
				step(&Securable::schema("dbo"), "VIEW DEFINITION", None, S::None, S::Deny),
				step(&Securable::database(), "CREATE TABLE", None, S::None, S::Grant),
			]),
		)
		.await
		.expect("grants");
	macro_rules! read {
		() => {
			permissions(&mut *s, Some("tempdb"), &grantee).await.expect("form")
		};
	}
	let f = read!();
	assert_eq!(state(&f, &t, "SELECT", "dbo"), S::WithGrant);
	assert_eq!(state(&f, &p, "EXECUTE", "dbo"), S::Grant);
	assert_eq!(state(&f, &Securable::schema("dbo"), "VIEW DEFINITION", "dbo"), S::Deny);
	assert_eq!(state(&f, &Securable::database(), "CREATE TABLE", "dbo"), S::Grant);
	// The grantee passes SELECT on to another user; With Grant → Grant takes that back too.
	s.query(
		&format!(
			"EXEC tempdb.sys.sp_executesql N'EXECUTE AS USER = N''{grantee}''; GRANT SELECT ON dbo.[{table}] TO [{other}]; \
			 REVERT;';"
		),
		&[],
		0,
	)
	.await
	.expect("pass on");
	assert!(matches!(
		MssqlBrowser
			.save_permissions(&mut *s, &save(vec![step(&t, "SELECT", None, S::None, S::Grant)]))
			.await,
		Err(ssmw_application::Error::Conflict(_))
	));
	MssqlBrowser
		.save_permissions(
			&mut *s,
			&save(vec![
				step(&t, "SELECT", Some("dbo"), S::WithGrant, S::Grant),
				step(&p, "EXECUTE", Some("dbo"), S::Grant, S::Deny),
				step(
					&Securable::schema("dbo"),
					"VIEW DEFINITION",
					Some("dbo"),
					S::Deny,
					S::None,
				),
			]),
		)
		.await
		.expect("transitions");
	let f = read!();
	assert_eq!(state(&f, &t, "SELECT", "dbo"), S::Grant);
	assert_eq!(state(&f, &p, "EXECUTE", "dbo"), S::Deny);
	assert_eq!(state(&f, &Securable::schema("dbo"), "VIEW DEFINITION", "dbo"), S::None);
	let other_form = permissions(&mut *s, Some("tempdb"), &other).await.expect("other");
	assert_eq!(
		other_form.entry(&other, &t, None, "SELECT", &grantee),
		None,
		"CASCADE took it back"
	);
	// Another grantor's entry is revoked AS that grantor.
	s.query(
		&format!(
			"EXEC tempdb.sys.sp_executesql N'GRANT UPDATE ON dbo.[{table}] TO [{other}] WITH GRANT OPTION; \
			 GRANT UPDATE ON dbo.[{table}] TO [{grantee}] AS [{other}];';"
		),
		&[],
		0,
	)
	.await
	.expect("other grantor");
	let f = read!();
	assert_eq!(state(&f, &t, "UPDATE", &other), S::Grant);
	MssqlBrowser
		.save_permissions(
			&mut *s,
			&save(vec![step(&t, "UPDATE", Some(&other), S::Grant, S::None)]),
		)
		.await
		.expect("revoke as");
	assert_eq!(state(&read!(), &t, "UPDATE", &other), S::None);
	// What the grantee owns isn't offered, and a change on it is refused before SQL Server sees it.
	let owned_schema = format!("ssmw_ps_{stamp}");
	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'CREATE SCHEMA [{owned_schema}] AUTHORIZATION [{grantee}];';"),
		&[],
		0,
	)
	.await
	.expect("owned schema");
	let f = read!();
	assert!(!f.securables.iter().any(|x| x.same(&Securable::schema(&owned_schema))));
	assert!(f.owned.iter().any(|o| o.same(&Securable::schema(&owned_schema))));
	assert!(matches!(
		MssqlBrowser
			.save_permissions(
				&mut *s,
				&save(vec![step(
					&Securable::schema(&owned_schema),
					"SELECT",
					None,
					S::None,
					S::Grant
				)]),
			)
			.await,
		Err(ssmw_application::Error::Invalid(_))
	));
	s.query(
		&format!("EXEC tempdb.sys.sp_executesql N'DROP SCHEMA [{owned_schema}];';"),
		&[],
		0,
	)
	.await
	.expect("drop owned schema");
	// Fixed roles and dbo take none; a missing principal isn't found.
	let fixed = permissions(&mut *s, Some("tempdb"), "db_datareader")
		.await
		.expect("fixed");
	assert_eq!(fixed.principals[0].refused, Some(Refusal::FixedRole));
	let dbo = permissions(&mut *s, Some("tempdb"), "dbo").await.expect("dbo");
	assert_eq!(dbo.principals[0].refused, Some(Refusal::Special));
	assert!(matches!(
		permissions(&mut *s, Some("tempdb"), "no_such_principal_x").await,
		Err(ssmw_application::Error::NotFound)
	));
	assert_eq!(s.database(), "master");

	s.query(
		&format!(
			"EXEC tempdb.sys.sp_executesql N'DROP PROCEDURE dbo.[{proc}]; DROP TABLE dbo.[{table}]; DROP USER [{other}]; \
			 DROP USER [{grantee}];';"
		),
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "each kind of securable, then the session checked")]
async fn effective_permissions_come_through_roles_and_never_stay_impersonated() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::permissions::{Securable, SecurableKind};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (user, role, table) = (
		format!("ssmw_eu_{stamp}"),
		format!("ssmw_er_{stamp}"),
		format!("ssmw_et_{stamp}"),
	);
	s.query(
		&format!(
			"EXEC tempdb.sys.sp_executesql N'CREATE USER [{user}] WITHOUT LOGIN; CREATE ROLE [{role}]; \
			 ALTER ROLE [{role}] ADD MEMBER [{user}]; GRANT SELECT ON SCHEMA::dbo TO [{role}]; \
			 CREATE TABLE dbo.[{table}] (id int, note int); GRANT UPDATE ON dbo.[{table}] ([note]) TO [{user}];';"
		),
		&[],
		0,
	)
	.await
	.expect("fixtures");
	let form = permissions(&mut *s, Some("tempdb"), &user).await.expect("form");
	assert!(form.principals[0].impersonable);
	let role_form = permissions(&mut *s, Some("tempdb"), &role).await.expect("role form");
	assert!(!role_form.principals[0].impersonable);

	let database = MssqlBrowser
		.effective_permissions(&mut *s, Some("tempdb"), &user, &Securable::database())
		.await
		.expect("database");
	assert!(database.impersonated);
	assert!(
		database
			.permissions
			.iter()
			.any(|p| p.permission == "CONNECT" && p.column.is_none())
	);
	let schema = MssqlBrowser
		.effective_permissions(&mut *s, Some("tempdb"), &user, &Securable::schema("dbo"))
		.await
		.expect("schema");
	assert!(
		schema.permissions.iter().any(|p| p.permission == "SELECT"),
		"SELECT through the role"
	);
	let t = Securable::object(SecurableKind::Table, "dbo", &table);
	let on_table = MssqlBrowser
		.effective_permissions(&mut *s, Some("tempdb"), &user, &t)
		.await
		.expect("table");
	assert!(
		on_table
			.permissions
			.iter()
			.any(|p| p.permission == "SELECT" && p.column.is_none())
	);
	assert!(
		on_table
			.permissions
			.iter()
			.any(|p| p.permission == "UPDATE" && p.column.as_deref() == Some("note"))
	);
	assert!(
		!on_table
			.permissions
			.iter()
			.any(|p| p.permission == "UPDATE" && p.column.as_deref() == Some("id"))
	);
	// A role can't be acted as; the page doesn't ask, and the port says there is no such user.
	assert!(matches!(
		MssqlBrowser
			.effective_permissions(&mut *s, Some("tempdb"), &role, &Securable::database())
			.await,
		Err(ssmw_application::Error::NotFound)
	));
	// The session is itself again, in master.
	let who = s
		.query(
			"SELECT CAST(IIF(ORIGINAL_LOGIN() = SUSER_SNAME() AND USER_NAME() = N'dbo', 1, 0) AS bit) AS itself;",
			&[],
			1,
		)
		.await
		.expect("who");
	assert_eq!(who[0].rows[0][0].as_bool(), Some(true));
	assert_eq!(s.database(), "master");
	// Straight in the session's own database (no hop), too.
	s.query("USE tempdb;", &[], 0).await.expect("use tempdb");
	assert_eq!(s.database(), "tempdb");
	let direct = MssqlBrowser
		.effective_permissions(&mut *s, Some("tempdb"), &user, &t)
		.await
		.expect("direct");
	assert_eq!(direct.total as usize, direct.permissions.len());
	assert!(
		direct
			.permissions
			.iter()
			.any(|p| p.permission == "SELECT" && p.column.is_none())
	);
	let who = s
		.query(
			"SELECT CAST(IIF(ORIGINAL_LOGIN() = SUSER_SNAME() AND USER_NAME() = N'dbo', 1, 0) AS bit) AS itself;",
			&[],
			1,
		)
		.await
		.expect("who");
	assert_eq!(who[0].rows[0][0].as_bool(), Some(true));
	s.query("USE master;", &[], 0).await.expect("use master");

	s.query(
		&format!(
			"EXEC tempdb.sys.sp_executesql N'DROP TABLE dbo.[{table}]; ALTER ROLE [{role}] DROP MEMBER [{user}]; \
			 DROP ROLE [{role}]; DROP USER [{user}];';"
		),
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one table and its columns, in steps")]
async fn permissions_of_an_object_go_down_to_its_columns() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::permissions::{
		PermissionChange, PermissionState as S, PermissionsChange, Refusal, Securable, SecurableKind, Subject,
	};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (user, role, table) = (
		format!("ssmw]cu_{stamp}"),
		format!("ssmw]cr_{stamp}"),
		format!("ssmw]ct_{stamp}"),
	);
	let q = |name: &str| format!("[{}]", name.replace(']', "]]"));
	let run = |sql: String| [("stmt", SqlParam::Text(sql))];
	s.query(
		"EXEC tempdb.sys.sp_executesql @stmt;",
		&run(format!(
			"CREATE USER {u} WITHOUT LOGIN; CREATE ROLE {r}; CREATE TABLE dbo.{t} (id int, [sec]]ret] int, note int); \
			 CREATE TYPE dbo.{t} AS TABLE (id int); GRANT EXECUTE ON TYPE::dbo.{t} TO {r}; GRANT ALTER ON ROLE::{r} TO {u}; \
			 GRANT SELECT ON dbo.{t} TO {r};",
			u = q(&user),
			r = q(&role),
			t = q(&table)
		)),
		0,
	)
	.await
	.expect("fixtures");
	let t = Securable::object(SecurableKind::Table, "dbo", &table);
	let subject = Subject::Securable(t.clone());
	macro_rules! read {
		() => {
			MssqlBrowser
				.permissions_form(&mut *s, Some("tempdb"), &subject)
				.await
				.expect("form")
		};
	}
	let form = read!();
	assert_eq!(
		form.entries.len(),
		1,
		"the type of the same name has its own: {:?}",
		form.entries
	);
	assert_eq!(form.state(&role, &t, None, "SELECT", "dbo"), S::Grant);
	assert!(form.securables.is_empty() && form.principals.len() > 2);
	assert_eq!(form.on, Some(t.clone()));
	assert_eq!(form.columns, ["id", "sec]ret", "note"]);
	let dbo = form.principal("dbo").expect("dbo");
	assert!(dbo.owner && dbo.refused == Some(Refusal::Special));
	assert!(form.principal(&user).expect("user").impersonable);

	let step = |grantee: &str, column: Option<&str>, grantor: Option<&str>, whole, from, to| PermissionChange {
		grantee: grantee.into(),
		securable: t.clone(),
		column: column.map(Into::into),
		permission: "SELECT".into(),
		grantor: grantor.map(Into::into),
		whole,
		from,
		to,
	};
	let save = |changes| PermissionsChange {
		database: Some("tempdb".into()),
		subject: subject.clone(),
		changes,
	};
	let secret = Some("sec]ret");
	// The role loses one column of its table grant and is denied another; the user gets one column and nothing else.
	MssqlBrowser
		.save_permissions(
			&mut *s,
			&save(vec![
				step(&role, secret, Some("dbo"), S::Grant, S::None, S::ColumnRevoke),
				step(&role, Some("note"), Some("dbo"), S::Grant, S::None, S::Deny),
				step(&user, Some("id"), None, S::None, S::None, S::WithGrant),
			]),
		)
		.await
		.expect("columns");
	let form = read!();
	assert_eq!(form.state(&role, &t, None, "SELECT", "dbo"), S::Grant);
	assert_eq!(form.state(&role, &t, secret, "SELECT", "dbo"), S::ColumnRevoke);
	assert_eq!(form.state(&role, &t, Some("note"), "SELECT", "dbo"), S::Deny);
	assert_eq!(form.state(&user, &t, Some("id"), "SELECT", "dbo"), S::WithGrant);
	// As the table again; a page that saw another table permission is out of date.
	assert!(matches!(
		MssqlBrowser
			.save_permissions(
				&mut *s,
				&save(vec![step(
					&role,
					secret,
					Some("dbo"),
					S::None,
					S::ColumnRevoke,
					S::None
				)])
			)
			.await,
		Err(ssmw_application::Error::Conflict(_))
	));
	MssqlBrowser
		.save_permissions(
			&mut *s,
			&save(vec![
				step(&role, secret, Some("dbo"), S::Grant, S::ColumnRevoke, S::None),
				step(&role, Some("note"), Some("dbo"), S::Grant, S::Deny, S::None),
				step(&user, Some("id"), Some("dbo"), S::None, S::WithGrant, S::Grant),
			]),
		)
		.await
		.expect("back");
	let form = read!();
	assert_eq!(form.entries.len(), 2, "{:?}", form.entries);
	assert_eq!(form.state(&user, &t, Some("id"), "SELECT", "dbo"), S::Grant);

	// The other kinds: what the role and the user have on the type and the role.
	let of_role = permissions(&mut *s, Some("tempdb"), &role).await.expect("role");
	let as_type = Securable::object(SecurableKind::Type, "dbo", &table);
	assert_eq!(of_role.state(&role, &as_type, None, "EXECUTE", "dbo"), S::Grant);
	assert!(of_role.securables.iter().any(|x| x.same(&as_type)));
	assert_eq!(of_role.others, 0);
	let of_user = permissions(&mut *s, Some("tempdb"), &user).await.expect("user");
	let as_role = Securable::named(SecurableKind::Role, &role);
	assert_eq!(of_user.state(&user, &as_role, None, "ALTER", "dbo"), S::Grant);
	let on_role = MssqlBrowser
		.effective_permissions(&mut *s, Some("tempdb"), &user, &as_role)
		.await
		.expect("effective on the role");
	assert!(on_role.permissions.iter().any(|p| p.permission == "ALTER"));
	assert!(matches!(
		MssqlBrowser
			.permissions_form(
				&mut *s,
				Some("tempdb"),
				&Subject::Securable(Securable::object(SecurableKind::Table, "dbo", "no such table")),
			)
			.await,
		Err(ssmw_application::Error::NotFound)
	));
	s.query(
		"EXEC tempdb.sys.sp_executesql @stmt;",
		&run(format!(
			"DROP TABLE dbo.{t}; DROP TYPE dbo.{t}; DROP USER {u}; DROP ROLE {r};",
			u = q(&user),
			r = q(&role),
			t = q(&table)
		)),
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one login and one role, in steps")]
async fn server_permissions_of_logins_and_roles() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::permissions::{
		PermissionChange, PermissionState as S, PermissionsChange, PrincipalKind, Refusal, Securable, SecurableKind,
		Subject,
	};
	let mut s = session!();
	// Not in master: the server's permissions change there only.
	s.query("USE tempdb;", &[], 0).await.expect("use tempdb");
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (login, role) = (format!("ssmw_sl_{stamp}"), format!("ssmw_sr_{stamp}"));
	s.query(
		&format!(
			"CREATE LOGIN [{login}] WITH PASSWORD = N'Pw-{stamp}-xY1!', CHECK_POLICY = OFF; CREATE SERVER ROLE [{role}]; \
			 ALTER SERVER ROLE [{role}] ADD MEMBER [{login}];"
		),
		&[],
		0,
	)
	.await
	.expect("fixtures");
	let (server, on_role) = (Securable::server(), Securable::named(SecurableKind::ServerRole, &role));
	let form = permissions(&mut *s, None, &login).await.expect("login");
	let me = form.principal(&login).expect("listed");
	assert!(me.kind == PrincipalKind::Login && me.impersonable && me.refused.is_none());
	assert_eq!(form.state(&login, &server, None, "CONNECT SQL", "sa"), S::Grant);
	assert!(form.permissions_of(&server).contains(&"VIEW SERVER STATE".to_owned()));
	assert!(form.securables.iter().any(|x| x.same(&on_role)));
	assert!(
		form
			.securables
			.iter()
			.any(|x| x.kind == SecurableKind::Endpoint && x.name.as_deref() == Some("TSQL Default TCP"))
	);

	let step = |grantee: &str, on: &Securable, permission: &str, grantor: Option<&str>, from, to| PermissionChange {
		grantee: grantee.into(),
		securable: on.clone(),
		column: None,
		permission: permission.into(),
		grantor: grantor.map(Into::into),
		whole: S::None,
		from,
		to,
	};
	let save = |subject: Subject, changes| PermissionsChange {
		database: None,
		subject,
		changes,
	};
	MssqlBrowser
		.save_permissions(
			&mut *s,
			&save(
				Subject::Grantee(login.clone()),
				vec![
					step(&login, &server, "ALTER TRACE", None, S::None, S::WithGrant),
					step(&login, &on_role, "ALTER", None, S::None, S::Deny),
				],
			),
		)
		.await
		.expect("the login's");
	MssqlBrowser
		.save_permissions(
			&mut *s,
			&save(
				Subject::Securable(server.clone()),
				vec![
					step(&role, &server, "VIEW SERVER STATE", None, S::None, S::Grant),
					step(&login, &server, "ALTER TRACE", Some("sa"), S::WithGrant, S::Grant),
				],
			),
		)
		.await
		.expect("the server's");
	assert_eq!(s.database(), "tempdb");
	let form = MssqlBrowser
		.permissions_form(&mut *s, None, &Subject::Securable(server.clone()))
		.await
		.expect("server");
	assert_eq!(form.state(&login, &server, None, "ALTER TRACE", "sa"), S::Grant);
	assert_eq!(form.state(&role, &server, None, "VIEW SERVER STATE", "sa"), S::Grant);
	assert_eq!(
		form.principal(&role).map(|p| (p.kind, p.impersonable)),
		Some((PrincipalKind::ServerRole, false))
	);
	assert_eq!(
		form.principal("sysadmin").and_then(|p| p.refused),
		Some(Refusal::FixedRole)
	);
	assert_eq!(form.principal("sa").and_then(|p| p.refused), Some(Refusal::Special));
	assert!(form.principal("public").is_some_and(|p| p.refused.is_none()));
	let of_role = MssqlBrowser
		.permissions_form(&mut *s, None, &Subject::Securable(on_role.clone()))
		.await
		.expect("role");
	assert_eq!(of_role.entries.len(), 1);
	assert_eq!(of_role.state(&login, &on_role, None, "ALTER", "sa"), S::Deny);

	let effective = MssqlBrowser
		.effective_permissions(&mut *s, None, &login, &server)
		.await
		.expect("effective");
	assert!(effective.impersonated);
	assert!(
		effective
			.permissions
			.iter()
			.any(|p| p.permission == "VIEW SERVER STATE"),
		"through its role"
	);
	let who = s
		.query(
			"SELECT CAST(IIF(ORIGINAL_LOGIN() = SUSER_SNAME(), 1, 0) AS bit) AS itself;",
			&[],
			1,
		)
		.await
		.expect("who");
	assert_eq!(who[0].rows[0][0].as_bool(), Some(true));
	s.query(
		&format!(
			"IF SUSER_ID(N'{role}') IS NOT NULL BEGIN ALTER SERVER ROLE [{role}] DROP MEMBER [{login}]; \
			 DROP SERVER ROLE [{role}]; END; IF SUSER_ID(N'{login}') IS NOT NULL DROP LOGIN [{login}];"
		),
		&[],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
async fn server_credentials_are_created_changed_and_dropped() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::Secret;
	use ssmw_domain::credential::CredentialChange;
	let _agent = support::turn(support::Turn::Agent).await;
	let _databases = support::turn(support::Turn::ReadsDatabases).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (name, login) = (format!("ssmw_cr]{stamp}"), format!("ssmw_crl_{stamp}"));
	let new = CredentialChange {
		name: name.clone(),
		identity: "dom\\o'neil".into(),
		secret: Some(Secret("it's ]secret".into())),
		..CredentialChange::default()
	};
	MssqlBrowser.save_credential(&mut *s, &new, None).await.expect("create");
	assert!(matches!(
		MssqlBrowser.save_credential(&mut *s, &new, None).await,
		Err(ssmw_application::Error::Conflict(_))
	));
	let form = MssqlBrowser
		.credential_form(&mut *s, None, Some(&name))
		.await
		.expect("form");
	let current = form.credential.clone().expect("listed");
	assert_eq!(current.identity, "dom\\o'neil");
	assert_eq!(current.provider, None);
	assert_eq!(form.logins, Vec::<String>::new());
	assert_eq!(form.proxies, Some(Vec::new()), "sa reads msdb");
	assert!(form.sees_all);

	// A new identity without the secret erases it only when that is confirmed.
	let mut change = CredentialChange::from_details(None, &current);
	change.identity = "svc".into();
	assert!(matches!(
		MssqlBrowser.save_credential(&mut *s, &change, Some(&current)).await,
		Err(ssmw_application::Error::Invalid(_))
	));
	change.erase_secret = true;
	MssqlBrowser
		.save_credential(&mut *s, &change, Some(&current))
		.await
		.expect("alter");
	// The page's copy is old now.
	assert!(matches!(
		MssqlBrowser.save_credential(&mut *s, &change, Some(&current)).await,
		Err(ssmw_application::Error::Conflict(_))
	));
	let changed = MssqlBrowser
		.credential_form(&mut *s, None, Some(&name))
		.await
		.expect("again")
		.credential
		.expect("still there");
	assert_eq!(changed.identity, "svc");

	// A login mapped to it keeps it.
	s.query(
		&format!(
			"CREATE LOGIN [{login}] WITH PASSWORD = N'Cr3d-{stamp}!x', CHECK_POLICY = OFF; ALTER LOGIN [{login}] WITH \
			 CREDENTIAL = [{}];",
			name.replace(']', "]]")
		),
		&[],
		0,
	)
	.await
	.expect("login");
	let mapped = MssqlBrowser
		.credential_form(&mut *s, None, Some(&name))
		.await
		.expect("mapped");
	assert_eq!(mapped.logins, std::slice::from_ref(&login));
	assert!(MssqlBrowser.drop_credential(&mut *s, None, &name).await.is_err());
	s.query(
		&format!("ALTER LOGIN [{login}] WITH NO CREDENTIAL; DROP LOGIN [{login}];"),
		&[],
		0,
	)
	.await
	.expect("unmap");
	MssqlBrowser.drop_credential(&mut *s, None, &name).await.expect("drop");
	assert!(
		MssqlBrowser
			.credential_form(&mut *s, None, Some(&name))
			.await
			.expect("gone")
			.credential
			.is_none()
	);
	assert!(
		MssqlBrowser
			.drop_credential(&mut *s, None, "##xp_cmdshell_proxy_account##")
			.await
			.is_err()
	);
	s.close().await;
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "a database scoped credential through its whole life"
)]
async fn scoped_credentials_need_a_master_key_and_free_sources() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::Secret;
	use ssmw_domain::credential::CredentialChange;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (db, name, source) = (
		format!("ssmw_sc_{stamp}"),
		format!("ssmw_sc]{stamp}"),
		format!("ssmw_src_{stamp}"),
	);
	s.query(&format!("CREATE DATABASE [{db}];"), &[], 0)
		.await
		.expect("database");
	let new = CredentialChange {
		database: Some(db.clone()),
		name: name.clone(),
		identity: "SHARED ACCESS SIGNATURE".into(),
		secret: Some(Secret("sv=2024&sig=it's".into())),
		..CredentialChange::default()
	};
	let before = MssqlBrowser
		.credential_form(&mut *s, Some(&db), None)
		.await
		.expect("form");
	assert!(!before.master_key);
	assert!(before.sees_all);
	let refused = MssqlBrowser.save_credential(&mut *s, &new, None).await;
	assert!(
		matches!(&refused, Err(ssmw_application::Error::Sql { number: 15581, .. })),
		"{refused:?}"
	);
	assert_eq!(s.database(), "master", "back after a refusal");
	s.query(
		&format!("EXEC [{db}].sys.sp_executesql N'CREATE MASTER KEY ENCRYPTION BY PASSWORD = N''Mk-{stamp}-x!Y'';';"),
		&[],
		0,
	)
	.await
	.expect("master key");
	MssqlBrowser.save_credential(&mut *s, &new, None).await.expect("create");
	assert_eq!(s.database(), "master");
	let form = MssqlBrowser
		.credential_form(&mut *s, Some(&db), Some(&name))
		.await
		.expect("form");
	assert!(form.master_key);
	let current = form.credential.expect("listed");
	assert_eq!(current.identity, "SHARED ACCESS SIGNATURE");
	assert_eq!(form.sources, Vec::<String>::new());
	let listed = MssqlBrowser
		.list(
			&mut *s,
			&ObjectRef {
				kind: ObjectKind::ScopedCredentialsFolder,
				database: Some(db.clone()),
				schema: None,
				name: None,
				child: None,
				object_id: None,
			},
		)
		.await
		.expect("tree");
	assert_eq!(
		listed.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(),
		[name.as_str()]
	);
	assert_eq!(listed[0].reference.kind, ObjectKind::ScopedCredential);

	// A new secret, same identity.
	let mut change = CredentialChange::from_details(Some(&db), &current);
	change.secret = Some(Secret("sv=2025&sig=new".into()));
	MssqlBrowser
		.save_credential(&mut *s, &change, Some(&current))
		.await
		.expect("alter");

	// An external data source on it keeps it.
	s.query(
		&format!(
			"EXEC [{db}].sys.sp_executesql N'CREATE EXTERNAL DATA SOURCE [{source}] WITH (TYPE = BLOB_STORAGE, \
			 LOCATION = ''https://acct.blob.core.windows.net/c'', CREDENTIAL = [{}]);';",
			name.replace(']', "]]")
		),
		&[],
		0,
	)
	.await
	.expect("source");
	let used = MssqlBrowser
		.credential_form(&mut *s, Some(&db), Some(&name))
		.await
		.expect("used");
	assert_eq!(used.sources, std::slice::from_ref(&source));
	assert!(MssqlBrowser.drop_credential(&mut *s, Some(&db), &name).await.is_err());
	s.query(
		&format!("EXEC [{db}].sys.sp_executesql N'DROP EXTERNAL DATA SOURCE [{source}];';"),
		&[],
		0,
	)
	.await
	.expect("drop source");
	MssqlBrowser
		.drop_credential(&mut *s, Some(&db), &name)
		.await
		.expect("drop");
	assert!(
		MssqlBrowser
			.credential_form(&mut *s, Some(&db), Some(&name))
			.await
			.expect("gone")
			.credential
			.is_none()
	);
	s.query(&format!("DROP DATABASE [{db}];"), &[], 0)
		.await
		.expect("clean up");
	s.close().await;
}

#[tokio::test]
async fn certificates_and_keys_show_their_properties() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::keys::KeyKind;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let db = format!("ssmw_keys_{stamp}");
	s.query(&format!("CREATE DATABASE [{db}];"), &[], 0)
		.await
		.expect("database");
	s.query(
		&format!(
			"EXEC [{db}].sys.sp_executesql N'CREATE MASTER KEY ENCRYPTION BY PASSWORD = N''Mk-{stamp}-x!Y''; \
			 CREATE CERTIFICATE [c]]ert] WITH SUBJECT = N''Probe'', START_DATE = ''2019-01-01'', \
			 EXPIRY_DATE = ''2020-01-01''; \
			 CREATE ASYMMETRIC KEY ak WITH ALGORITHM = RSA_2048; \
			 CREATE SYMMETRIC KEY sk WITH ALGORITHM = AES_256 ENCRYPTION BY CERTIFICATE [c]]ert], PASSWORD = \
			 N''Sk-{stamp}-x!Y'';';"
		),
		&[],
		0,
	)
	.await
	.expect("keys");
	let folder = |kind| ObjectRef {
		kind,
		database: Some(db.clone()),
		schema: None,
		name: None,
		child: None,
		object_id: None,
	};
	let certs = MssqlBrowser
		.list(&mut *s, &folder(ObjectKind::CertificatesFolder))
		.await
		.expect("certificates");
	assert_eq!(certs.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), ["c]ert"]);
	assert_eq!(certs[0].reference.kind, ObjectKind::Certificate);
	for (kind, name) in [
		(ObjectKind::AsymmetricKeysFolder, "ak"),
		(ObjectKind::SymmetricKeysFolder, "sk"),
	] {
		let listed = MssqlBrowser.list(&mut *s, &folder(kind)).await.expect("keys");
		assert_eq!(
			listed.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(),
			[name],
			"{kind:?}"
		);
	}

	let cert = MssqlBrowser
		.key_properties(&mut *s, &db, KeyKind::Certificate, "c]ert")
		.await
		.expect("certificate");
	assert!(cert.master_key == Some(true) && cert.sees_all && cert.backups);
	let details = cert.key.expect("listed");
	assert_eq!(details.subject.as_deref(), Some("Probe"));
	assert!(details.expired && !details.expires_soon);
	assert!(details.private_key_unsaved());
	assert!(details.thumbprint.is_some_and(|t| t.starts_with("0x")));
	let asym = MssqlBrowser
		.key_properties(&mut *s, &db, KeyKind::AsymmetricKey, "ak")
		.await
		.expect("asymmetric")
		.key
		.expect("listed");
	assert_eq!(
		(asym.algorithm.as_deref(), asym.key_length),
		(Some("RSA_2048"), Some(2048))
	);
	let sym = MssqlBrowser
		.key_properties(&mut *s, &db, KeyKind::SymmetricKey, "sk")
		.await
		.expect("symmetric")
		.key
		.expect("listed");
	assert_eq!(sym.key_length, Some(256));
	let mut by = sym.encrypted_by.iter().map(|e| e.by.as_deref()).collect::<Vec<_>>();
	by.sort_unstable();
	assert_eq!(by, [None, Some("c]ert")]);
	assert!(
		MssqlBrowser
			.key_properties(&mut *s, &db, KeyKind::SymmetricKey, "none")
			.await
			.expect("missing")
			.key
			.is_none()
	);
	assert_eq!(s.database(), "master");
	s.query(&format!("DROP DATABASE [{db}];"), &[], 0)
		.await
		.expect("clean up");
	s.close().await;
}

#[tokio::test]
async fn database_encryption_shows_the_key_and_its_protector() {
	use ssmw_application::ports::ServerSecurity;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (db, cert) = (format!("ssmw_tde_{stamp}"), format!("ssmw_tde_{stamp}"));
	let plain = MssqlBrowser
		.database_encryption(&mut *s, "master")
		.await
		.expect("master");
	assert!(!plain.encrypted && plain.details && plain.key.is_none() && !plain.tempdb);
	// master's own master key is left in place when there was none: other tests and SQL Server's backups use it.
	s.query(
		&format!(
			"IF NOT EXISTS (SELECT 1 FROM sys.symmetric_keys WHERE name = N'##MS_DatabaseMasterKey##') CREATE MASTER KEY \
			 ENCRYPTION BY PASSWORD = N'Mk-{stamp}-x!Y'; CREATE CERTIFICATE [{cert}] WITH SUBJECT = N'TDE'; CREATE \
			 DATABASE [{db}];"
		),
		&[],
		0,
	)
	.await
	.expect("certificate");
	s.query(
		&format!(
			"EXEC [{db}].sys.sp_executesql N'CREATE DATABASE ENCRYPTION KEY WITH ALGORITHM = AES_256 ENCRYPTION BY \
			 SERVER CERTIFICATE [{cert}];'; ALTER DATABASE [{db}] SET ENCRYPTION ON;"
		),
		&[],
		0,
	)
	.await
	.expect("encryption");
	let tde = MssqlBrowser.database_encryption(&mut *s, &db).await.expect("tde");
	let key = tde.key.expect("a key");
	assert!(matches!(key.state, 2 | 3), "{}", key.state);
	assert_eq!((key.algorithm.as_deref(), key.key_length), (Some("AES"), Some(256)));
	let protector = tde.protector.expect("protector");
	assert_eq!(
		(protector.name.as_str(), protector.kind.as_str()),
		(cert.as_str(), "certificate")
	);
	assert!(protector.private_key_backup.is_none() && !protector.expired);
	// SQL Server encrypts tempdb a moment after the first database.
	let mut tempdb = MssqlBrowser
		.database_encryption(&mut *s, "tempdb")
		.await
		.expect("tempdb");
	for _ in 0..50 {
		if tempdb.encrypted {
			break;
		}
		tokio::time::sleep(std::time::Duration::from_millis(200)).await;
		tempdb = MssqlBrowser
			.database_encryption(&mut *s, "tempdb")
			.await
			.expect("tempdb");
	}
	assert!(tempdb.tempdb && tempdb.encrypted);
	assert_eq!(s.database(), "master");
	s.query(&format!("DROP DATABASE [{db}]; DROP CERTIFICATE [{cert}];"), &[], 0)
		.await
		.expect("clean up");
	s.close().await;
}

#[tokio::test]
async fn database_properties_read_and_options_script_applies() {
	use ssmw_application::ports::ServerManagement;
	use ssmw_domain::database::{DatabaseOptionsChange, RecoveryModel, UserAccess};
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let db = format!("ssmw_props]{stamp}");
	let quoted = format!("[{}]", db.replace(']', "]]"));
	s.query(&format!("CREATE DATABASE {quoted};"), &[], 0)
		.await
		.expect("database");
	let props = MssqlBrowser
		.database_properties(&mut *s, &db)
		.await
		.expect("properties");
	assert!(props.online() && !props.system && props.pinned().is_none());
	assert_eq!(props.files.iter().filter(|f| f.kind == "LOG").count(), 1);
	assert!(props.used_mb.is_some() && props.size_mb.is_some());
	assert!(props.logins.iter().any(|l| l == "sa"));
	let mut change = DatabaseOptionsChange {
		database: db.clone(),
		before: props.options.clone(),
		after: props.options.clone(),
		close_connections: true,
	};
	change.after.recovery = Some(RecoveryModel::Simple);
	change.after.read_committed_snapshot = true;
	change.after.access = UserAccess::Restricted;
	change.after.owner = Some("sa".into());
	change.after.target_recovery_seconds = 30;
	let ct = props.options.change_tracking.expect("change tracking read");
	assert!(!ct.on);
	change.after.change_tracking = Some(ssmw_domain::database::ChangeTracking {
		on: true,
		retention: 3,
		..ct
	});
	let qs = props.options.query_store.expect("Query Store read");
	change.after.query_store = Some(ssmw_domain::database::QueryStoreOptions {
		mode: ssmw_domain::database::QueryStoreMode::ReadWrite,
		max_size_mb: 500,
		..qs
	});
	assert_eq!(change.problems(), Vec::<String>::new());
	let script = ssmw_scripting::database::database_options_script(&change).expect("script");
	s.query(&script, &[], 0).await.expect("apply");
	let after = MssqlBrowser
		.database_properties(&mut *s, &db)
		.await
		.expect("again")
		.options;
	assert_eq!(after, change.after, "every change landed");
	assert!(
		matches!(
			MssqlBrowser.database_properties(&mut *s, "ssmw_no_such_db").await,
			Err(ssmw_application::Error::NotFound)
		),
		"a missing database"
	);
	s.query(&format!("DROP DATABASE {quoted};"), &[], 0)
		.await
		.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "every task on one database, in turn")]
async fn database_tasks_rename_offline_shrink_detach_attach_and_delete() {
	use ssmw_application::ports::ServerManagement;
	use ssmw_domain::database::{AttachDatabase, DatabaseTask, ShrinkFile, TaskKind};
	use ssmw_domain::server::Engine;
	use ssmw_scripting::database::{TaskContext, attach_database_script, database_task_script};
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let (db, renamed) = (format!("ssmw_task_{stamp}"), format!("ssmw_task]{stamp}"));
	s.query(&format!("CREATE DATABASE [{db}];"), &[], 0)
		.await
		.expect("database");
	let run = |name: &str, task: DatabaseTask, online: bool| {
		let ctx = TaskContext {
			engine: Engine::SqlServer,
			online,
			async_stats: false,
			access: ssmw_domain::database::UserAccess::Multi,
			snapshot: false,
			enters: true,
		};
		database_task_script(name, &task, &ctx).expect("script")
	};

	let props = MssqlBrowser.database_properties(&mut *s, &db).await.expect("props");
	assert_eq!(props.blocked(TaskKind::Delete), None);
	let master = MssqlBrowser
		.database_properties(&mut *s, "master")
		.await
		.expect("master");
	assert!(master.blocked(TaskKind::Detach).is_some(), "system databases stay");

	let (sql, _) = run(
		&db,
		DatabaseTask::Rename {
			to: renamed.clone(),
			close_connections: true,
		},
		true,
	);
	s.query(&sql, &[], 0).await.expect("rename");
	let props = MssqlBrowser
		.database_properties(&mut *s, &renamed)
		.await
		.expect("renamed");
	assert_eq!(
		props.options.access,
		ssmw_domain::database::UserAccess::Multi,
		"back to multi-user"
	);

	for task in [
		DatabaseTask::TakeOffline {
			close_connections: true,
		},
		DatabaseTask::BringOnline,
	] {
		let (sql, _) = run(&renamed, task, true);
		s.query(&sql, &[], 0).await.expect("offline / online");
	}
	let (sql, home) = run(
		&renamed,
		DatabaseTask::ShrinkFile {
			file: props.files[0].name.clone(),
			how: ShrinkFile::Release,
		},
		true,
	);
	assert_eq!(home.as_deref(), Some(renamed.as_str()));
	s.query(
		&format!("USE [{}]; {sql} USE [master];", renamed.replace(']', "]]")),
		&[],
		0,
	)
	.await
	.expect("shrink file");
	let (sql, _) = run(&renamed, DatabaseTask::ShrinkDatabase { reorganize: Some(10) }, true);
	s.query(&sql, &[], 0).await.expect("shrink database");

	let paths: Vec<String> = props.files.iter().map(|f| f.path.clone()).collect();
	let (sql, _) = run(
		&renamed,
		DatabaseTask::Detach {
			close_connections: true,
			update_statistics: false,
		},
		true,
	);
	s.query(&sql, &[], 0).await.expect("detach");
	assert!(matches!(
		MssqlBrowser.database_properties(&mut *s, &renamed).await,
		Err(ssmw_application::Error::NotFound)
	));
	let attach = AttachDatabase {
		name: db.clone(),
		files: paths,
		rebuild_log: false,
		owner: Some("sa".into()),
	};
	assert_eq!(attach.problems(), Vec::<String>::new());
	s.query(&attach_database_script(&attach).expect("attach"), &[], 0)
		.await
		.expect("attach");
	let back = MssqlBrowser.database_properties(&mut *s, &db).await.expect("attached");
	assert_eq!(back.options.owner.as_deref(), Some("sa"));

	let (sql, _) = run(
		&db,
		DatabaseTask::Delete {
			close_connections: true,
			delete_history: true,
		},
		true,
	);
	s.query(&sql, &[], 0).await.expect("delete");
	assert!(MssqlBrowser.database_properties(&mut *s, &db).await.is_err());
	assert_eq!(s.database(), "master");
	s.close().await;
}

/// From `master`, a connection that waits while the database becomes single-user is in it before the next statement, and
/// the rename fails with error 924.
#[tokio::test]
async fn a_database_in_use_is_renamed() {
	use ssmw_domain::database::{DatabaseTask, UserAccess};
	use ssmw_domain::server::Engine;
	use ssmw_scripting::database::{TaskContext, database_task_script};
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let names = [format!("ssmw_busy_{stamp}"), format!("ssmw_busy_{stamp}_2")];
	s.query(&format!("CREATE DATABASE [{}];", names[0]), &[], 0)
		.await
		.expect("database");
	let others: Vec<_> = (0..4)
		.map(|_| {
			let names = names.clone();
			tokio::spawn(async move {
				loop {
					let Some(mut other) = sa().await else { return };
					// Until the connection is closed by a rename.
					while other.query("SELECT 1;", &[], 0).await.is_ok() {
						for name in &names {
							let _ = other
								.query(&format!("USE [{name}]; SELECT COUNT(*) FROM sys.objects;"), &[], 0)
								.await;
						}
						tokio::time::sleep(std::time::Duration::from_millis(1)).await;
					}
				}
			})
		})
		.collect();
	let ctx = TaskContext {
		engine: Engine::SqlServer,
		online: true,
		async_stats: false,
		access: UserAccess::Multi,
		snapshot: false,
		enters: true,
	};
	let mut results = Vec::new();
	for turn in 0..4 {
		let task = DatabaseTask::Rename {
			to: names[(turn + 1) % 2].clone(),
			close_connections: true,
		};
		let (sql, _) = database_task_script(&names[turn % 2], &task, &ctx).expect("script");
		results.push(s.query(&sql, &[], 0).await.map(|_| ()));
		if results.last().is_some_and(Result::is_err) {
			break;
		}
	}
	for other in &others {
		other.abort();
	}
	for name in &names {
		let _ = s
			.query(
				&format!(
					"IF DB_ID(N'{name}') IS NOT NULL\nBEGIN\n\tALTER DATABASE [{name}] SET SINGLE_USER WITH ROLLBACK \
					 IMMEDIATE;\n\tDROP DATABASE [{name}];\nEND;"
				),
				&[],
				0,
			)
			.await;
	}
	assert!(results.iter().all(Result::is_ok), "{results:?}");
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "every kind of change on one database, in turn")]
async fn database_files_and_filegroups_grow_add_rename_and_remove() {
	use ssmw_application::ports::ServerManagement;
	use ssmw_domain::database::{AddedFile, FileChange, FilegroupChange, FilesChange, Growth, MaxSize};
	use ssmw_scripting::database::files_script;
	let _databases = support::turn(support::Turn::ClosesConnections).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let db = format!("ssmw_files_{stamp}");
	s.query(&format!("CREATE DATABASE [{db}];"), &[], 0)
		.await
		.expect("database");
	let props = MssqlBrowser.database_properties(&mut *s, &db).await.expect("props");
	assert_eq!(props.filegroups.len(), 1, "PRIMARY");
	let data = props.files.iter().find(|f| f.file_id == 1).expect("primary").clone();
	let folder = data.path.rsplit_once('/').map(|(d, _)| d.to_owned()).expect("folder");
	let add = FilesChange {
		database: db.clone(),
		files: vec![
			FileChange {
				name: data.name.clone(),
				size_mb: Some(64),
				max_size: Some(MaxSize::Megabytes(1024)),
				growth: Some(Growth::Megabytes(32)),
				..FileChange::default()
			},
			FileChange {
				name: "extra".into(),
				added: Some(AddedFile {
					log: false,
					filegroup: Some("Archive".into()),
					path: Some(format!("{folder}/{db}_extra.ndf")),
				}),
				size_mb: Some(8),
				growth: Some(Growth::Megabytes(64)),
				max_size: Some(MaxSize::Unlimited),
				..FileChange::default()
			},
		],
		filegroups: vec![FilegroupChange {
			name: "Archive".into(),
			add: true,
			make_default: true,
			..FilegroupChange::default()
		}],
		..FilesChange::default()
	};
	assert_eq!(add.problems(&props.files, &props.filegroups), Vec::<String>::new());
	s.query(&files_script(&add).expect("script"), &[], 0)
		.await
		.expect("add");
	let props = MssqlBrowser.database_properties(&mut *s, &db).await.expect("again");
	assert!(
		props
			.filegroups
			.iter()
			.any(|g| g.name == "Archive" && g.default && g.files == 1)
	);
	let primary = props.files.iter().find(|f| f.file_id == 1).expect("primary");
	assert_eq!((primary.size_mb.as_str(), primary.growth), ("64.00", 32));
	assert_eq!(primary.max_size_mb.as_deref(), Some("1024.00"));

	let locked = |name: &str, read_only: bool| FilesChange {
		database: db.clone(),
		filegroups: vec![FilegroupChange {
			name: name.into(),
			read_only: Some(read_only),
			..FilegroupChange::default()
		}],
		close_connections: true,
		access: ssmw_domain::database::UserAccess::Restricted,
		..FilesChange::default()
	};
	let mut other = sa().await.expect("another connection");
	for read_only in [true, false] {
		other
			.query(&format!("USE [{db}];"), &[], 0)
			.await
			.expect("in the database");
		s.query(&files_script(&locked("Archive", read_only)).expect("script"), &[], 0)
			.await
			.expect("a filegroup needs the database alone");
		assert_eq!(s.database(), "master", "back where it was");
		other = sa().await.expect("the other one was closed");
		let props = MssqlBrowser.database_properties(&mut *s, &db).await.expect("again");
		let group = props.filegroups.iter().find(|g| g.name == "Archive").expect("Archive");
		assert_eq!(group.read_only, read_only);
		assert_eq!(props.options.access, ssmw_domain::database::UserAccess::Restricted);
	}
	s.query(&files_script(&locked("nowhere", true)).expect("script"), &[], 0)
		.await
		.expect_err("no such filegroup");
	let props = MssqlBrowser.database_properties(&mut *s, &db).await.expect("again");
	assert_eq!(
		props.options.access,
		ssmw_domain::database::UserAccess::Restricted,
		"not left to one connection"
	);

	let remove = FilesChange {
		database: db.clone(),
		files: vec![FileChange {
			name: "extra".into(),
			remove: true,
			..FileChange::default()
		}],
		filegroups: vec![
			FilegroupChange {
				name: "PRIMARY".into(),
				make_default: true,
				..FilegroupChange::default()
			},
			FilegroupChange {
				name: "Archive".into(),
				remove: true,
				..FilegroupChange::default()
			},
		],
		..FilesChange::default()
	};
	s.query(&files_script(&remove).expect("script"), &[], 0)
		.await
		.expect("remove");
	let props = MssqlBrowser.database_properties(&mut *s, &db).await.expect("after");
	assert_eq!(props.filegroups.len(), 1);
	assert!(props.files.iter().all(|f| f.name != "extra"));
	s.query(&format!("DROP DATABASE [{db}];"), &[], 0)
		.await
		.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "masks, unmask and a policy, each changed and read back"
)]
async fn data_masking_and_row_level_security_script_and_read_back() {
	use ssmw_application::ports::ServerSecurity;
	use ssmw_domain::data_security::{
		BlockOperation, MaskChange, MaskFunction, MaskingChange, NewPredicate, PolicyChange, PredicateKind, UnmaskChange,
		UnmaskScope,
	};
	use ssmw_scripting::data_security::{masking_script, policy_script};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let db = format!("ssmw_ds_{stamp}");
	s.query(&format!("CREATE DATABASE [{db}];"), &[], 0)
		.await
		.expect("database");
	s.query(
		&format!(
			"EXEC [{db}].sys.sp_executesql N'CREATE TABLE dbo.People (Id int PRIMARY KEY, Email nvarchar(200), Phone \
			 varchar(20) NOT NULL, Salary money, TenantId int); EXEC (N''CREATE SCHEMA rls''); EXEC (N''CREATE FUNCTION \
			 rls.fn_tenant(@TenantId int) RETURNS TABLE WITH SCHEMABINDING AS RETURN SELECT 1 AS allowed WHERE \
			 @TenantId = 1''); CREATE USER reader WITHOUT LOGIN;';"
		),
		&[],
		0,
	)
	.await
	.expect("objects");
	let form = MssqlBrowser.masking_form(&mut *s, &db).await.expect("masking form");
	assert!(form.masked.is_empty() && form.principals.iter().any(|p| p == "reader"));
	assert!(form.columns.iter().any(|c| c.column == "Phone"));
	let mask = |column: &str, function: MaskFunction, masked: bool| MaskChange {
		schema: "dbo".into(),
		table: "People".into(),
		column: column.into(),
		function: Some(function),
		masked,
	};
	let change = MaskingChange {
		database: db.clone(),
		masks: vec![
			mask("Email", MaskFunction::Email, false),
			mask(
				"Phone",
				MaskFunction::Partial {
					prefix: 1,
					padding: "XXX".into(),
					suffix: 2,
				},
				false,
			),
			mask(
				"Salary",
				MaskFunction::Random {
					low: "1".into(),
					high: "100".into(),
				},
				false,
			),
		],
		unmask: vec![UnmaskChange {
			principal: "reader".into(),
			scope: UnmaskScope::Database,
			grant: true,
			cascade: false,
		}],
	};
	let sql = masking_script(&change).expect("masks");
	s.query(&format!("USE [{db}]; {sql} USE [master];"), &[], 0)
		.await
		.expect("apply masks");
	let form = MssqlBrowser.masking_form(&mut *s, &db).await.expect("again");
	let functions: Vec<_> = form.masked.iter().map(|m| MaskFunction::parse(&m.function)).collect();
	assert_eq!(functions.len(), 3);
	assert!(functions.iter().all(Option::is_some), "{:?}", form.masked);
	assert_eq!(form.grants.len(), 1);
	// A changed mask keeps the column NOT NULL.
	let change = MaskingChange {
		database: db.clone(),
		masks: vec![mask("Phone", MaskFunction::Default, true)],
		unmask: Vec::new(),
	};
	let sql = masking_script(&change).expect("change");
	s.query(&format!("USE [{db}]; {sql} USE [master];"), &[], 0)
		.await
		.expect("change mask");

	let predicate = NewPredicate {
		function_schema: "rls".into(),
		function: "fn_tenant".into(),
		arguments: vec!["TenantId".into()],
		table_schema: "dbo".into(),
		table: "People".into(),
	};
	let policies = MssqlBrowser.policy_form(&mut *s, &db).await.expect("policy form");
	assert_eq!(policies.functions.len(), 1);
	assert_eq!(policies.functions[0].parameters.len(), 1);
	let create = PolicyChange::Create {
		schema: "rls".into(),
		name: "tenant".into(),
		predicates: vec![
			(PredicateKind::Filter, predicate.clone()),
			(PredicateKind::Block(Some(BlockOperation::AfterInsert)), predicate),
		],
		enabled: true,
		schema_binding: true,
	};
	assert_eq!(create.problems(&policies), Vec::<String>::new());
	for change in [
		create,
		PolicyChange::State {
			schema: "rls".into(),
			name: "tenant".into(),
			enabled: false,
		},
		PolicyChange::DropPredicate {
			schema: "rls".into(),
			name: "tenant".into(),
			kind: PredicateKind::Block(Some(BlockOperation::AfterInsert)),
			table_schema: "dbo".into(),
			table: "People".into(),
		},
	] {
		let sql = policy_script(&change).expect("policy");
		s.query(
			&format!("USE [{db}]; EXEC (N'{}'); USE [master];", sql.replace('\'', "''")),
			&[],
			0,
		)
		.await
		.expect("apply policy");
	}
	let policies = MssqlBrowser.policy_form(&mut *s, &db).await.expect("policies");
	assert_eq!(policies.policies.len(), 1);
	let policy = &policies.policies[0];
	assert!(!policy.enabled && policy.schema_bound);
	assert_eq!(policy.predicates.len(), 1);
	assert_eq!(policy.predicates[0].kind, PredicateKind::Filter);
	assert_eq!(s.database(), "master");
	s.query(&format!("DROP DATABASE [{db}];"), &[], 0)
		.await
		.expect("clean up");
	s.close().await;
}

#[tokio::test]
async fn server_properties_read_the_instance() {
	use ssmw_application::ports::ServerManagement;
	let mut s = session!();
	let props = MssqlBrowser.server_properties(&mut *s).await.expect("properties");
	assert!(!props.name.is_empty() && !props.version.is_empty());
	assert!(props.sysadmin, "the tests sign in as sa");
	assert!(props.data_path.is_some());
	if props.linux {
		assert!(!props.registry(), "Linux keeps these in mssql.conf");
	}
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one linked server through its whole life")]
async fn linked_servers_are_added_changed_tested_and_dropped() {
	use ssmw_application::ports::ServerManagement;
	use ssmw_domain::Secret;
	use ssmw_domain::linked::{LinkedLogin, LinkedServerChange, LinkedTarget, LoginMapping};
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let name = format!("ssmw_link_{stamp}");
	let form = MssqlBrowser.linked_server_form(&mut *s, None).await.expect("form");
	// SQL Server's own provider comes first: SQLNCLI before 2019.
	let provider = form.providers.first().cloned().expect("a provider");
	assert!(form.server.is_none() && ["MSOLEDBSQL", "SQLNCLI"].contains(&provider.as_str()));
	let password = std::env::var("MSSQL_SA_PASSWORD").expect("password");
	// Back to this same server, as sa: what sp_testlinkedserver can reach from inside the container.
	let change = LinkedServerChange {
		name: name.clone(),
		target: Some(LinkedTarget::Provider {
			product: String::new(),
			provider,
			data_source: "localhost".into(),
			location: None,
			provider_string: Some(Secret("Encrypt=no;TrustServerCertificate=yes".into())),
			catalog: None,
		}),
		options: ssmw_domain::linked::LinkedOptions {
			rpc_out: true,
			// 2017 for Linux refuses it.
			promotion: form.can_promote,
			..ssmw_scripting::linked::default_options()
		},
		logins: vec![LinkedLogin {
			local: None,
			mapping: LoginMapping::Remote {
				user: "sa".into(),
				password: Some(Secret(password.clone())),
			},
		}],
		..LinkedServerChange::default()
	};
	assert_eq!(change.problems(), Vec::<String>::new());
	MssqlBrowser
		.save_linked_server(&mut *s, &change, None)
		.await
		.expect("add");
	let read = MssqlBrowser
		.linked_server_form(&mut *s, Some(&name))
		.await
		.expect("read")
		.server
		.expect("listed");
	assert!(read.options.rpc_out);
	assert_eq!(read.options.promotion, form.can_promote);
	assert_eq!(
		read.logins,
		[LinkedLogin {
			local: None,
			mapping: LoginMapping::Remote {
				user: "sa".into(),
				password: None
			}
		}]
	);
	MssqlBrowser
		.test_linked_server(&mut *s, &name)
		.await
		.expect("reachable");
	// Change an option; the stored password stays.
	let mut again = change.clone();
	again.original = Some(name.clone());
	again.target = None;
	// From the options as read, like the page.
	again.options = read.options.clone();
	again.options.rpc_out = false;
	again.logins = read.logins.clone();
	MssqlBrowser
		.save_linked_server(&mut *s, &again, Some(&read))
		.await
		.expect("change");
	MssqlBrowser
		.test_linked_server(&mut *s, &name)
		.await
		.expect("still reachable");
	MssqlBrowser.drop_linked_server(&mut *s, &name).await.expect("drop");
	assert!(
		MssqlBrowser
			.linked_server_form(&mut *s, Some(&name))
			.await
			.expect("gone")
			.server
			.is_none()
	);
	// A login without the right to: refused, and sp_addlinkedserver's own transaction doesn't stay open.
	s.query(
		&format!("CREATE LOGIN [{name}] WITH PASSWORD = N'Ssmw-{stamp}!'; EXECUTE AS LOGIN = N'{name}';"),
		&[],
		0,
	)
	.await
	.expect("limited login");
	let refused = MssqlBrowser.save_linked_server(&mut *s, &change, None).await;
	let open = s.open_transactions().await.expect("open transactions");
	s.query(
		&format!("IF @@TRANCOUNT > 0 ROLLBACK; REVERT; DROP LOGIN [{name}];"),
		&[],
		0,
	)
	.await
	.expect("cleanup");
	assert!(refused.is_err());
	assert_eq!(open, Some(0));
	s.close().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "a job made, changed and read back")]
async fn jobs_are_made_and_changed_from_the_job_page() {
	use ssmw_application::ports::AgentJobs;
	use ssmw_domain::metadata::{JobDefinition, JobSchedule, JobStep};
	use ssmw_scripting::job_script::job_save_script;
	let _agent = support::turn(support::Turn::Agent).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let name = format!("ssmw_job_{stamp}");
	let form = MssqlBrowser.job_form(&mut *s, None, None).await.expect("form");
	assert!(form.job.is_none() && form.subsystems.iter().any(|x| x == "TSQL"));
	let step = |id: i32, name: &str, next: i32| JobStep {
		id,
		name: name.into(),
		subsystem: "TSQL".into(),
		command: Some(format!("SELECT {id};")),
		on_success_action: next,
		on_fail_action: 2,
		database: Some("master".into()),
		..JobStep::default()
	};
	let job = JobDefinition {
		name: name.clone(),
		enabled: true,
		owner: Some("sa".into()),
		start_step_id: 1,
		on_local_server: true,
		steps: vec![step(1, "one", 3), step(2, "two", 1)],
		schedules: vec![JobSchedule {
			name: "Nightly".into(),
			enabled: true,
			freq_type: 4,
			freq_interval: 1,
			freq_subday_type: 1,
			active_start_date: 20_260_101,
			active_end_date: 99_991_231,
			active_end_time: 235_959,
			..JobSchedule::default()
		}],
		..JobDefinition::default()
	};
	assert_eq!(job.problems(), Vec::<String>::new());
	let create = job_save_script(None, &job).expect("create");
	s.query(create.trim_end_matches("GO\n"), &[], 0).await.expect("create");
	let id: String = s
		.query(
			"SELECT CONVERT(nchar(36), job_id) AS id FROM msdb.dbo.sysjobs WHERE name = @name;",
			&[("name", ssmw_application::ports::SqlParam::Text(name.clone()))],
			1,
		)
		.await
		.expect("id")[0]
		.rows[0][0]
		.as_str()
		.expect("text")
		.to_owned();
	let read = MssqlBrowser
		.job_form(&mut *s, Some(&id), None)
		.await
		.expect("read")
		.job
		.expect("job");
	assert_eq!(read.steps.len(), 2);
	assert_eq!(read.schedules.len(), 1);
	assert!(read.schedules[0].id > 0 && read.version > 0);
	// By its name (the tree knows only names), as the page reads a job it just created.
	let by_name = MssqlBrowser
		.job_form(&mut *s, None, Some(&name))
		.await
		.expect("by name");
	assert_eq!(
		by_name.job.and_then(|j| j.job_id).map(|j| j.to_lowercase()),
		Some(id.to_lowercase())
	);
	assert!(by_name.sysadmin && by_name.job_names.contains(&name));
	let steps = MssqlBrowser.job_steps(&mut *s, &id).await.expect("steps");
	assert_eq!(steps, [(1, "one".to_owned()), (2, "two".to_owned())]);

	let mut changed = read.clone();
	changed.enabled = false;
	changed.steps[1].command = Some("SELECT 22;".into());
	changed.schedules[0].freq_interval = 2;
	let edit = job_save_script(Some(&read), &changed).expect("edit");
	s.query(edit.trim_end_matches("GO\n"), &[], 0).await.expect("edit");
	let again = MssqlBrowser
		.job_form(&mut *s, Some(&id), None)
		.await
		.expect("again")
		.job
		.expect("job");
	assert!(!again.enabled);
	assert_eq!(again.steps[1].command.as_deref(), Some("SELECT 22;"));
	assert_eq!(again.schedules[0].freq_interval, 2);
	assert_eq!(again.schedules[0].id, read.schedules[0].id, "changed in place");
	// A second save from the old read is refused: the job moved on.
	let stale = job_save_script(Some(&read), &changed).expect("stale");
	assert!(s.query(stale.trim_end_matches("GO\n"), &[], 0).await.is_err());
	// A stale save that changes only a schedule is refused too (a schedule's change doesn't bump the job).
	let mut fresh = again.clone();
	fresh.version = MssqlBrowser
		.job_form(&mut *s, Some(&id), None)
		.await
		.expect("fresh")
		.job
		.expect("job")
		.version;
	let mut old_schedule = fresh.clone();
	old_schedule.schedules[0].version -= 1;
	let mut only_schedule = old_schedule.clone();
	only_schedule.schedules[0].freq_interval = 3;
	let refused = job_save_script(Some(&old_schedule), &only_schedule).expect("schedule");
	assert!(s.query(refused.trim_end_matches("GO\n"), &[], 0).await.is_err());
	// Steps: one renamed in place, the last removed, notification off; then all steps gone.
	let mut fewer = fresh.clone();
	fewer.steps.truncate(1);
	fewer.steps[0].name = "first".into();
	fewer.steps[0].on_success_action = 1;
	let edit = job_save_script(Some(&fresh), &fewer).expect("fewer");
	s.query(edit.trim_end_matches("GO\n"), &[], 0).await.expect("fewer");
	let now = MssqlBrowser
		.job_form(&mut *s, Some(&id), None)
		.await
		.expect("now")
		.job
		.expect("job");
	assert_eq!(now.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["first"]);
	let mut none = now.clone();
	none.steps.clear();
	let edit = job_save_script(Some(&now), &none).expect("none");
	s.query(edit.trim_end_matches("GO\n"), &[], 0).await.expect("no steps");
	s.query(
		"EXEC msdb.dbo.sp_delete_job @job_name = @name, @delete_unused_schedule = 1;",
		&[("name", ssmw_application::ports::SqlParam::Text(name))],
		0,
	)
	.await
	.expect("clean up");
	s.close().await;
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "an operator, an alert and a proxy made, changed and dropped"
)]
async fn operators_alerts_and_proxies_round_trip_through_their_pages() {
	use ssmw_application::ports::AgentJobs;
	use ssmw_domain::agent_objects::{
		AlertDefinition, AlertKind, AlertNotification, OperatorDefinition, PerformanceCondition, ProxyDefinition,
		ProxyPrincipal,
	};
	use ssmw_scripting::agent_objects::{
		alert_drop_script, alert_save_script, operator_drop_script, operator_save_script, proxy_drop_script,
		proxy_save_script,
	};
	let _agent = support::turn(support::Turn::Agent).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let run = |text: String| text.trim_end_matches("GO\n").to_owned();
	// SQL Server allows one alert per condition: what an interrupted run left behind would refuse this one (14501).
	s.query(
		"DECLARE @sql nvarchar(max) = N''; \
		 SELECT @sql += N'EXEC msdb.dbo.sp_delete_alert @name = N''' + name + N''';' FROM msdb.dbo.sysalerts \
		 WHERE name LIKE N'ssmw[_]alert[_]%'; \
		 SELECT @sql += N'EXEC msdb.dbo.sp_delete_operator @name = N''' + name + N''';' FROM msdb.dbo.sysoperators \
		 WHERE name LIKE N'ssmw[_]op[_]%'; \
		 EXEC (@sql);",
		&[],
		0,
	)
	.await
	.expect("clean");
	// Operator.
	let op = OperatorDefinition {
		name: format!("ssmw_op_{stamp}"),
		enabled: true,
		email: "dba@example.com".into(),
		pager_days: 62,
		weekday_start: 80_000,
		weekday_end: 180_000,
		saturday_start: 80_000,
		saturday_end: 180_000,
		sunday_start: 80_000,
		sunday_end: 180_000,
		..OperatorDefinition::default()
	};
	s.query(&run(operator_save_script(None, &op)), &[], 0)
		.await
		.expect("operator");
	let form = MssqlBrowser
		.operator_form(&mut *s, Some(&op.name))
		.await
		.expect("operator form");
	assert_eq!(form.operator.as_ref(), Some(&op));
	// Alert telling it, then turned into a performance alert.
	let alert = AlertDefinition {
		name: format!("ssmw_alert_{stamp}"),
		enabled: true,
		kind: AlertKind::Severity,
		severity: 23,
		include_description: 1,
		notifications: vec![AlertNotification {
			operator: op.name.clone(),
			email: true,
			pager: false,
			net_send: false,
		}],
		..AlertDefinition::default()
	};
	s.query(&run(alert_save_script(None, &alert, "SQLServer:")), &[], 0)
		.await
		.expect("alert");
	let form = MssqlBrowser
		.alert_form(&mut *s, Some(&alert.name))
		.await
		.expect("alert form");
	let read = form.alert.expect("alert");
	assert_eq!(
		(read.kind.clone(), read.severity, read.notifications.clone()),
		(AlertKind::Severity, 23, alert.notifications.clone())
	);
	assert!(
		form.counters.iter().any(|(o, _)| o == "General Statistics"),
		"counters listed"
	);
	let mut counter = read.clone();
	counter.kind = AlertKind::Performance;
	counter.condition =
		PerformanceCondition::parse(&format!("General Statistics|User Connections||>|{}", stamp % 1_000_000));
	counter.notifications[0].pager = true;
	s.query(
		&run(alert_save_script(Some(&read), &counter, &form.counter_prefix)),
		&[],
		0,
	)
	.await
	.expect("performance alert");
	let again = MssqlBrowser
		.alert_form(&mut *s, Some(&alert.name))
		.await
		.expect("again")
		.alert
		.expect("alert");
	assert_eq!(again.kind, AlertKind::Performance);
	assert_eq!(again.condition.counter, "User Connections");
	assert!(again.notifications[0].pager);
	let told = MssqlBrowser.operator_form(&mut *s, Some(&op.name)).await.expect("told");
	assert_eq!(told.alerts, [(alert.name.clone(), 3)]);
	// Proxy on a credential.
	let credential = format!("ssmw_proxy_cred_{stamp}");
	s.query(
		&format!("CREATE CREDENTIAL [{credential}] WITH IDENTITY = N'ssmw_identity', SECRET = N'not-a-secret-{stamp}';"),
		&[],
		0,
	)
	.await
	.expect("credential");
	let proxy = ProxyDefinition {
		name: format!("ssmw_proxy_{stamp}"),
		credential: credential.clone(),
		enabled: true,
		subsystems: vec!["CmdExec".into()],
		principals: vec![ProxyPrincipal::MsdbRole("SQLAgentOperatorRole".into())],
		..ProxyDefinition::default()
	};
	// A proxy's credential must be a Windows account: on Linux SQL Server refuses it (14529).
	match s.query(&run(proxy_save_script(None, &proxy)), &[], 0).await {
		Ok(_) => {
			let form = MssqlBrowser
				.proxy_form(&mut *s, Some(&proxy.name))
				.await
				.expect("proxy form");
			let read = form.proxy.expect("proxy");
			assert_eq!(read.credential, credential);
			assert_eq!(
				(read.subsystems, read.principals),
				(proxy.subsystems.clone(), proxy.principals.clone())
			);
			s.query(&run(proxy_drop_script(&proxy.name)), &[], 0)
				.await
				.expect("proxy dropped");
		}
		Err(e) => assert!(format!("{e:?}").contains("14529"), "{e:?}"),
	}
	// A new proxy's pickers read even so.
	let form = MssqlBrowser.proxy_form(&mut *s, None).await.expect("new proxy form");
	assert!(form.credentials.contains(&credential) && form.subsystems.iter().all(|x| x != "TSQL"));
	for drop in [alert_drop_script(&alert.name), operator_drop_script(&op.name)] {
		s.query(&run(drop), &[], 0).await.expect("drop");
	}
	s.query(&format!("DROP CREDENTIAL [{credential}];"), &[], 0)
		.await
		.expect("credential dropped");
	assert!(matches!(
		MssqlBrowser.operator_form(&mut *s, Some(&op.name)).await,
		Err(ssmw_application::Error::NotFound)
	));
	s.close().await;
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "a session made, started, read, changed and dropped"
)]
async fn an_extended_events_session_round_trips_and_its_events_are_read() {
	use ssmw_application::ports::ServerDiagnostics;
	use ssmw_domain::xevents::{XeRead, XeTarget, XeTemplate};
	use ssmw_scripting::xevents::{xe_alter_script, xe_create_script, xe_drop_script};
	// Connections that are thrown out get errors, which would push this test's own out of the ring buffer.
	let _databases = support::turn(support::Turn::ReadsDatabases).await;
	let mut s = session!();
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_nanos();
	let run = |text: String| text.trim_end_matches("GO\n").to_owned();
	// One name, so the test's event files roll over instead of piling up.
	let name = "ssmw_xe_test";
	s.query(
		"IF EXISTS (SELECT 1 FROM sys.server_event_sessions WHERE name = N'ssmw_xe_test') DROP EVENT SESSION \
		 [ssmw_xe_test] ON SERVER;",
		&[],
		0,
	)
	.await
	.expect("clean");
	let mut session = XeTemplate::Errors.session(name);
	session.targets = vec![
		XeTarget::EventFile {
			file: format!("{name}.xel"),
			// Larger than the session's buffers (SQL Server refuses smaller).
			max_file_size_mb: 5,
			max_rollover_files: 2,
		},
		XeTarget::RingBuffer {
			max_memory_kb: 0,
			max_events: 100,
		},
	];
	session.options.max_dispatch_latency_s = 1;
	s.query(&run(xe_create_script(&session, false)), &[], 0)
		.await
		.expect("create");
	let form = MssqlBrowser.xe_session_form(&mut *s, Some(name)).await.expect("form");
	assert!(!form.running);
	assert!(
		form.events.iter().any(|e| e.full_name() == "sqlserver.error_reported"),
		"events listed"
	);
	assert!(
		form.actions.iter().any(|a| a.full_name() == "sqlserver.sql_text"),
		"actions listed"
	);
	assert!(form.names.iter().any(|n| n == name));
	let read = form.session.expect("session");
	assert_eq!(read.events.len(), 1);
	assert_eq!(read.events[0].actions, session.events[0].actions);
	assert!(
		read.events[0].predicate.contains("[severity]>=(11)"),
		"{}",
		read.events[0].predicate
	);
	assert_eq!(read.targets, session.targets);
	assert_eq!(read.options, session.options);
	// Started, an error raised, then read back from both targets.
	MssqlBrowser.xe_state(&mut *s, name, true).await.expect("start");
	let marker = format!("ssmw xe probe {stamp}");
	let raised = s.query(&format!("RAISERROR(N'{marker}', 16, 1);"), &[], 0).await;
	assert!(raised.is_err(), "the error is raised");
	s.query("WAITFOR DELAY '00:00:02';", &[], 0).await.expect("wait");
	let ring = MssqlBrowser
		.xe_read(&mut *s, name, &XeRead::RingBuffer)
		.await
		.expect("ring");
	assert!(ring.running && ring.has_file && ring.has_ring);
	let found = |events: &[ssmw_domain::xevents::XeEventRow]| {
		events
			.iter()
			.any(|e| e.name == "error_reported" && e.fields.iter().any(|(n, v)| n == "message" && v == &marker))
	};
	assert!(found(&ring.events), "ring buffer: {:?}", ring.events);
	let mut after = ssmw_domain::xevents::XeCursor::default();
	let mut events = Vec::new();
	loop {
		let batch = MssqlBrowser
			.xe_read(&mut *s, name, &XeRead::EventFile { after: after.clone() })
			.await
			.expect("file");
		events.extend(batch.events);
		after = batch.after;
		if !batch.more {
			break;
		}
	}
	assert!(found(&events), "event file: {} events", events.len());
	let again = MssqlBrowser
		.xe_read(&mut *s, name, &XeRead::EventFile { after: after.clone() })
		.await
		.expect("again");
	assert!(!found(&again.events), "nothing read twice");
	// The file the read was in is gone (rolled over): it starts again from the oldest one.
	let gone = ssmw_domain::xevents::XeCursor {
		buffer: Some(("/var/opt/mssql/log/ssmw_gone_0_1.xel".into(), 1024)),
		skip: 0,
	};
	let mut batch = MssqlBrowser
		.xe_read(&mut *s, name, &XeRead::EventFile { after: gone })
		.await
		.expect("restarted");
	assert!(batch.restarted, "it says that it starts again");
	// Files of earlier runs are still there: this run's error can be some pages on.
	while !found(&batch.events) && batch.more {
		let after = batch.after;
		batch = MssqlBrowser
			.xe_read(&mut *s, name, &XeRead::EventFile { after })
			.await
			.expect("the next page");
	}
	assert!(found(&batch.events), "read again from the start");
	// Changed while running: an action out, the ring buffer out, more memory (stops and starts it).
	let mut changed = read.clone();
	changed.events[0].actions.retain(|a| a != "sqlserver.username");
	changed.targets.retain(|t| matches!(t, XeTarget::EventFile { .. }));
	changed.options.max_memory_kb = 8192;
	s.query(&run(xe_alter_script(&read, &changed, true)), &[], 0)
		.await
		.expect("alter");
	let form = MssqlBrowser
		.xe_session_form(&mut *s, Some(name))
		.await
		.expect("form again");
	assert!(form.running, "started again");
	let now = form.session.expect("session");
	assert_eq!(now.events[0].actions, changed.events[0].actions);
	assert_eq!(now.targets, changed.targets);
	assert_eq!(now.options.max_memory_kb, 8192);
	// A change SQL Server refuses (a filter on a field the event hasn't) puts back what it dropped, still running.
	let mut refused = now.clone();
	refused.events[0].predicate = "[no_such_field]=(1)".into();
	refused.options.max_memory_kb = 4096;
	assert!(
		s.query(&run(xe_alter_script(&now, &refused, true)), &[], 0)
			.await
			.is_err(),
		"refused"
	);
	let form = MssqlBrowser
		.xe_session_form(&mut *s, Some(name))
		.await
		.expect("form after the refusal");
	assert!(form.running, "running again");
	assert_eq!(form.session.expect("session").events, now.events, "the event is back");
	MssqlBrowser.xe_state(&mut *s, name, false).await.expect("stop");
	s.query(&run(xe_drop_script(name)), &[], 0).await.expect("drop");
	assert!(matches!(
		MssqlBrowser.xe_session_form(&mut *s, Some(name)).await,
		Err(ssmw_application::Error::NotFound)
	));
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "Database Mail turned on, an account and a profile made, changed, used and dropped"
)]
async fn database_mail_accounts_profiles_and_parameters_round_trip() {
	use ssmw_application::ports::ServerManagement;
	use ssmw_domain::Secret;
	use ssmw_domain::mail::{MailAccount, MailAccountChange, MailAuth, MailProfile};
	use ssmw_scripting::mail as m;
	let _agent = support::turn(support::Turn::Agent).await;
	let _configuration = support::turn(support::Turn::Configuration).await;
	let mut s = session!();
	let run = |text: String| text.trim_end_matches("GO\n").to_owned();
	let clean = "IF EXISTS (SELECT 1 FROM msdb.dbo.sysmail_profile WHERE name = N'ssmw_mail_test') EXEC \
	             msdb.dbo.sysmail_delete_profile_sp @profile_name = N'ssmw_mail_test'; DECLARE @n sysname; WHILE 1 = 1 \
	             BEGIN SET @n = (SELECT TOP (1) name FROM msdb.dbo.sysmail_account WHERE name LIKE \
	             N'ssmw[_]mail[_]test%'); IF @n IS NULL BREAK; EXEC msdb.dbo.sysmail_delete_account_sp @account_name = \
	             @n; END;";
	s.query(clean, &[], 0).await.expect("clean");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form");
	assert!(form.available && form.can_change);
	let was_enabled = form.enabled;
	if !was_enabled {
		s.query(&run(m::mail_enable_script()), &[], 0).await.expect("enable");
	}
	let account = MailAccount {
		name: "ssmw_mail_test".into(),
		email: "sql@example.com".into(),
		display_name: "SQL Server".into(),
		server: "smtp.example.com".into(),
		port: 587,
		ssl: true,
		auth: MailAuth::Basic { user: "mailer".into() },
		..MailAccount::new()
	};
	let mut change = MailAccountChange {
		original: None,
		account: account.clone(),
		password: Some(Secret("it's secret".into())),
	};
	MssqlBrowser
		.save_mail_account(&mut *s, &change, None)
		.await
		.expect("add account");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form after add");
	assert!(form.enabled);
	let read = form
		.accounts
		.iter()
		.find(|a| a.name == "ssmw_mail_test")
		.expect("account")
		.clone();
	assert_eq!(
		MailAccount {
			id: read.id,
			..account.clone()
		},
		read
	);
	// Renamed, another port, the password kept.
	change.original = Some(read.name.clone());
	change.account = MailAccount {
		name: "ssmw_mail_test2".into(),
		port: 25,
		reply_to: "dba@example.com".into(),
		..read.clone()
	};
	change.password = None;
	MssqlBrowser
		.save_mail_account(&mut *s, &change, Some(&read))
		.await
		.expect("change account");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form after change");
	let now = form
		.accounts
		.iter()
		.find(|a| a.id == read.id)
		.expect("account again")
		.clone();
	assert_eq!(now.name, "ssmw_mail_test2");
	assert_eq!((now.port, now.reply_to.as_str()), (25, "dba@example.com"));
	assert_eq!(now.auth, MailAuth::Basic { user: "mailer".into() });
	// Changed since it was read: refused.
	assert!(
		MssqlBrowser
			.save_mail_account(&mut *s, &change, Some(&read))
			.await
			.is_err()
	);
	// A new user needs a password.
	let mut other = change.clone();
	other.original = Some(now.name.clone());
	other.account.auth = MailAuth::Basic { user: "someone".into() };
	assert!(
		MssqlBrowser
			.save_mail_account(&mut *s, &other, Some(&now))
			.await
			.is_err()
	);
	// No sign-in any more.
	other.account.auth = MailAuth::Anonymous;
	MssqlBrowser
		.save_mail_account(&mut *s, &other, Some(&now))
		.await
		.expect("anonymous");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form anonymous");
	let now = form.accounts.iter().find(|a| a.id == read.id).expect("account").clone();
	assert_eq!(now.auth, MailAuth::Anonymous);

	// A public default profile using it, then not public.
	let profile = MailProfile {
		name: "ssmw_mail_test".into(),
		description: "test".into(),
		accounts: vec![now.name.clone()],
		public: true,
		default: false,
		..MailProfile::default()
	};
	s.query(&run(m::mail_profile_script(None, &profile)), &[], 0)
		.await
		.expect("add profile");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form with profile");
	let p = form
		.profiles
		.iter()
		.find(|p| p.name == "ssmw_mail_test")
		.expect("profile")
		.clone();
	assert_eq!((p.accounts.clone(), p.public), (vec![now.name.clone()], true));
	// Numbered 10, 20 by someone's script: one more still goes last.
	s.query(
		"EXEC msdb.dbo.sysmail_add_account_sp @account_name = N'ssmw_mail_test3', @email_address = N'a@example.com', \
		 @mailserver_name = N'localhost'; EXEC msdb.dbo.sysmail_add_account_sp @account_name = N'ssmw_mail_test4', \
		 @email_address = N'a@example.com', @mailserver_name = N'localhost'; EXEC \
		 msdb.dbo.sysmail_update_profileaccount_sp @profile_name = N'ssmw_mail_test', @account_name = \
		 N'ssmw_mail_test2', @sequence_number = 10; EXEC msdb.dbo.sysmail_add_profileaccount_sp @profile_name = \
		 N'ssmw_mail_test', @account_name = N'ssmw_mail_test3', @sequence_number = 20;",
		&[],
		0,
	)
	.await
	.expect("numbered 10, 20");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form numbered");
	let p = form.profiles.iter().find(|x| x.id == p.id).expect("profile").clone();
	let mut longer = p.clone();
	longer.accounts.push("ssmw_mail_test4".into());
	s.query(&run(m::mail_profile_script(Some(&p), &longer)), &[], 0)
		.await
		.expect("one more");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form with three");
	let p = form.profiles.iter().find(|x| x.id == p.id).expect("profile").clone();
	assert_eq!(p.accounts, ["ssmw_mail_test2", "ssmw_mail_test3", "ssmw_mail_test4"]);
	let private = MailProfile {
		public: false,
		accounts: Vec::new(),
		description: "changed".into(),
		..p.clone()
	};
	s.query(&run(m::mail_profile_script(Some(&p), &private)), &[], 0)
		.await
		.expect("change profile");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form private");
	let p2 = form.profiles.iter().find(|x| x.id == p.id).expect("profile").clone();
	assert_eq!(
		(p2.public, p2.accounts.len(), p2.description.as_str()),
		(false, 0, "changed")
	);
	// A parameter changed and back.
	let before = form.parameters.clone();
	let mut after = before.clone();
	let retry = after
		.iter_mut()
		.find(|p| p.name == "AccountRetryAttempts")
		.expect("retry parameter");
	retry.value = "4".into();
	s.query(&run(m::mail_parameters_script(&before, &after)), &[], 0)
		.await
		.expect("parameters");
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form parameters");
	assert!(
		form
			.parameters
			.iter()
			.any(|p| p.name == "AccountRetryAttempts" && p.value == "4")
	);
	s.query(&run(m::mail_parameters_script(&form.parameters, &before)), &[], 0)
		.await
		.expect("parameters back");

	s.query(&run(m::mail_drop_profile_script("ssmw_mail_test")), &[], 0)
		.await
		.expect("drop profile");
	for name in ["ssmw_mail_test2", "ssmw_mail_test3", "ssmw_mail_test4"] {
		s.query(&run(m::mail_drop_account_script(name)), &[], 0)
			.await
			.expect("drop account");
	}
	if !was_enabled {
		s.query(
			"EXEC sys.sp_configure N'show advanced options', 1; RECONFIGURE; EXEC sys.sp_configure N'Database Mail \
			 XPs', 0; RECONFIGURE; EXEC sys.sp_configure N'show advanced options', 0; RECONFIGURE;",
			&[],
			0,
		)
		.await
		.expect("off again");
	}
	let form = MssqlBrowser.mail_form(&mut *s).await.expect("form at the end");
	assert!(!form.accounts.iter().any(|a| a.id == read.id));
	assert_eq!(form.enabled, was_enabled);
	s.close().await;
}

#[tokio::test]
#[allow(
	clippy::too_many_lines,
	reason = "pools and a group made, changed, swapped, moved and dropped"
)]
async fn resource_governor_pools_and_groups_are_made_changed_and_dropped() {
	use ssmw_application::ports::ServerManagement;
	use ssmw_domain::governor::{ResourcePool, WorkloadGroup};
	use ssmw_scripting::governor::governor_script;
	let mut s = session!();
	// Its last batch only puts XACT_ABORT back.
	let run = |text: String| text.replace("GO\nSET XACT_ABORT OFF;\nGO\n", "SET XACT_ABORT OFF;\n");
	s.query(
		"IF EXISTS (SELECT 1 FROM sys.resource_governor_workload_groups WHERE name = N'ssmw_rg_group') DROP \
		 WORKLOAD GROUP [ssmw_rg_group]; IF EXISTS (SELECT 1 FROM sys.resource_governor_resource_pools WHERE name \
		 = N'ssmw_rg_pool') DROP RESOURCE POOL [ssmw_rg_pool]; IF EXISTS (SELECT 1 FROM \
		 sys.resource_governor_resource_pools WHERE name = N'ssmw_rg_pool2') DROP RESOURCE POOL [ssmw_rg_pool2];",
		&[],
		0,
	)
	.await
	.expect("clean");
	let form = MssqlBrowser.governor_form(&mut *s).await.expect("form");
	assert!(form.can_change);
	assert!(form.settings.pools.iter().any(|p| p.name == "default"));
	assert!(
		form
			.settings
			.groups
			.iter()
			.any(|g| g.name == "default" && g.importance == "MEDIUM")
	);
	let before = form.settings.clone();
	let mut after = before.clone();
	let mut pool = ResourcePool::new("ssmw_rg_pool");
	pool.max_cpu = 30;
	pool.min_memory = 5;
	after.pools.push(pool);
	let mut group = WorkloadGroup::new("ssmw_rg_group", "ssmw_rg_pool");
	group.importance = "LOW".into();
	group.max_dop = 2;
	after.groups.push(group);
	assert_eq!(after.problems(None), Vec::<String>::new());
	s.query(&run(governor_script(&before, &after, false)), &[], 0)
		.await
		.expect("create");
	let form = MssqlBrowser.governor_form(&mut *s).await.expect("form after create");
	let read = form.settings.clone();
	let p = read.pools.iter().find(|p| p.name == "ssmw_rg_pool").expect("pool");
	assert_eq!((p.max_cpu, p.min_memory), (30, 5));
	let g = read.groups.iter().find(|g| g.name == "ssmw_rg_group").expect("group");
	assert_eq!(
		(g.pool.as_str(), g.importance.as_str(), g.max_dop),
		("ssmw_rg_pool", "LOW", 2)
	);
	// Two pools swap their minimums, the growing one first; then one of them is replaced: never over 100% on the way.
	let mut two = read.clone();
	two
		.pools
		.iter_mut()
		.find(|p| p.name == "ssmw_rg_pool")
		.expect("pool")
		.min_memory = 40;
	let mut second = ResourcePool::new("ssmw_rg_pool2");
	second.min_memory = 60;
	two.pools.push(second);
	s.query(&run(governor_script(&read, &two, false)), &[], 0)
		.await
		.expect("two pools");
	let two = MssqlBrowser
		.governor_form(&mut *s)
		.await
		.expect("form with two")
		.settings;
	let mut swapped = two.clone();
	for p in &mut swapped.pools {
		match p.name.as_str() {
			"ssmw_rg_pool" => p.min_memory = 60,
			"ssmw_rg_pool2" => p.min_memory = 40,
			_ => {}
		}
	}
	s.query(&run(governor_script(&two, &swapped, false)), &[], 0)
		.await
		.expect("swap");
	let two = MssqlBrowser
		.governor_form(&mut *s)
		.await
		.expect("form swapped")
		.settings;
	let mut one = two.clone();
	one.pools.retain(|p| p.name != "ssmw_rg_pool2");
	for p in &mut one.pools {
		if p.name == "ssmw_rg_pool" {
			p.min_memory = 100;
		}
	}
	s.query(&run(governor_script(&two, &one, false)), &[], 0)
		.await
		.expect("replace");
	let read = MssqlBrowser
		.governor_form(&mut *s)
		.await
		.expect("form with one")
		.settings;
	assert!(
		read
			.pools
			.iter()
			.any(|p| p.name == "ssmw_rg_pool" && p.min_memory == 100)
	);
	assert!(!read.pools.iter().any(|p| p.name == "ssmw_rg_pool2"));
	// The group moves to the default pool and the pool goes.
	let mut moved = read.clone();
	moved.pools.retain(|p| p.name != "ssmw_rg_pool");
	for g in &mut moved.groups {
		if g.name == "ssmw_rg_group" {
			g.pool = "default".into();
			g.max_requests = 10;
		}
	}
	s.query(&run(governor_script(&read, &moved, false)), &[], 0)
		.await
		.expect("move and drop");
	let form = MssqlBrowser.governor_form(&mut *s).await.expect("form after move");
	assert!(!form.settings.pools.iter().any(|p| p.name == "ssmw_rg_pool"));
	let g = form
		.settings
		.groups
		.iter()
		.find(|g| g.name == "ssmw_rg_group")
		.expect("group");
	assert_eq!((g.pool.as_str(), g.max_requests), ("default", 10));
	let mut gone = form.settings.clone();
	gone.groups.retain(|g| g.name != "ssmw_rg_group");
	s.query(&run(governor_script(&form.settings, &gone, false)), &[], 0)
		.await
		.expect("drop group");
	let form = MssqlBrowser.governor_form(&mut *s).await.expect("form at the end");
	assert_eq!(form.settings.enabled, before.enabled, "left as it was");
	assert!(!form.settings.groups.iter().any(|g| g.name == "ssmw_rg_group"));
	s.close().await;
	// Without the permission it says so, instead of looking switched off.
	let mut reader = connect("ssmw_reader", "Ssmw-Reader-Passw0rd!").await.expect("connect");
	let refused = MssqlBrowser
		.governor_form(&mut *reader)
		.await
		.expect_err("no permission");
	assert!(refused.to_string().contains("VIEW ANY DEFINITION"), "{refused}");
	reader.close().await;
}
