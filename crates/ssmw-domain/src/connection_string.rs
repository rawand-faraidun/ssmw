//! ADO.NET / ODBC-style connection strings: what people paste, and what SSMS stores in `.regsrvr` files.

use std::collections::HashMap;

use crate::Secret;
use crate::connection::{ApplicationIntent, AuthMethod, ConnectionOptions, EncryptMode};

/// Splits `key=value;key='quoted;value'` into lower-cased keys.
fn parse(text: &str) -> HashMap<String, String> {
	let mut out = HashMap::new();
	let mut rest = text;
	while !rest.is_empty() {
		let Some(eq) = rest.find('=') else { break };
		let key = rest[..eq].trim().trim_start_matches(';').trim().to_ascii_lowercase();
		rest = &rest[eq + 1..];
		let trimmed = rest.trim_start();
		let (value, after) = match trimmed.chars().next() {
			Some(q @ ('\'' | '"')) => {
				let body = &trimmed[1..];
				let mut value = String::new();
				let mut chars = body.char_indices().peekable();
				let mut end = body.len();
				while let Some((i, c)) = chars.next() {
					if c == q {
						if chars.peek().is_some_and(|(_, n)| *n == q) {
							value.push(q);
							chars.next();
							continue;
						}
						end = i + 1;
						break;
					}
					value.push(c);
				}
				(value, &body[end.min(body.len())..])
			}
			_ => match trimmed.find(';') {
				Some(i) => (trimmed[..i].trim().to_owned(), &trimmed[i..]),
				None => (trimmed.trim().to_owned(), ""),
			},
		};
		if !key.is_empty() {
			out.insert(key, value);
		}
		rest = after.trim_start_matches(';');
	}
	out
}

fn truthy(v: &str) -> bool {
	matches!(
		v.trim().to_ascii_lowercase().as_str(),
		"true" | "yes" | "1" | "sspi" | "mandatory"
	)
}

/// What a connection string says about logging in and connecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
	pub server: Option<String>,
	pub auth: AuthMethod,
	/// As written. In a `.regsrvr` file it is encrypted for one Windows user, so it is of no use there.
	pub password: Option<Secret>,
	pub database: Option<String>,
	pub options: ConnectionOptions,
}

/// Reads a connection string; keywords it doesn't know are left out.
#[must_use]
pub fn interpret(text: &str) -> Parsed {
	let mut kv = parse(text);
	// Out of the plain map, so it is wiped with the rest.
	let mut secrets: Vec<Secret> = ["password", "pwd"]
		.iter()
		.filter_map(|k| kv.remove(*k))
		.map(Secret)
		.collect();
	secrets.retain(|s| !s.0.is_empty());
	let get = |keys: &[&str]| keys.iter().find_map(|k| kv.get(*k)).filter(|v| !v.is_empty()).cloned();
	let user = get(&["user id", "uid", "user"]).unwrap_or_default();
	let integrated = get(&["integrated security", "trusted_connection"]).is_some_and(|v| truthy(&v));
	let auth = match get(&["authentication"]).map(|a| a.to_ascii_lowercase().replace(' ', "")) {
		Some(a) if a == "activedirectorypassword" => AuthMethod::EntraPassword { user },
		Some(a)
			if a == "activedirectoryinteractive" || a == "activedirectorydevicecodeflow" || a == "activedirectorymfa" =>
		{
			AuthMethod::EntraInteractive {
				user_hint: Some(user).filter(|u| !u.is_empty()),
				tenant: None,
			}
		}
		Some(a) if a == "activedirectoryserviceprincipal" => AuthMethod::EntraServicePrincipal {
			client_id: user,
			tenant: String::new(),
		},
		Some(a) if a == "activedirectorymanagedidentity" || a == "activedirectorymsi" => AuthMethod::EntraManagedIdentity {
			client_id: Some(user).filter(|u| !u.is_empty()),
		},
		// A user name beside it is ignored, as everywhere else.
		_ if integrated => AuthMethod::WindowsUser,
		_ => AuthMethod::SqlServer { user },
	};
	let mut options = ConnectionOptions::default();
	if let Some(e) = get(&["encrypt"]) {
		options.encrypt = match e.to_ascii_lowercase().as_str() {
			"strict" => EncryptMode::Strict,
			"false" | "no" | "optional" => EncryptMode::Optional,
			_ => EncryptMode::Mandatory,
		};
	}
	options.trust_server_certificate =
		get(&["trust server certificate", "trustservercertificate"]).is_some_and(|v| truthy(&v));
	options.host_name_in_certificate = get(&["host name in certificate", "hostnameincertificate"]);
	if let Some(t) = get(&["connect timeout", "connection timeout", "timeout"]).and_then(|t| t.parse().ok()) {
		options.connect_timeout_secs = t;
	}
	if let Some(app) = get(&["application name", "app"]) {
		options.application_name = app;
	}
	if get(&["application intent", "applicationintent"]).is_some_and(|v| v.eq_ignore_ascii_case("readonly")) {
		options.application_intent = ApplicationIntent::ReadOnly;
	}
	options.multi_subnet_failover = get(&["multi subnet failover", "multisubnetfailover"]).is_some_and(|v| truthy(&v));
	Parsed {
		server: get(&["data source", "server", "address"]),
		auth,
		password: secrets.into_iter().next(),
		database: get(&["initial catalog", "database"]),
		options,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_quotes_and_case() {
		let kv = parse("Data Source=sql01,1433;User ID='o''brien;x';Initial Catalog=Sales;Encrypt=True");
		assert_eq!(kv["data source"], "sql01,1433");
		assert_eq!(kv["user id"], "o'brien;x");
		assert_eq!(kv["initial catalog"], "Sales");
	}

	#[test]
	fn interprets_auth_and_options() {
		let p = interpret(
			"data source=prod;user id=app;initial catalog=Orders;encrypt=Strict;trust server certificate=True;\
			 application intent=ReadOnly;multi subnet failover=True;connect timeout=30;application name=\"My App\"",
		);
		assert_eq!(p.server.as_deref(), Some("prod"));
		assert_eq!(p.auth, AuthMethod::SqlServer { user: "app".into() });
		assert_eq!(p.database.as_deref(), Some("Orders"));
		assert_eq!(p.password, None);
		assert_eq!(
			interpret("server=x;uid=a;pwd='p;w'").password,
			Some(Secret("p;w".into()))
		);
		assert_eq!(p.options.encrypt, EncryptMode::Strict);
		assert!(p.options.trust_server_certificate && p.options.multi_subnet_failover);
		assert_eq!(p.options.application_intent, ApplicationIntent::ReadOnly);
		assert_eq!(p.options.connect_timeout_secs, 30);
		assert_eq!(p.options.application_name, "My App");

		assert!(matches!(
			interpret("server=x;integrated security=SSPI").auth,
			AuthMethod::WindowsUser
		));
		assert_eq!(
			interpret("server=x;authentication=Active Directory Password;user id=a@b.c").auth,
			AuthMethod::EntraPassword { user: "a@b.c".into() }
		);
	}
}
