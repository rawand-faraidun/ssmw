//! Generate Scripts against a real SQL Server (skipped unless `SSMW_TEST_SQL_SERVER` and `MSSQL_SA_PASSWORD` are set):
//! a database with a bit of everything is scripted, made again from the script, and compared.

use std::collections::BTreeSet;

use async_trait::async_trait;
use ssmw_adapter_mssql::{MssqlBrowser, MssqlFactory};
use ssmw_application::ports::{ConnectRequest, ObjectBrowser, QuerySink, SqlCredential, SqlSession, SqlSessionFactory};
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::ConnectionOptions;
use ssmw_domain::metadata::{ScriptAction, TableDefinition};
use ssmw_domain::outline::{Outline, Part, PartKind};
use ssmw_domain::query::{QueryEvent, RowBatch};
use ssmw_scripting::rows::{Inserts, select_rows};
use ssmw_scripting::whole::{Choices, Fetched, Rows, Whole};
use tokio_util::sync::CancellationToken;

const SOURCE: &str = "CREATE DATABASE [$db];
GO
USE [$db];
GO
CREATE USER [ann] WITHOUT LOGIN;
GO
CREATE SCHEMA [sales] AUTHORIZATION [ann];
GO
CREATE ROLE [readers];
ALTER ROLE [readers] ADD MEMBER [ann];
CREATE PARTITION FUNCTION [by year] (date) AS RANGE RIGHT FOR VALUES ('2025-01-01', '2026-01-01');
CREATE PARTITION SCHEME [years] AS PARTITION [by year] ALL TO ([PRIMARY]);
CREATE XML SCHEMA COLLECTION [sales].[Notes] AS N'<schema xmlns=\"http://www.w3.org/2001/XMLSchema\"><element name=\"note\" type=\"string\"/></schema>';
CREATE TYPE [dbo].[Email] FROM nvarchar(320) NULL;
CREATE SEQUENCE [sales].[Number] AS int START WITH 100 INCREMENT BY 5;
GO
CREATE FUNCTION [dbo].[Half] (@n int) RETURNS int WITH SCHEMABINDING AS BEGIN RETURN @n / 2 END;
GO
CREATE TABLE [sales].[Order] (
	[Id] int IDENTITY(1, 1) NOT NULL CONSTRAINT [PK_Order] PRIMARY KEY NONCLUSTERED,
	[Number] int NOT NULL CONSTRAINT [DF_Number] DEFAULT (NEXT VALUE FOR [sales].[Number]),
	[Day] date NOT NULL,
	[At] datetime NULL,
	[Zone] datetimeoffset(3) NULL,
	[Total] money NULL,
	[Rate] float NULL,
	[Half] AS ([dbo].[Half]([Number])),
	[Mail] [dbo].[Email] NULL,
	[Bytes] varbinary(20) NULL,
	[Node] hierarchyid NULL,
	[Place] geography NULL,
	[Any] sql_variant NULL,
	[Key] uniqueidentifier NULL,
	[Note] xml([sales].[Notes]) NULL,
	[Ver] rowversion
) ON [PRIMARY];
CREATE CLUSTERED INDEX [CX_Day] ON [sales].[Order] ([Day]) ON [years]([Day]);
CREATE INDEX [IX_Total] ON [sales].[Order] ([Total] DESC) INCLUDE ([Mail]) WHERE ([Total] IS NOT NULL) ON [PRIMARY];
CREATE TABLE [dbo].[Aline] ([Order] int NOT NULL, [No] int NOT NULL, [Text] nvarchar(max) NULL,
	CONSTRAINT [PK_Line] PRIMARY KEY ([Order], [No]),
	CONSTRAINT [FK_Line_Order] FOREIGN KEY ([Order]) REFERENCES [sales].[Order] ([Id]) ON DELETE CASCADE);
CREATE TABLE [dbo].[Price] ([Id] int NOT NULL PRIMARY KEY, [Value] decimal(38, 10) NOT NULL,
	[From] datetime2(7) GENERATED ALWAYS AS ROW START NOT NULL, [To] datetime2(7) GENERATED ALWAYS AS ROW END NOT NULL,
	PERIOD FOR SYSTEM_TIME ([From], [To])) WITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = [dbo].[PriceHistory]));
CREATE SYNONYM [dbo].[Orders] FOR [sales].[Order];
EXEC sys.sp_addextendedproperty N'MS_Description', N'What''s sold', N'SCHEMA', N'sales', N'TABLE', N'Order';
GO
CREATE VIEW [dbo].[b_base] AS SELECT [Id], [Total] FROM [sales].[Order];
GO
CREATE VIEW [dbo].[a_top] AS SELECT [Id] FROM [dbo].[b_base] WHERE [Total] > 1;
GO
CREATE PROCEDURE [dbo].[Tidy] AS EXEC [dbo].[Again];
GO
CREATE PROCEDURE [dbo].[Again] AS IF 1 = 0 EXEC [dbo].[Tidy];
GO
CREATE TRIGGER [sales].[Watch] ON [sales].[Order] AFTER INSERT AS SET NOCOUNT ON; UPDATE [dbo].[Aline] SET [Text] = N'fired';
GO
DISABLE TRIGGER [sales].[Watch] ON [sales].[Order];
GO
CREATE TRIGGER [Ddl] ON DATABASE FOR DROP_VIEW AS RETURN;
GO
GRANT SELECT ON [sales].[Order] TO [readers];
DENY SELECT ON [sales].[Order] ([Total]) TO [readers];
GRANT EXECUTE ON SCHEMA::[sales] TO [readers] WITH GRANT OPTION;
GRANT VIEW DATABASE STATE TO [ann];
INSERT [sales].[Order] ([Day], [At], [Zone], [Total], [Rate], [Mail], [Bytes], [Node], [Place], [Any], [Key], [Note]) VALUES
	('2026-01-31', '2026-01-31T13:45:10.007', '2026-01-31T13:45:00.123+03:00', 922337203685477.5807, 0.1, N'ana@x', 0x00FF,
		'/1/2/', geography::Point(36.19, 44.01, 4326), CAST(5 AS int), 'D9B0F6C1-7C2B-4B0B-9E8C-000000000001', N'<note>گۆڤار</note>');
INSERT [sales].[Order] ([Day], [At], [Zone], [Total], [Rate], [Mail], [Bytes], [Node], [Place], [Any], [Key], [Note]) VALUES
	('2024-02-29', NULL, NULL, -1.5, 1e300, N'O''Brien\\' + NCHAR(10) + N'!', 0x, NULL, NULL, N'text', NULL, NULL);
INSERT [dbo].[Aline] VALUES (1, 1, N'first
second'), (2, 1, NULL);
INSERT [dbo].[Price] ([Id], [Value]) VALUES (1, 1234567890123456789012345678.0123456789), (2, 0.0000000001);
";

#[derive(Default)]
struct Events(Vec<QueryEvent>);

#[async_trait]
impl QuerySink for Events {
	async fn send(&mut self, event: QueryEvent) -> bool {
		self.0.push(event);
		true
	}
}

async fn connect() -> Option<Box<dyn SqlSession>> {
	let (Ok(server), Ok(password)) = (
		std::env::var("SSMW_TEST_SQL_SERVER"),
		std::env::var("MSSQL_SA_PASSWORD"),
	) else {
		eprintln!("skipped: SSMW_TEST_SQL_SERVER / MSSQL_SA_PASSWORD not set");
		return None;
	};
	let mut session = MssqlFactory::default()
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
	session.prepare_query_window().await.expect("prepare");
	Some(session)
}

async fn run(s: &mut Box<dyn SqlSession>, script: &str) -> Vec<RowBatch> {
	let batches = ssmw_tsql::split_batches(script, &ssmw_tsql::SplitOptions::default()).expect("split");
	let mut rows = Vec::new();
	for batch in batches {
		let mut sink = Events::default();
		let outcome = s
			.execute(&batch.text, 100_000, &CancellationToken::new(), &mut sink)
			.await
			.expect("execute");
		let mut messages = Vec::new();
		for event in sink.0 {
			match event {
				QueryEvent::Message(m) => messages.push(m.text),
				QueryEvent::Rows(batch) => rows.push(batch),
				_ => {}
			}
		}
		assert_eq!(outcome.errors, 0, "{}\n{messages:?}", batch.text);
	}
	rows
}

/// What the page does for every part.
async fn fetch(s: &mut Box<dyn SqlSession>, database: &str, part: &Part) -> Fetched {
	let Some(node) = part.reference(database) else {
		return Fetched::Known;
	};
	if part.kind == PartKind::Table {
		let table = MssqlBrowser.table_definition(&mut **s, &node).await.expect("table");
		return Fetched::Table(Box::new(table.expect("one")));
	}
	if part.kind.is_module() {
		let module = MssqlBrowser.definition(&mut **s, &node).await.expect("module");
		return Fetched::Module(module.expect("one"));
	}
	let facts = MssqlBrowser.script_facts(&mut **s, &node).await.expect("facts");
	Fetched::Script(
		ssmw_scripting::object::script_object(&facts.expect("some"), ScriptAction::Create, Some(database)).expect("script"),
	)
}

async fn script(s: &mut Box<dyn SqlSession>, from: &str, to: &str, choices: &Choices) -> (Outline, String) {
	let mut outline = MssqlBrowser.outline(&mut **s, from).await.expect("outline");
	let all: BTreeSet<usize> = (0..outline.parts.len()).collect();
	// The script says where it runs.
	to.clone_into(&mut outline.database);
	let mut whole = Whole::new(outline.clone(), &all, choices.clone());
	for index in whole.order().to_vec() {
		let part = whole.part(index).expect("part").clone();
		let fetched = fetch(s, from, &part).await;
		whole.add(index, fetched);
	}
	assert_eq!(whole.left_out(), []);
	let mut out = whole.head();
	for table in whole.tables() {
		rows_of(s, from, &table, choices.if_missing, &mut out).await;
	}
	out.push_str(&whole.tail());
	(outline, out)
}

async fn rows_of(s: &mut Box<dyn SqlSession>, from: &str, table: &TableDefinition, missing: bool, out: &mut String) {
	let select = format!("USE [{from}];\nGO\n{}", select_rows(table).expect("names"));
	let mut inserts = Inserts::new(table, missing).expect("names");
	for batch in run(s, &select).await {
		inserts.add(&batch, out);
	}
	inserts.end(out);
}

fn shape(outline: &Outline) -> Vec<String> {
	let mut all: Vec<String> = outline
		.parts
		.iter()
		.map(|p| format!("{:?} {} {:?} {:?} {:?}", p.kind, p.label(), p.parent, p.rows, p.text))
		.chain(outline.granted.iter().map(|g| format!("{g:?}")))
		.chain(outline.members.iter().map(|m| format!("{m:?}")))
		.collect();
	all.sort();
	all
}

#[tokio::test]
async fn a_whole_database_is_scripted_and_made_again() {
	let Some(mut s) = connect().await else { return };
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let (from, to) = (format!("SsmwWhole{stamp}"), format!("SsmwAgain{stamp}"));
	run(&mut s, &SOURCE.replace("$db", &from)).await;

	let choices = Choices {
		rows: Rows::With,
		storage: true,
		..Choices::default()
	};
	let (was, text) = script(&mut s, &from, &to, &choices).await;
	run(&mut s, &format!("CREATE DATABASE [{to}];\nGO\n{text}")).await;
	let (is, again) = script(&mut s, &to, &to, &choices).await;
	assert_eq!(shape(&was), shape(&is));
	assert_eq!(text, again, "the second database gives the same script");

	// Over the same database: only what is missing, then everything new.
	run(
		&mut s,
		&format!("USE [{to}];\nGO\nDROP TABLE [dbo].[Aline];\nGO\nDROP VIEW [dbo].[a_top];"),
	)
	.await;
	let missing = Choices {
		if_missing: true,
		..choices.clone()
	};
	let (_, text) = script(&mut s, &from, &to, &missing).await;
	run(&mut s, &text).await;
	let (_, now) = script(&mut s, &to, &to, &choices).await;
	assert_eq!(now, again);
	let anew = Choices {
		drop_first: true,
		..choices.clone()
	};
	let (_, text) = script(&mut s, &from, &to, &anew).await;
	run(&mut s, &text).await;
	let (_, now) = script(&mut s, &to, &to, &choices).await;
	assert_eq!(now, again);

	run(
		&mut s,
		&format!("USE [master];\nGO\nDROP DATABASE [{from}];\nGO\nDROP DATABASE [{to}];"),
	)
	.await;
	s.close().await;
}
