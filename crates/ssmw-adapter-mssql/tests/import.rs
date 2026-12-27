//! Import Data: the scripts of `ssmw_scripting::import` against a real server.

use async_trait::async_trait;
use ssmw_application::ports::{ConnectRequest, QuerySink, SqlCredential, SqlSession, SqlSessionFactory};
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::ConnectionOptions;
use ssmw_domain::query::{Cell, QueryEvent};
use ssmw_scripting::import::{Import, Target};
use tokio_util::sync::CancellationToken;

use ssmw_adapter_mssql::MssqlFactory;

#[derive(Default)]
struct Events {
	errors: Vec<String>,
	cells: Vec<String>,
}

#[async_trait]
impl QuerySink for Events {
	async fn send(&mut self, event: QueryEvent) -> bool {
		match event {
			QueryEvent::Message(m) if m.class > 10 => self.errors.push(m.text),
			QueryEvent::Rows(batch) => {
				for r in 0..batch.len() {
					self.cells.push(match batch.cell(r, 0) {
						Cell::Text(_, t) => t.to_owned(),
						Cell::Int(n) => n.to_string(),
						other => format!("{other:?}"),
					});
				}
			}
			_ => {}
		}
		true
	}
}

async fn run(s: &mut Box<dyn SqlSession>, sql: &str) -> Events {
	let mut sink = Events::default();
	s.execute(sql, 1000, &CancellationToken::new(), &mut sink)
		.await
		.expect("execute");
	sink
}

async fn ok(s: &mut Box<dyn SqlSession>, sql: &str) -> Vec<String> {
	let events = run(s, sql).await;
	assert_eq!(events.errors, [] as [String; 0], "{sql}");
	events.cells
}

fn some(values: &[&str]) -> Vec<Option<String>> {
	values
		.iter()
		.map(|v| (!v.is_empty()).then(|| (*v).to_owned()))
		.collect()
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one import from its beginning to its end")]
async fn rows_are_converted_apart_and_go_in_together() {
	let (Ok(server), Ok(password)) = (
		std::env::var("SSMW_TEST_SQL_SERVER"),
		std::env::var("MSSQL_SA_PASSWORD"),
	) else {
		eprintln!("skipped: SSMW_TEST_SQL_SERVER / MSSQL_SA_PASSWORD not set");
		return;
	};
	let mut s = MssqlFactory::default()
		.open(ConnectRequest {
			address: ServerAddress::parse(&server).expect("address"),
			options: ConnectionOptions {
				trust_server_certificate: true,
				..ConnectionOptions::default()
			},
			credential: SqlCredential::SqlServer {
				user: "sa".into(),
				password,
			},
			database: None,
		})
		.await
		.expect("connect");
	s.prepare_query_window().await.expect("prepare");
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let db = format!("SsmwImport{stamp}");
	ok(&mut s, &format!("CREATE DATABASE [{db}];")).await;
	ok(&mut s, &format!("USE [{db}];")).await;
	ok(&mut s, "CREATE TYPE [dbo].[Day] FROM date NOT NULL;").await;
	ok(
		&mut s,
		"CREATE XML SCHEMA COLLECTION [dbo].[Notes] AS N'<schema xmlns=\"http://www.w3.org/2001/XMLSchema\"><element name=\"n\" type=\"string\"/></schema>';",
	)
	.await;
	ok(
		&mut s,
		"CREATE TABLE [dbo].[All kinds] ([Id] int IDENTITY PRIMARY KEY, [Day] [dbo].[Day], [At] datetime NOT NULL, [Total] money NULL, \
		 [Rate] float NULL, [Yes] bit NULL, [Bytes] varbinary(4) NULL, [Node] hierarchyid NULL, [Place] geography NULL, [Any] sql_variant \
		 NULL, [Key] uniqueidentifier NULL, [Note] xml([dbo].[Notes]) NULL, [Name] nvarchar(5) COLLATE Arabic_CI_AS NULL);",
	)
	.await;
	let names = [
		("Id", "int"),
		("Day", "Day"),
		("At", "datetime"),
		("Total", "money"),
		("Rate", "float"),
		("Yes", "bit"),
		("Bytes", "varbinary"),
		("Node", "hierarchyid"),
		("Place", "geography"),
		("Any", "sql_variant"),
		("Key", "uniqueidentifier"),
		("Note", "xml"),
		("Name", "nvarchar"),
	];
	let mut import = Import {
		schema: "dbo".into(),
		table: "All kinds".into(),
		create: false,
		replace: true,
		columns: names
			.iter()
			.map(|(name, type_name)| Target {
				name: (*name).into(),
				type_name: (*type_name).into(),
				new_type: None,
				nullable: true,
				identity: *name == "Id",
			})
			.collect(),
		json: true,
	};
	let level = ok(&mut s, Import::LEVEL).await;
	assert!(level[0].parse::<u32>().expect("a number") >= 130, "{level:?}");
	let full = |id: &str| {
		some(&[
			id,
			"2026-01-31",
			"2026-01-31T13:45:00.123",
			"-1234.5",
			"1E-7",
			"1",
			"0x00FF",
			"/1/2/",
			"POINT (44.01 36.19)",
			"any'\\\r\nthing",
			"D9B0F6C1-7C2B-4B0B-9E8C-000000000001",
			"<n>گۆڤار</n>",
			"گۆڤار",
		])
	};
	for json in [true, false] {
		import.json = json;
		ok(&mut s, &import.begin().expect("names")).await;
		let rows = [(2, full("7")), (3, some(&["8", "2024-02-29", "2024-02-29T00:00:00"]))];
		ok(&mut s, &import.batch(&rows).expect("names")).await;
		// A value that doesn't fit: none of its batch is in, and the connection goes on.
		let mut wrong = full("9");
		wrong[12] = Some("too long".into());
		let refused = run(&mut s, &import.batch(&[(4, full("10")), (5, wrong)]).expect("names")).await;
		assert_eq!(refused.errors.len(), 1, "{:?}", refused.errors);
		ok(&mut s, &import.batch(&[(4, full("10"))]).expect("names")).await;
		assert_eq!(ok(&mut s, &import.finish().expect("names")).await, ["3"]);
		// The second time round the rows of the first are replaced.
		assert_eq!(
			ok(&mut s, "SELECT CONCAT([Id], N' ', [Name], N' ', [Rate], N' ', LEN(CAST([Any] AS nvarchar(100)))) FROM [dbo].[All kinds] ORDER BY [Id];").await,
			["7 گۆڤار 1e-007 12", "8   ", "10 گۆڤار 1e-007 12"]
		);
	}

	// A key that is there twice: nothing changes, not even the rows that were to go.
	ok(&mut s, &import.begin().expect("names")).await;
	ok(&mut s, &import.batch(&[(2, full("1")), (3, full("1"))]).expect("names")).await;
	let failed = run(&mut s, &import.finish().expect("names")).await;
	assert_eq!(failed.errors.len(), 1, "{:?}", failed.errors);
	assert_eq!(ok(&mut s, "SELECT COUNT(*) FROM [dbo].[All kinds];").await, ["3"]);

	let new = Import {
		table: "New".into(),
		create: true,
		replace: false,
		columns: vec![
			Target {
				name: "N]o".into(),
				type_name: "int".into(),
				new_type: Some("int".into()),
				nullable: false,
				identity: false,
			},
			Target {
				name: "At".into(),
				type_name: "datetimeoffset".into(),
				new_type: Some("datetimeoffset(3)".into()),
				nullable: true,
				identity: false,
			},
		],
		json: true,
		..import
	};
	ok(&mut s, &new.begin().expect("names")).await;
	ok(
		&mut s,
		&new
			.batch(&[(1, some(&["1", "2026-01-31T13:45:00.5+03:00"])), (2, some(&["2"]))])
			.expect("names"),
	)
	.await;
	assert_eq!(ok(&mut s, &new.finish().expect("names")).await, ["2"]);
	assert_eq!(
		ok(
			&mut s,
			"SELECT COUNT(*) FROM [dbo].[New] WHERE [N]]o] = 1 AND [At] > '2026';"
		)
		.await,
		["1"]
	);
	ok(&mut s, "USE [master];").await;
	ok(&mut s, &format!("DROP DATABASE [{db}];")).await;
	s.close().await;
}
