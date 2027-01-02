//! Linked servers: the Linked Server page's data, saving one (the statements from `ssmw_scripting::linked`, with the
//! remote passwords, sent as a plain batch and wiped afterwards), testing and dropping one.

use ssmw_application::ports::{SqlParam, SqlSession};
use ssmw_application::{Error, Result};
use ssmw_domain::linked::{
	LinkedLogin, LinkedOptions, LinkedServer, LinkedServerChange, LinkedServerForm, LinkedTarget, LoginMapping,
	secret_values, without_password,
};

use super::Row;
use super::security::scrub;

/// Providers a linked server can use, the one to start with first: SQL Server's own OLE DB provider, and on Windows
/// ODBC's (Linux and Managed Instance have only SQL Server's). Before 2019 that one is `SQLNCLI`, and Linux refuses the
/// newer one; on Windows it may have been installed.
const fn providers(windows: bool, native_client: bool) -> &'static [&'static str] {
	match (windows, native_client) {
		(true, false) => &["MSOLEDBSQL", "MSDASQL"],
		(true, true) => &["SQLNCLI", "MSOLEDBSQL", "MSDASQL"],
		(false, false) => &["MSOLEDBSQL"],
		(false, true) => &["SQLNCLI"],
	}
}

pub(super) async fn linked_server_form(session: &mut dyn SqlSession, name: Option<&str>) -> Result<LinkedServerForm> {
	let name = name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()));
	let sets = session
		.query(
			include_str!("../../sql/server/linked_server_form.sql"),
			&[("name", name)],
			5_000,
		)
		.await?;
	let rows = |i: usize| {
		sets
			.get(i)
			.into_iter()
			.flat_map(|rows| rows.rows.iter().map(move |r| Row(rows, r)))
	};
	let logins: Vec<LinkedLogin> = rows(1)
		.map(|r| LinkedLogin {
			local: r.text("local"),
			mapping: if r.flag("uses_self") {
				LoginMapping::OwnCredentials
			} else if let Some(user) = r.text("remote_name") {
				LoginMapping::Remote { user, password: None }
			} else {
				LoginMapping::NoContext
			},
		})
		.collect();
	let server = rows(0).next().map(|r| {
		let stored = r.text("provider_string");
		let shown = stored.as_deref().and_then(without_password);
		LinkedServer {
			name: r.text("name").unwrap_or_default(),
			product: r.text("product").unwrap_or_default(),
			provider: r.text("provider").unwrap_or_default(),
			data_source: r.text("data_source"),
			location: r.text("location"),
			provider_string_hidden: stored.is_some() && shown.is_none(),
			provider_string: shown,
			catalog: r.text("catalog"),
			options: LinkedOptions {
				rpc: r.flag("rpc"),
				rpc_out: r.flag("rpc_out"),
				data_access: r.flag("data_access"),
				collation_compatible: r.flag("collation_compatible"),
				use_remote_collation: r.flag("use_remote_collation"),
				collation_name: r.text("collation_name"),
				connect_timeout: super::int32(r, "connect_timeout").unwrap_or_default(),
				query_timeout: super::int32(r, "query_timeout").unwrap_or_default(),
				lazy_schema_validation: r.flag("lazy_schema_validation"),
				promotion: r.flag("promotion"),
			},
			logins: logins.clone(),
		}
	});
	let head = rows(3).next();
	let linux = head.is_some_and(|h| h.flag("linux"));
	let managed_instance = head.is_some_and(|h| h.flag("managed_instance"));
	Ok(LinkedServerForm {
		server,
		providers: providers(
			!(linux || managed_instance),
			head.is_some_and(|h| h.flag("native_client")),
		)
		.iter()
		.map(|p| (*p).to_owned())
		.collect(),
		logins: rows(2).filter_map(|r| r.text("name")).collect(),
		linux,
		managed_instance,
		can_alter: head.is_some_and(|h| h.flag("can_alter")),
		can_map: head.is_some_and(|h| h.flag("can_map")),
		name_taken: head.is_some_and(|h| h.flag("name_taken")),
		can_promote: head.is_some_and(|h| h.flag("can_promote")),
	})
}

pub(super) async fn save_linked_server(
	session: &mut dyn SqlSession,
	change: &LinkedServerChange,
	seen: Option<&LinkedServer>,
) -> Result<()> {
	let current = if let Some(original) = change.original.as_deref() {
		let now = linked_server_form(session, Some(original)).await?;
		let Some(current) = now.server else {
			return Err(Error::NotFound);
		};
		if seen.is_some_and(|s| *s != current) {
			return Err(Error::Conflict(
				"The linked server changed since this page loaded it: reload it and make the change again.".into(),
			));
		}
		if change.name.trim() != current.name {
			return Err(Error::Invalid(
				"A linked server isn't renamed here: drop it and add it again.".into(),
			));
		}
		Some(current)
	} else {
		let taken = linked_server_form(session, Some(change.name.trim())).await?;
		if taken.name_taken {
			return Err(Error::Conflict(
				"A server with this name exists already (a linked or remote server, or this instance itself).".into(),
			));
		}
		if let Some(LinkedTarget::Provider { provider, .. }) = &change.target
			&& !taken.providers.contains(provider)
		{
			return Err(Error::Invalid(format!(
				"This server doesn't offer the provider {provider}."
			)));
		}
		None
	};
	// A remote login given a new name needs its password: SQL Server doesn't keep the old one for it.
	for d in &change.logins {
		if let LoginMapping::Remote { user, password: None } = &d.mapping {
			let kept = current
				.as_ref()
				.and_then(|c| c.logins.iter().find(|m| m.local == d.local))
				.is_some_and(|m| matches!(&m.mapping, LoginMapping::Remote { user: was, .. } if was == user));
			if !kept {
				return Err(Error::Invalid(format!(
					"Give the password for the remote login {user}."
				)));
			}
		}
	}
	let statement = zeroize::Zeroizing::new(
		ssmw_scripting::linked::linked_server_script(change, current.as_ref(), true)
			.map_err(|e| Error::Invalid(e.to_string()))?,
	);
	if statement.is_empty() {
		return Ok(());
	}
	// A plain batch, not sp_executesql: the passwords never become parameters (which traces and plans could show).
	let result = session.query(&statement, &[], 0).await;
	result.map(|_| ()).map_err(|e| {
		let mut secrets: Vec<&str> = change
			.logins
			.iter()
			.filter_map(|l| match &l.mapping {
				LoginMapping::Remote { password: Some(p), .. } => Some(p.expose()),
				_ => None,
			})
			.collect();
		// The provider string as sent (trimmed), and each value in it that may be secret.
		let mut owned = Vec::new();
		if let Some(LinkedTarget::Provider {
			provider_string: Some(p),
			..
		}) = &change.target
		{
			owned.push(p.expose().trim().to_owned());
			owned.extend(secret_values(p.expose()));
		}
		secrets.extend(owned.iter().map(String::as_str));
		secrets.into_iter().fold(e, |e, s| scrub(e, Some(s)))
	})
}

/// `sp_testlinkedserver`: an error says why it can't be reached (as this login's mapping signs in).
pub(super) async fn test_linked_server(session: &mut dyn SqlSession, name: &str) -> Result<()> {
	session
		.query(
			"IF NOT EXISTS (SELECT 1 FROM sys.servers WHERE name = @name AND is_linked = 1 AND server_id <> 0)\n\tTHROW 50000, \
			 N'There is no such linked server.', 1;\nEXEC master.sys.sp_testlinkedserver @servername = @name;",
			&[("name", SqlParam::Text(name.to_owned()))],
			0,
		)
		.await?;
	Ok(())
}

pub(super) async fn drop_linked_server(session: &mut dyn SqlSession, name: &str) -> Result<()> {
	session
		.query(&ssmw_scripting::linked::drop_linked_server(name), &[], 0)
		.await?;
	Ok(())
}
