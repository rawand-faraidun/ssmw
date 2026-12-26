//! The server itself: configuration options, the SQL Server and Agent logs, and its file system as the service
//! account sees it (backup and restore paths, new database files).

use std::sync::Arc;

use ssmw_domain::identity::Permission;
use ssmw_domain::logs::{LogArchive, LogKind, LogPage};
use ssmw_domain::server::{Configurations, ServerDrive, ServerFolder, ServerPaths};

use crate::connections::ConnectionId;
use crate::paths::check_folder;
use crate::ports::{ServerFiles, ServerManagement};
use crate::scope::{CallScope, HEAVY, QUICK, audit_outcome};
use crate::{Error, Result};

pub struct ServerAdmin {
	server: Arc<dyn ServerManagement>,
	files: Arc<dyn ServerFiles>,
}

impl std::fmt::Debug for ServerAdmin {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("ServerAdmin")
	}
}

impl ServerAdmin {
	pub fn new(server: Arc<dyn ServerManagement>, files: Arc<dyn ServerFiles>) -> Self {
		Self { server, files }
	}

	/// The Linked Server page's data (`name: None`: a new one).
	pub async fn linked_server_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		name: Option<&str>,
	) -> Result<ssmw_domain::linked::LinkedServerForm> {
		name.map_or(Ok(()), crate::security::check_name)?;
		let mut session = scope.session(connection, Permission::Browse).await?;
		let mut form = scope
			.run(QUICK, self.server.linked_server_form(&mut *session, name))
			.await?;
		// A provider string can hold more than the page knows to hide: only operators see it.
		if scope.require(Permission::Operate).is_err()
			&& let Some(server) = form.server.as_mut()
			&& server.provider_string.take().is_some()
		{
			server.provider_string_hidden = true;
		}
		Ok(form)
	}

	/// Adds or changes a linked server (audited, refused or not; never a password).
	pub async fn save_linked_server(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &ssmw_domain::linked::LinkedServerChange,
		seen: Option<&ssmw_domain::linked::LinkedServer>,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			if let Some(problem) = change.problems().into_iter().next() {
				return Err(Error::Invalid(problem));
			}
			let mut session = scope.session(connection, Permission::Operate).await?;
			scope
				.run(QUICK, self.server.save_linked_server(&mut *session, change, seen))
				.await
		}
		.await;
		// The audit says how many remote passwords were set, never what they are.
		let passwords = change
			.logins
			.iter()
			.filter(|l| {
				matches!(
					l.mapping,
					ssmw_domain::linked::LoginMapping::Remote { password: Some(_), .. }
				)
			})
			.count();
		// Where it points and who it lets in: a linked server makes SQL Server connect out, so its shape is audited.
		let target = match &change.target {
			Some(ssmw_domain::linked::LinkedTarget::SqlServer) => "SQL Server".to_owned(),
			Some(ssmw_domain::linked::LinkedTarget::Provider {
				provider,
				data_source,
				location,
				provider_string,
				..
			}) => format!(
				"{provider} → {data_source}{}{}",
				location.as_deref().map(|l| format!(" ({l})")).unwrap_or_default(),
				if provider_string.is_some() {
					", provider string set"
				} else {
					""
				}
			),
			None => "unchanged target".to_owned(),
		};
		let logins = change
			.logins
			.iter()
			.map(|l| {
				let who = l.local.as_deref().unwrap_or("every other login");
				match &l.mapping {
					ssmw_domain::linked::LoginMapping::OwnCredentials => format!("{who} as itself"),
					ssmw_domain::linked::LoginMapping::NoContext => format!("{who} without a context"),
					ssmw_domain::linked::LoginMapping::Remote { user, .. } => format!("{who} as {user}"),
				}
			})
			.collect::<Vec<_>>()
			.join(", ");
		let o = &change.options;
		let what = format!(
			"{} [{target}; logins: {}; rpc {}, rpc out {}, data access {}; {passwords} remote passwords set]",
			change.name.trim(),
			if logins.is_empty() { "none" } else { &logins },
			o.rpc,
			o.rpc_out,
			o.data_access
		);
		audit_outcome(
			"linked server saved",
			scope.workspace,
			connection,
			&what,
			result.as_ref().err(),
		);
		result
	}

	/// Tests a linked server as this connection's login signs in there (operators: it signs in remotely with the
	/// stored mapping; audited).
	pub async fn test_linked_server(&self, scope: &CallScope<'_>, connection: ConnectionId, name: &str) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			crate::security::check_name(name)?;
			let mut session = scope.session(connection, Permission::Operate).await?;
			scope
				.run(QUICK, self.server.test_linked_server(&mut *session, name))
				.await
		}
		.await;
		audit_outcome(
			"linked server tested",
			scope.workspace,
			connection,
			name,
			result.as_ref().err(),
		);
		result
	}

	/// Drops a linked server and its login mappings (audited).
	pub async fn drop_linked_server(&self, scope: &CallScope<'_>, connection: ConnectionId, name: &str) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			crate::security::check_name(name)?;
			let mut session = scope.session(connection, Permission::Operate).await?;
			scope
				.run(QUICK, self.server.drop_linked_server(&mut *session, name))
				.await
		}
		.await;
		audit_outcome(
			"linked server dropped",
			scope.workspace,
			connection,
			name,
			result.as_ref().err(),
		);
		result
	}

	/// The Database Mail page's data (operators; changes other than an account run as scripts in a query window).
	pub async fn mail_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
	) -> Result<ssmw_domain::mail::MailForm> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.server.mail_form(&mut *session)).await
	}

	/// The Resource Governor page's data (changes run as a script in a query window).
	pub async fn governor_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
	) -> Result<ssmw_domain::governor::GovernorForm> {
		let mut session = scope.session(connection, Permission::Browse).await?;
		scope.run(QUICK, self.server.governor_form(&mut *session)).await
	}

	/// Adds or changes a Database Mail account (audited, refused or not; never its password).
	pub async fn save_mail_account(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		change: &ssmw_domain::mail::MailAccountChange,
		seen: Option<&ssmw_domain::mail::MailAccount>,
	) -> Result<()> {
		let result = async {
			scope.require(Permission::Operate)?;
			if let Some(problem) = change.problems().into_iter().next() {
				return Err(Error::Invalid(problem));
			}
			let mut session = scope.session(connection, Permission::Operate).await?;
			scope
				.run(QUICK, self.server.save_mail_account(&mut *session, change, seen))
				.await
		}
		.await;
		// Where its mail goes out: the SMTP server and who it signs in as, and whether a password was set.
		let a = &change.account;
		let who = match &a.auth {
			ssmw_domain::mail::MailAuth::Anonymous => "anonymous".to_owned(),
			ssmw_domain::mail::MailAuth::Windows => "the service account".to_owned(),
			ssmw_domain::mail::MailAuth::Basic { user } => user.trim().to_owned(),
		};
		let what = format!(
			"{}{} [{} via {}:{}{}, as {who}{}]",
			a.name.trim(),
			match change.original.as_deref() {
				Some(was) if was != a.name.trim() => format!(" (was {was})"),
				_ => String::new(),
			},
			a.email.trim(),
			a.server.trim(),
			a.port,
			if a.ssl { " SSL" } else { "" },
			if change.password.is_some() {
				", password set"
			} else {
				""
			}
		);
		audit_outcome(
			"mail account saved",
			scope.workspace,
			connection,
			&what,
			result.as_ref().err(),
		);
		result
	}

	/// The Server Properties page's facts and registry settings (changes run as a script in a query window).
	pub async fn server_properties(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
	) -> Result<ssmw_domain::server::ServerProperties> {
		let mut session = scope.session(connection, Permission::Browse).await?;
		scope.run(QUICK, self.server.server_properties(&mut *session)).await
	}

	/// The Database Properties page's data (changes run as a script in a query window).
	pub async fn database_properties(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<ssmw_domain::database::DatabaseProperties> {
		crate::queries::check_database(database)?;
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.server.database_properties(&mut *session, database))
			.await
	}

	/// The server configuration options (changes run as a script in a query window).
	pub async fn configurations(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Configurations> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.server.configurations(&mut *session)).await
	}

	/// The archives of the SQL Server or Agent log.
	pub async fn log_archives(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		kind: LogKind,
	) -> Result<Vec<LogArchive>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.server.log_archives(&mut *session, kind)).await
	}

	/// One log's entries, newest first (a log can be gigabytes: this is one of the slow calls).
	pub async fn read_log(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		kind: LogKind,
		archive: i32,
		search: Option<&str>,
		since_days: Option<u32>,
	) -> Result<LogPage> {
		scope.require(Permission::Operate)?;
		if !(0..=99).contains(&archive) || search.is_some_and(|s| s.chars().count() > 255) {
			return Err(Error::Invalid("no such log, or the search text is too long".into()));
		}
		let mut session = scope.session(connection, Permission::Operate).await?;
		let since_days = since_days.map(|d| d.clamp(1, 36_500));
		let page = self.server.read_log(&mut *session, kind, archive, search, since_days);
		scope.run(HEAVY, page).await
	}

	/// A folder on the SQL Server machine. Only for those who operate the server (it shows its file system).
	pub async fn list_folder(&self, scope: &CallScope<'_>, connection: ConnectionId, path: &str) -> Result<ServerFolder> {
		scope.require(Permission::Operate)?;
		check_folder(path)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.files.list_folder(&mut *session, path)).await
	}

	/// Fixed drives of the SQL Server machine with their free space (`/` on Linux).
	pub async fn drives(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Vec<ServerDrive>> {
		scope.require(Permission::Operate)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.files.drives(&mut *session)).await
	}

	/// Creates a folder (and its missing parents) on the SQL Server machine, for backups. The server checks the
	/// login is sysadmin.
	pub async fn create_folder(&self, scope: &CallScope<'_>, connection: ConnectionId, path: &str) -> Result<()> {
		scope.require(Permission::Operate)?;
		if let Err(err) = check_folder(path) {
			audit_outcome("server folder created", scope.workspace, connection, path, Some(&err));
			return Err(err);
		}
		let mut session = scope.session(connection, Permission::Operate).await?;
		let result = scope.run(QUICK, self.files.create_folder(&mut *session, path)).await;
		audit_outcome(
			"server folder created",
			scope.workspace,
			connection,
			path,
			result.as_ref().err(),
		);
		result
	}

	/// Default backup / data / log folders of the server.
	pub async fn server_paths(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<ServerPaths> {
		let mut session = scope.session(connection, Permission::Browse).await?;
		scope.run(QUICK, self.files.server_paths(&mut *session)).await
	}
}
