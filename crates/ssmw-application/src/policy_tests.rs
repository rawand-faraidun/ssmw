//! The permission policy, checked from the outside: every use case on an open server, as every role. A call is
//! refused exactly when [`Role::allows`] says so for the permission this table expects — so a new use case that
//! forgets its check, or asks for the wrong permission, fails here.

use std::sync::Arc;

use ssmw_domain::Secret;
use ssmw_domain::agent::JobAction;
use ssmw_domain::credential::{CertificateBackup, CredentialKind, NewCredential, PrivateKey};
use ssmw_domain::identity::Permission::{self, Browse, Operate, Query, Read};
use ssmw_domain::identity::Role;
use ssmw_domain::logs::LogKind;
use ssmw_domain::objects::ObjectRef;
use ssmw_domain::querystore::Metric;
use tokio_util::sync::CancellationToken;

use crate::Error;
use crate::agent::Agent;
use crate::backups::Backups;
use crate::diagnostics::Diagnostics;
use crate::explorer::Explorer;
use crate::ports::no_answers::NoAnswers;
use crate::scope::CallScope;
use crate::scope::testing::tab;
use crate::server_admin::ServerAdmin;

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one line per use case")]
async fn every_use_case_asks_for_its_permission() {
	let server = Arc::new(NoAnswers);
	let explorer = Explorer::new(server.clone());
	let backups = Backups::new(server.clone());
	let diagnostics = Diagnostics::new(server.clone());
	let agent = Agent::new(server.clone());
	let admin = ServerAdmin::new(server.clone(), server.clone());
	let security = crate::security::Security::new(server);
	let scripts = crate::scripts::Scripts::new(
		Arc::new(crate::testing::MemScripts::default()),
		Arc::new(crate::testing::FakeVault),
		Arc::new(crate::testing::TestClock::default()),
		Arc::new(crate::testing::SeqIds::default()),
	);
	let script = ssmw_domain::Id::from_u128(77);
	let script_path = ssmw_domain::scripts::ScriptPath::new("checks/blocking").expect("path");

	let node = ObjectRef::server();
	let login = ObjectRef {
		kind: ssmw_domain::objects::ObjectKind::Login,
		name: Some("app".into()),
		..ObjectRef::server()
	};
	let job = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
	let files = vec!["/var/opt/mssql/backup/a.bak".to_owned()];
	let credential = NewCredential {
		name: "https://acct.blob.core.windows.net/backups".into(),
		kind: CredentialKind::AzureSas,
		secret: Secret("sv=1".into()),
		replace: false,
	};
	let certificate = CertificateBackup {
		certificate: "BackupCert".into(),
		file: "/var/opt/mssql/backup/c.cer".into(),
		private_key_file: "/var/opt/mssql/backup/c.pvk".into(),
		password: Secret("a long enough password".into()),
		private_key: PrivateKey::MasterKey,
		current_password: None,
	};

	let mut checked = 0;
	for role in [Role::Reader, Role::Operator, Role::Admin] {
		let (workspace, c) = tab(role).await;
		let cancel = CancellationToken::new();
		let s = CallScope::new(&workspace, &cancel);
		// The fake server answers nothing, so an allowed call fails some other way; only `Forbidden` counts.
		macro_rules! check {
			($needs:expr, $call:expr) => {{
				let needs: Permission = $needs;
				let refused = matches!($call.await, Err(Error::Forbidden));
				assert_eq!(refused, !role.allows(needs), "{} as {role:?}", stringify!($call));
				checked += 1;
			}};
		}

		check!(Browse, explorer.children(&s, c, &node));
		check!(Browse, explorer.find(&s, c, "Customer"));
		check!(Read, scripts.list(&s));
		check!(Read, scripts.open(&s, script));
		check!(Read, scripts.save(&s, script_path.clone(), "SELECT 1;", true));
		check!(Read, scripts.rename(&s, script, &script_path));
		check!(Read, scripts.delete(&s, script));
		check!(Browse, explorer.properties(&s, c, &node));
		check!(Browse, explorer.definition(&s, c, &node));
		check!(Browse, explorer.table_definition(&s, c, &node));
		check!(Browse, explorer.outline(&s, c, "db"));
		check!(Browse, explorer.diagram(&s, c, "db"));
		check!(Browse, explorer.table_form(&s, c, "db", "dbo", None));
		check!(Browse, explorer.metadata(&s, c, "db"));
		check!(Browse, explorer.metadata_version(&s, c, "db"));
		check!(
			Browse,
			explorer.script_object(&s, c, &login, ssmw_domain::metadata::ScriptAction::DropAndCreate)
		);
		check!(Query, explorer.edit_rows(&s, c, "db", "dbo", "t", 200));

		check!(Operate, backups.history(&s, c, "db"));
		check!(Operate, backups.suspect_pages(&s, c, "db"));
		check!(Operate, backups.operations(&s, c));
		check!(Operate, backups.stop_operation(&s, c, 51, "t"));
		check!(Operate, backups.credentials(&s, c));
		check!(Operate, backups.create_credential(&s, c, &credential));
		check!(Operate, backups.backup_certificate(&s, c, &certificate));
		check!(Operate, backups.encryptors(&s, c));
		check!(Operate, backups.report(&s, c));
		check!(Operate, backups.records(&s, c, None, 7));
		check!(Operate, backups.sets(&s, c, &files, false));
		check!(Operate, backups.files(&s, c, &files, false, 1));
		check!(Operate, backups.labels(&s, c, &files, false));
		check!(Operate, backups.marks(&s, c, "db"));
		check!(Operate, backups.database_files(&s, c, "db"));

		check!(Operate, diagnostics.processes(&s, c));
		check!(Operate, diagnostics.locks(&s, c));
		check!(Operate, diagnostics.server_stats(&s, c, true));
		check!(Operate, diagnostics.live_plan(&s, c, 51));
		check!(Operate, diagnostics.kill_session(&s, c, 51, "t"));
		check!(
			Operate,
			diagnostics.top_queries(&s, c, "db", ssmw_domain::querystore::Report::Top, Metric::Cpu, 24)
		);
		check!(Operate, diagnostics.query_plans(&s, c, "db", 1, 24));
		check!(Operate, diagnostics.force_plan(&s, c, "db", 1, 1, true));
		check!(Browse, diagnostics.disk_usage(&s, c, "db"));
		check!(Browse, diagnostics.index_stats(&s, c, "db", false));
		check!(Operate, diagnostics.index_stats(&s, c, "db", true));
		check!(
			Operate,
			diagnostics.cached_queries(&s, c, ssmw_domain::reports::CacheRank::AverageCpu)
		);
		check!(
			Operate,
			diagnostics.server_report(&s, c, ssmw_domain::reports::ServerReport::SchemaChanges)
		);

		check!(Operate, agent.jobs(&s, c));
		check!(Operate, agent.running(&s, c));
		check!(Operate, agent.job_history(&s, c, job));
		check!(Operate, agent.control_job(&s, c, job, JobAction::Start, None));
		check!(Operate, agent.job_form(&s, c, Some(job), None));
		check!(Operate, agent.job_steps(&s, c, job));
		check!(Operate, agent.operator_form(&s, c, None));
		check!(Operate, agent.alert_form(&s, c, Some("Severity 19")));
		check!(Operate, agent.proxy_form(&s, c, None));

		check!(Operate, admin.configurations(&s, c));
		check!(Browse, admin.database_properties(&s, c, "Shop"));
		check!(Browse, admin.server_properties(&s, c));
		check!(Browse, admin.linked_server_form(&s, c, Some("remote")));
		let linked = ssmw_domain::linked::LinkedServerChange {
			name: "remote".into(),
			target: Some(ssmw_domain::linked::LinkedTarget::SqlServer),
			..Default::default()
		};
		check!(Operate, admin.save_linked_server(&s, c, &linked, None));
		check!(Operate, admin.test_linked_server(&s, c, "remote"));
		check!(Operate, admin.drop_linked_server(&s, c, "remote"));
		check!(Operate, admin.mail_form(&s, c));
		check!(Browse, admin.governor_form(&s, c));
		let account = ssmw_domain::mail::MailAccountChange {
			account: ssmw_domain::mail::MailAccount {
				name: "ops".into(),
				email: "sql@example.com".into(),
				server: "smtp.example.com".into(),
				..ssmw_domain::mail::MailAccount::new()
			},
			..ssmw_domain::mail::MailAccountChange::default()
		};
		check!(Operate, admin.save_mail_account(&s, c, &account, None));
		check!(Operate, admin.log_archives(&s, c, LogKind::SqlServer));
		check!(Operate, admin.read_log(&s, c, LogKind::Agent, 0, None, None));
		check!(Operate, admin.list_folder(&s, c, "/var/opt/mssql"));
		check!(Operate, admin.drives(&s, c));
		check!(Operate, admin.create_folder(&s, c, "/var/opt/mssql/backup/x"));
		check!(Browse, admin.server_paths(&s, c));

		let new_login = ssmw_domain::security::LoginChange::new_sql("app");
		check!(Browse, security.login_form(&s, c, Some("app")));
		check!(Operate, security.save_login(&s, c, &new_login, None));
		check!(Operate, security.drop_login(&s, c, "app"));
		let new_user = ssmw_domain::database_user::UserChange::new_in("Shop");
		check!(Browse, security.user_form(&s, c, "Shop", Some("app")));
		check!(Operate, security.save_user(&s, c, &new_user, None));
		check!(Operate, security.drop_user(&s, c, "Shop", "app"));
		let new_role = ssmw_domain::roles::RoleChange::new_in(Some("Shop"));
		check!(Browse, security.role_form(&s, c, Some("Shop"), Some("readers")));
		check!(Operate, security.save_role(&s, c, &new_role, None));
		check!(Operate, security.drop_role(&s, c, None, "ops"));
		let new_schema = ssmw_domain::schemas::SchemaChange::new_in("Shop");
		check!(Browse, security.schema_form(&s, c, "Shop", Some("sales")));
		check!(Operate, security.save_schema(&s, c, &new_schema, None));
		check!(Operate, security.drop_schema(&s, c, "Shop", "sales"));
		let to_dbo = ssmw_domain::schemas::SchemaMove {
			database: "Shop".into(),
			from: "sales".into(),
			to: "dbo".into(),
			items: Vec::new(),
		};
		check!(Browse, security.schema_contents(&s, c, "Shop", "sales"));
		check!(Operate, security.move_objects(&s, c, &to_dbo));
		let grants = ssmw_domain::permissions::PermissionsChange {
			database: Some("Shop".into()),
			subject: ssmw_domain::permissions::Subject::Grantee("app".into()),
			changes: Vec::new(),
		};
		check!(Browse, security.permissions_form(&s, c, Some("Shop"), &grants.subject));
		check!(Browse, security.permissions_form(&s, c, None, &grants.subject));
		let dbo = ssmw_domain::permissions::Securable::schema("dbo");
		check!(Browse, security.effective_permissions(&s, c, Some("Shop"), "app", &dbo));
		let credential = ssmw_domain::credential::CredentialChange {
			name: "cred".into(),
			identity: "who".into(),
			..Default::default()
		};
		check!(Browse, security.credential_form(&s, c, None, Some("cred")));
		check!(Operate, security.save_credential(&s, c, &credential, None));
		check!(Operate, security.drop_credential(&s, c, None, "cred"));
		let kind = ssmw_domain::keys::KeyKind::Certificate;
		check!(Browse, security.key_properties(&s, c, "Shop", kind, "cert"));
		check!(Browse, security.database_encryption(&s, c, "Shop"));
		check!(Browse, security.masking_form(&s, c, "Shop"));
		check!(Browse, security.policy_form(&s, c, "Shop"));
		check!(Operate, security.save_permissions(&s, c, &grants));
	}
	// Every public use case of the six services, three times. A new one belongs in the list above.
	assert_eq!(checked, 95 * 3);
}

/// Invalid input from someone who isn't allowed is refused as "not allowed", not explained: validation messages
/// would tell a reader what an operator could do.
#[tokio::test]
async fn the_permission_is_checked_before_the_input() {
	let server = Arc::new(NoAnswers);
	let (workspace, c) = tab(Role::Reader).await;
	let cancel = CancellationToken::new();
	let s = CallScope::new(&workspace, &cancel);
	let forbidden = |r: crate::Result<()>| matches!(r, Err(Error::Forbidden));
	let agent = Agent::new(server.clone());
	assert!(forbidden(agent.job_history(&s, c, "not a guid").await.map(drop)));
	let backups = Backups::new(server.clone());
	assert!(forbidden(backups.sets(&s, c, &[], false).await.map(drop)));
	let admin = ServerAdmin::new(server.clone(), server);
	assert!(forbidden(admin.list_folder(&s, c, "\\\\host\\share").await.map(drop)));
	assert!(forbidden(admin.create_folder(&s, c, "\\\\host\\share").await));
	assert!(forbidden(
		admin
			.read_log(&s, c, LogKind::SqlServer, 500, None, None)
			.await
			.map(drop)
	));
}
