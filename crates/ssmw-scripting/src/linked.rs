//! Linked servers: `sp_addlinkedserver`, `sp_serveroption` and `sp_addlinkedsrvlogin` / `sp_droplinkedsrvlogin` for
//! what changed. A remote password (or a provider string, which may hold one) is written only when the batch runs on
//! the server (`reveal`); the script a user sees has `<password>` in its place, which isn't a literal, so it doesn't
//! run as it is.

use std::fmt::Write as _;

use ssmw_domain::linked::{LinkedLogin, LinkedOptions, LinkedServer, LinkedServerChange, LinkedTarget, LoginMapping};
use ssmw_tsql::{QuoteError, quote_string};

/// What the script shows where a secret goes.
pub const PASSWORD_PLACEHOLDER: &str = "<password>";

/// The options SQL Server gives a new linked server.
pub fn default_options() -> LinkedOptions {
	LinkedOptions {
		data_access: true,
		use_remote_collation: true,
		promotion: true,
		..LinkedOptions::default()
	}
}

fn secret(value: &str, reveal: bool) -> String {
	if reveal {
		quote_string(value)
	} else {
		PASSWORD_PLACEHOLDER.to_owned()
	}
}

fn local(login: Option<&str>) -> String {
	login.map_or_else(|| "NULL".to_owned(), quote_string)
}

/// `sp_addlinkedserver`, then a mark that this batch added it.
fn add_server(out: &mut String, server: &str, target: Option<&LinkedTarget>, reveal: bool) {
	match target {
		Some(LinkedTarget::SqlServer) | None => {
			let _ = writeln!(
				out,
				"EXEC @rc = master.dbo.sp_addlinkedserver @server = {server}, @srvproduct = N'SQL Server';"
			);
		}
		Some(LinkedTarget::Provider {
			product,
			provider,
			data_source,
			location,
			provider_string,
			catalog,
		}) => {
			let _ = write!(
				out,
				"EXEC @rc = master.dbo.sp_addlinkedserver @server = {server}, @srvproduct = {}, @provider = {}, @datasrc = {}",
				quote_string(product.trim()),
				quote_string(provider.trim()),
				quote_string(data_source.trim())
			);
			if let Some(location) = location.as_deref().filter(|l| !l.trim().is_empty()) {
				let _ = write!(out, ", @location = {}", quote_string(location.trim()));
			}
			if let Some(text) = provider_string.as_ref().filter(|p| !p.expose().trim().is_empty()) {
				let _ = write!(out, ", @provstr = {}", secret(text.expose().trim(), reveal));
			}
			if let Some(catalog) = catalog.as_deref().filter(|c| !c.trim().is_empty()) {
				let _ = write!(out, ", @catalog = {}", quote_string(catalog.trim()));
			}
			out.push_str(";\n");
		}
	}
	// Some refusals (a provider the server doesn't take, error 7222) don't reach the CATCH: only the return code tells.
	out.push_str(
		"IF @rc <> 0\n\tTHROW 50000, N'SQL Server didn''t add the linked server: it may not accept this provider.', 1;\nSET \
		 @added = 1;\n",
	);
}

/// `sp_serveroption` for each option that changed.
fn options(out: &mut String, server: &str, before: &LinkedOptions, a: &LinkedOptions) {
	let mut option = |name: &str, value: String| {
		let _ = writeln!(
			out,
			"EXEC master.dbo.sp_serveroption @server = {server}, @optname = N'{name}', @optvalue = {value};"
		);
	};
	let flag = |b: bool| if b { "N'true'".to_owned() } else { "N'false'".to_owned() };
	for (name, now, was) in [
		("rpc", a.rpc, before.rpc),
		("rpc out", a.rpc_out, before.rpc_out),
		("data access", a.data_access, before.data_access),
		(
			"collation compatible",
			a.collation_compatible,
			before.collation_compatible,
		),
		(
			"use remote collation",
			a.use_remote_collation,
			before.use_remote_collation,
		),
		(
			"lazy schema validation",
			a.lazy_schema_validation,
			before.lazy_schema_validation,
		),
		("remote proc transaction promotion", a.promotion, before.promotion),
	] {
		if now != was {
			option(name, flag(now));
		}
	}
	if a.collation_name != before.collation_name {
		option(
			"collation name",
			a.collation_name
				.as_deref()
				.filter(|c| !c.is_empty())
				.map_or_else(|| "NULL".to_owned(), quote_string),
		);
	}
	for (name, now, was) in [
		("connect timeout", a.connect_timeout, before.connect_timeout),
		("query timeout", a.query_timeout, before.query_timeout),
	] {
		if now != was {
			option(name, format!("N'{now}'"));
		}
	}
}

/// The login mappings dropped and added to go from `now` to `wanted`.
fn mappings(out: &mut String, server: &str, now: &[LinkedLogin], wanted: &[LinkedLogin], reveal: bool) {
	for m in now {
		if !wanted.iter().any(|d| d.local == m.local) {
			let _ = writeln!(
				out,
				"EXEC master.dbo.sp_droplinkedsrvlogin @rmtsrvname = {server}, @locallogin = {};",
				local(m.local.as_deref())
			);
		}
	}
	for d in wanted {
		let was = now.iter().find(|m| m.local == d.local).map(|m| &m.mapping);
		let same = match (&d.mapping, was) {
			(LoginMapping::Remote { user, password: None }, Some(LoginMapping::Remote { user: was, .. })) => user == was,
			(LoginMapping::Remote { password: Some(_), .. }, _) | (_, None) => false,
			(wanted, Some(was)) => wanted == was,
		};
		if same {
			continue;
		}
		let (useself, user, password) = match &d.mapping {
			LoginMapping::OwnCredentials => ("True", "NULL".to_owned(), "NULL".to_owned()),
			LoginMapping::NoContext => ("False", "NULL".to_owned(), "NULL".to_owned()),
			LoginMapping::Remote { user, password } => (
				"False",
				quote_string(user.trim()),
				password
					.as_ref()
					.map_or_else(|| "NULL".to_owned(), |p| secret(p.expose(), reveal)),
			),
		};
		let _ = writeln!(
			out,
			"EXEC master.dbo.sp_addlinkedsrvlogin @rmtsrvname = {server}, @useself = N'{useself}', @locallogin = {}, \
			 @rmtuser = {user}, @rmtpassword = {password};",
			local(d.local.as_deref())
		);
	}
}

/// The statements for `change`, from `current` as read (`None`: a new one). Empty when nothing changes. Call
/// [`LinkedServerChange::problems`] first.
pub fn linked_server_script(
	change: &LinkedServerChange,
	current: Option<&LinkedServer>,
	reveal: bool,
) -> Result<String, QuoteError> {
	let name = change.original.as_deref().unwrap_or(change.name.trim());
	let server = quote_string(name);
	let mut out = String::new();
	if current.is_none() {
		add_server(&mut out, &server, change.target.as_ref(), reveal);
	}
	let defaults = default_options();
	options(
		&mut out,
		&server,
		current.map_or(&defaults, |c| &c.options),
		&change.options,
	);
	// A new linked server starts with every login signing in as itself.
	let fresh = [LinkedLogin {
		local: None,
		mapping: LoginMapping::OwnCredentials,
	}];
	mappings(
		&mut out,
		&server,
		current.map_or(&fresh, |c| &c.logins),
		&change.logins,
		reveal,
	);
	if out.is_empty() {
		return Ok(out);
	}
	// The first refusal stops the rest (these can't be in a transaction); a failure after this batch added the server
	// takes it away again — only then, never a server that was there before. A refused `sp_addlinkedserver` jumps to
	// the CATCH block past its own ROLLBACK, so its transaction is ended here (never one of the user's).
	let undo = "\tIF @open = 0 AND @@TRANCOUNT > 0\n\t\tROLLBACK TRANSACTION;\n";
	Ok(if current.is_none() {
		format!(
			"DECLARE @added bit = 0, @rc int, @open int = @@TRANCOUNT;\nBEGIN TRY\n{out}END TRY\nBEGIN CATCH\n{undo}\tIF \
			 @added = 1\n\t\tEXEC master.dbo.sp_dropserver @server = {server}, @droplogins = 'droplogins';\n\tTHROW;\nEND \
			 CATCH;\n"
		)
	} else {
		format!("DECLARE @open int = @@TRANCOUNT;\nBEGIN TRY\n{out}END TRY\nBEGIN CATCH\n{undo}\tTHROW;\nEND CATCH;\n")
	})
}

/// `sp_dropserver` with its login mappings — only for a linked server (never the instance's own row or a remote
/// server).
pub fn drop_linked_server(name: &str) -> String {
	let name = quote_string(name);
	format!(
		"IF NOT EXISTS (SELECT 1 FROM sys.servers WHERE name = {name} AND is_linked = 1 AND server_id <> 0)\n\tTHROW 50000, \
		 N'There is no such linked server.', 1;\nEXEC master.dbo.sp_dropserver @server = {name}, @droplogins = 'droplogins';\n"
	)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Secret;

	use super::*;

	#[test]
	fn a_new_linked_server_with_a_remote_login_hides_its_password_in_the_script() {
		let change = LinkedServerChange {
			name: "Rem'ote".into(),
			target: Some(LinkedTarget::Provider {
				product: String::new(),
				provider: "MSOLEDBSQL".into(),
				data_source: "db.example".into(),
				location: None,
				provider_string: Some(Secret("Encrypt=mandatory".into())),
				catalog: Some("Shop".into()),
			}),
			options: LinkedOptions {
				rpc_out: true,
				..default_options()
			},
			logins: vec![LinkedLogin {
				local: None,
				mapping: LoginMapping::Remote {
					user: "app".into(),
					password: Some(Secret("it's".into())),
				},
			}],
			..LinkedServerChange::default()
		};
		let shown = linked_server_script(&change, None, false).expect("script");
		assert_eq!(
			shown,
			"DECLARE @added bit = 0, @rc int, @open int = @@TRANCOUNT;\nBEGIN TRY\nEXEC @rc = master.dbo.sp_addlinkedserver @server = N'Rem''ote', @srvproduct = N'', \
			 @provider = N'MSOLEDBSQL', @datasrc = N'db.example', @provstr = <password>, @catalog = N'Shop';\nIF @rc <> 0\n\tTHROW \
			 50000, N'SQL Server didn''t add the linked server: it may not accept this provider.', 1;\nSET @added = 1;\nEXEC master.dbo.sp_serveroption @server = N'Rem''ote', @optname = N'rpc out', @optvalue = N'true';\nEXEC \
			 master.dbo.sp_addlinkedsrvlogin @rmtsrvname = N'Rem''ote', @useself = N'False', @locallogin = NULL, @rmtuser \
			 = N'app', @rmtpassword = <password>;\nEND TRY\nBEGIN CATCH\n\tIF @open = 0 AND @@TRANCOUNT > 0\n\t\tROLLBACK \
			 TRANSACTION;\n\tIF @added = 1\n\t\tEXEC master.dbo.sp_dropserver \
			 @server = N'Rem''ote', @droplogins = 'droplogins';\n\tTHROW;\nEND CATCH;\n"
		);
		let sent = linked_server_script(&change, None, true).expect("script");
		assert!(sent.contains("@rmtpassword = N'it''s'") && sent.contains("@provstr = N'Encrypt=mandatory'"));
	}

	#[test]
	fn an_unchanged_mapping_keeps_its_stored_password() {
		let current = LinkedServer {
			name: "r".into(),
			options: default_options(),
			logins: vec![LinkedLogin {
				local: None,
				mapping: LoginMapping::Remote {
					user: "app".into(),
					password: None,
				},
			}],
			..LinkedServer::default()
		};
		let change = LinkedServerChange {
			original: Some("r".into()),
			name: "r".into(),
			options: default_options(),
			logins: current.logins.clone(),
			..LinkedServerChange::default()
		};
		assert_eq!(linked_server_script(&change, Some(&current), true).expect("script"), "");
		let none = LinkedServerChange {
			logins: vec![LinkedLogin {
				local: None,
				mapping: LoginMapping::NoContext,
			}],
			..change
		};
		assert_eq!(
			linked_server_script(&none, Some(&current), false).expect("script"),
			"DECLARE @open int = @@TRANCOUNT;\nBEGIN TRY\nEXEC master.dbo.sp_addlinkedsrvlogin @rmtsrvname = N'r', @useself = N'False', @locallogin = NULL, \
			 @rmtuser = NULL, @rmtpassword = NULL;\nEND TRY\nBEGIN CATCH\n\tIF @open = 0 AND @@TRANCOUNT > 0\n\t\tROLLBACK \
			 TRANSACTION;\n\tTHROW;\nEND CATCH;\n"
		);
	}
}
