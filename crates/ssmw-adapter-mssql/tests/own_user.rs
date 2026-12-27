//! Signing in as the user of the computer, with their Kerberos ticket. Needs a domain: `tests/kerberos/run.sh` makes a
//! small one, gets a ticket and runs this. `SSMW_TEST_KERBEROS_SERVER` is the SQL Server in it.

use ssmw_adapter_mssql::MssqlFactory;
use ssmw_application::Error;
use ssmw_application::ports::{ConnectRequest, SqlCredential, SqlSession, SqlSessionFactory};
use ssmw_application::targets::TargetPolicy;
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::{ConnectStage, ConnectionOptions};

async fn open(server: &str) -> Result<Box<dyn SqlSession>, Error> {
	let request = ConnectRequest {
		address: ServerAddress::parse(server).expect("address"),
		options: ConnectionOptions {
			trust_server_certificate: true,
			..ConnectionOptions::default()
		},
		credential: SqlCredential::OwnUser,
		database: None,
	};
	MssqlFactory::new(TargetPolicy::default(), None)
		.for_own_user()
		.open(request)
		.await
}

#[tokio::test]
async fn the_ticket_signs_in() {
	let Ok(server) = std::env::var("SSMW_TEST_KERBEROS_SERVER") else {
		eprintln!("skipped: SSMW_TEST_KERBEROS_SERVER isn't set (tests/kerberos/run.sh)");
		return;
	};
	// With the port, without it, and by the short name.
	let short = server.split('.').next().unwrap_or_default();
	for address in [server.clone(), format!("{server},1433"), short.to_owned()] {
		let mut session = open(&address).await.unwrap_or_else(|e| panic!("{address}: {e}"));
		let sql = "SELECT SUSER_SNAME(), auth_scheme FROM sys.dm_exec_connections WHERE session_id = @@SPID";
		let sets = session.query("SELECT SUSER_SNAME()", &[], 1).await.expect("who");
		let who = sets[0].rows[0][0].as_str().unwrap_or_default().to_owned();
		assert!(who.contains('\\'), "a domain user: {who}");
		if let Ok(sets) = session.query(sql, &[], 1).await {
			assert_eq!(sets[0].rows[0][1].as_str(), Some("KERBEROS"));
		}
	}
}

#[tokio::test]
async fn without_a_ticket_it_says_how_to_get_one() {
	if std::env::var("SSMW_TEST_KERBEROS_SERVER").is_ok() || cfg!(windows) {
		return;
	}
	let Ok(server) = std::env::var("SSMW_TEST_SQL_SERVER") else {
		return;
	};
	let err = open(&server).await.err().expect("no ticket, no session");
	assert!(
		matches!(
			&err,
			Error::Connect {
				stage: ConnectStage::SignIn,
				message
			} if message.contains("kinit")
		),
		"{err}"
	);
}
