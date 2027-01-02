//! The SQL Server tests share one server and run at the same time, in several processes.

use ssmw_adapter_mssql::MssqlFactory;
use ssmw_application::ports::{ConnectRequest, SqlCredential, SqlSession, SqlSessionFactory};
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::ConnectionOptions;

/// What tests take turns on.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "each file of tests takes the turns it needs")]
pub(crate) enum Turn {
	/// Changes SQL Server Agent's tables: its procedures deadlock with each other.
	Agent,
	/// Changes the server's configuration: `RECONFIGURE` applies what another test has just set, too.
	Configuration,
	/// Ends every connection to a database: also those of a test that reads all databases just then.
	ClosesConnections,
	/// Reads all databases, or the errors of the whole server.
	ReadsDatabases,
	/// Makes and drops tables or views in `SsmwFixtures`.
	ChangesFixtures,
	/// Reads the whole catalog of `SsmwFixtures`: waits for, and can deadlock with, those who change it.
	ReadsFixtures,
}

/// Waits for this test's turn, which lasts as long as the connection it returns: the lock is on the server. A test
/// that needs two takes them in the order above. `None` without a server.
pub(crate) async fn turn(turn: Turn) -> Option<Box<dyn SqlSession>> {
	let server = std::env::var("SSMW_TEST_SQL_SERVER").ok()?;
	let password = std::env::var("MSSQL_SA_PASSWORD").ok()?;
	let request = ConnectRequest {
		address: ServerAddress::parse(&server).expect("address"),
		options: ConnectionOptions {
			trust_server_certificate: true,
			..ConnectionOptions::default()
		},
		credential: SqlCredential::SqlServer {
			user: "sa".into(),
			password,
		},
		database: Some("tempdb".into()),
	};
	let mut session = MssqlFactory::default().open(request).await.expect("connect");
	let (name, mode) = match turn {
		Turn::Agent => ("agent", "Exclusive"),
		Turn::Configuration => ("configuration", "Exclusive"),
		Turn::ClosesConnections => ("databases", "Exclusive"),
		Turn::ReadsDatabases => ("databases", "Shared"),
		Turn::ChangesFixtures => ("fixtures", "Exclusive"),
		Turn::ReadsFixtures => ("fixtures", "Shared"),
	};
	session
		.query(
			&format!(
				"DECLARE @got int; EXEC @got = sp_getapplock @Resource = N'ssmw tests: {name}', @LockMode = N'{mode}', \
				 @LockOwner = N'Session', @LockTimeout = 300000; IF @got < 0 THROW 50000, N'no turn', 1;"
			),
			&[],
			0,
		)
		.await
		.expect("turn");
	Some(session)
}
