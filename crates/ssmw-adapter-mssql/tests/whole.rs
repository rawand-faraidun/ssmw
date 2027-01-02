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
use ssmw_scripting::compare::{Compared, Found, Ignore, Side, compare, sync};
use ssmw_scripting::data::{self, Changes, Pair};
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

/// What the target of a comparison is after someone worked on it.
const CHANGED: &str = "USE [$db];
GO
DROP VIEW [dbo].[a_top];
GO
ALTER VIEW [dbo].[b_base] AS SELECT [Id] FROM [sales].[Order];
GO
ENABLE TRIGGER [sales].[Watch] ON [sales].[Order];
DROP TABLE [dbo].[Aline];
ALTER TABLE [sales].[Order] ALTER COLUMN [At] date NULL;
ALTER TABLE [sales].[Order] ADD [More] varchar(5) NOT NULL CONSTRAINT [DF_More] DEFAULT ('x');
CREATE TABLE [dbo].[Extra] ([Id] int NOT NULL PRIMARY KEY, [Order] int NOT NULL REFERENCES [sales].[Order] ([Id]));
ALTER SEQUENCE [sales].[Number] INCREMENT BY 7;
DROP SYNONYM [dbo].[Orders];
CREATE SYNONYM [dbo].[Orders] FOR [dbo].[b_base];
CREATE ROLE [writers];
GO
CREATE PROCEDURE [dbo].[Old] AS SELECT [Id] FROM [dbo].[Extra];
GO
";

async fn side(s: &mut Box<dyn SqlSession>, database: &str) -> Side {
	let outline = MssqlBrowser.outline(&mut **s, database).await.expect("outline");
	let mut side = Side {
		outline,
		..Side::default()
	};
	for (index, part) in side.outline.parts.clone().iter().enumerate() {
		side.parts.insert(index, fetch(s, database, part).await);
	}
	side
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one database after the other")]
async fn a_database_becomes_like_another_one() {
	let Some(mut s) = connect().await else { return };
	let stamp = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.expect("time")
		.as_millis();
	let (from, to) = (format!("SsmwWholeA{stamp}"), format!("SsmwWholeB{stamp}"));
	run(&mut s, &SOURCE.replace("$db", &from)).await;
	run(&mut s, &SOURCE.replace("$db", &to)).await;
	let differ = |a: &Side, b: &Side, ignore: Ignore| -> Vec<Compared> {
		let all = compare(a, b, ignore).into_iter();
		all.filter(|c| c.found != Found::Same).collect()
	};
	let strict = Ignore {
		spaces: false,
		names: false,
		collations: false,
		storage: false,
		column_order: false,
	};
	// Made by the same script: only the names SQL Server chose are others.
	let (a, b) = (side(&mut s, &from).await, side(&mut s, &to).await);
	assert_eq!(differ(&a, &b, strict), []);

	run(&mut s, &CHANGED.replace("$db", &to)).await;
	let b = side(&mut s, &to).await;
	let found = differ(&a, &b, Ignore::default());
	let said: Vec<String> = found.iter().map(|c| format!("{:?} {}", c.found, c.label)).collect();
	assert_eq!(
		said,
		[
			"OnlyRight writers",
			"Different sales.Number",
			"Different dbo.Orders",
			"OnlyLeft dbo.Aline",
			"OnlyRight dbo.Extra",
			"Different sales.Order",
			"OnlyLeft dbo.a_top",
			"Different dbo.b_base",
			"OnlyRight dbo.Old",
			"Different sales.Watch",
		]
	);
	let made = sync(&a, &b, &found, Ignore::default());
	assert_eq!(made.left_out, [], "{}", made.script);
	run(&mut s, &made.script).await;
	let b = side(&mut s, &to).await;
	assert_eq!(differ(&a, &b, Ignore::default()), [], "{}", made.script);

	// Its rows.
	run(
		&mut s,
		&format!(
			"USE [{to}];\nGO\nUPDATE [dbo].[Price] SET [Value] = [Value] + 1 WHERE [Id] = 1;\nINSERT [dbo].[Price] ([Id], \
			 [Value]) VALUES (77, 7.5);\nUPDATE [sales].[Order] SET [Total] = 9, [At] = NULL WHERE [Id] = (SELECT MIN([Id]) \
			 FROM [sales].[Order]);\nDELETE [sales].[Order] WHERE [Id] = (SELECT MAX([Id]) FROM [sales].[Order]);"
		),
	)
	.await;
	let mut script = data::begin(&to);
	for table in ["Order", "Price"] {
		let find = |side: &Side| {
			let mut tables = side.parts.values().filter_map(|f| match f {
				Fetched::Table(t) if t.name == table => Some((**t).clone()),
				_ => None,
			});
			tables.next().expect("table")
		};
		let mut rows = data::Rows::new(Pair::new(&find(&a), &find(&b)).expect("pair"));
		let use_it = |db: &str, sql: &str| format!("USE [{db}];\nGO\n{sql}");
		let left = use_it(&from, &select_rows(&rows.pair.left).expect("names"));
		let right = use_it(&to, &select_rows(&rows.pair.right).expect("names"));
		for batch in run(&mut s, &left).await {
			assert!(rows.add_left(&batch));
		}
		for batch in run(&mut s, &right).await {
			assert!(rows.add_right(&batch));
		}
		let counts = rows.counts();
		assert!(counts.0 == 1 && counts.1 + counts.2 == 1, "{table}: {counts:?}");
		// The rows by their keys, as the page shows them.
		let first = rows.first(10);
		let keys: Vec<&str> = first
			.iter()
			.filter(|(f, _)| *f != Found::OnlyRight)
			.map(|(_, k)| k.as_str())
			.collect();
		let some = use_it(&from, &rows.select(true, &keys).expect("names"));
		let read: usize = run(&mut s, &some).await.iter().map(RowBatch::len).sum();
		assert_eq!(read, keys.len(), "{some}");
		let mut changes = Changes::new(&rows).expect("names");
		for batch in run(&mut s, &left).await {
			changes.add(&rows, &batch).expect("names");
		}
		changes.end();
		script.push_str(&changes.deletes(&rows).expect("names"));
		script.push_str(&changes.update);
		script.push_str(&changes.insert);
	}
	script.push_str(data::end());
	run(&mut s, &script).await;
	for (table, columns) in [
		("[sales].[Order]", "[Id], [Total], [At], [Mail]"),
		("[dbo].[Price]", "[Id], [Value]"),
	] {
		let sql = |one: &str, two: &str| {
			format!("SELECT {columns} FROM [{one}].{table} EXCEPT SELECT {columns} FROM [{two}].{table};")
		};
		for sql in [sql(&from, &to), sql(&to, &from)] {
			let left: usize = run(&mut s, &sql).await.iter().map(RowBatch::len).sum();
			assert_eq!(left, 0, "{sql}\n{script}");
		}
	}
	run(
		&mut s,
		&format!("USE [master];\nGO\nDROP DATABASE [{from}];\nGO\nDROP DATABASE [{to}];"),
	)
	.await;
	s.close().await;
}
