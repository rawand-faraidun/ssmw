//! Linked servers: what the Linked Server page shows and changes — the remote server and its provider, the server
//! options, and how local logins sign in there. A remote password travels as a [`Secret`] and is sent only in a
//! server-side batch, never through a query window (and a provider string that holds one is never shown back).

use serde::{Deserialize, Serialize};

use crate::Secret;

/// The server options `sp_serveroption` sets.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent server options")]
pub struct LinkedOptions {
	/// `rpc`: the remote server may call procedures here.
	pub rpc: bool,
	/// `rpc out`: procedures there may be called from here (`EXEC … AT`).
	pub rpc_out: bool,
	/// `data access`: queries may read it (four-part names, `OPENQUERY`).
	pub data_access: bool,
	pub collation_compatible: bool,
	pub use_remote_collation: bool,
	pub collation_name: Option<String>,
	/// Seconds; 0: the server's default.
	pub connect_timeout: i32,
	/// Seconds; 0: the server's default.
	pub query_timeout: i32,
	pub lazy_schema_validation: bool,
	/// `remote proc transaction promotion`: a remote call in a local transaction becomes a distributed one.
	pub promotion: bool,
}

/// How a local login signs in on the linked server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoginMapping {
	/// With its own credentials (`@useself = 'True'`).
	OwnCredentials,
	/// As a remote login, with a password (`None`: the one stored stays — only for a mapping read back).
	Remote { user: String, password: Option<Secret> },
	/// Without a security context (`@useself = 'False'`, no remote user).
	NoContext,
}

/// A login's mapping as read: the local login (`None`: every other login) and how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedLogin {
	pub local: Option<String>,
	pub mapping: LoginMapping,
}

/// A linked server as read.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LinkedServer {
	pub name: String,
	/// `SQL Server` for one linked by its network name; else what was given.
	pub product: String,
	pub provider: String,
	pub data_source: Option<String>,
	pub location: Option<String>,
	/// `None` too when it holds a password (it isn't shown back).
	pub provider_string: Option<String>,
	/// The provider string had a password, left out.
	pub provider_string_hidden: bool,
	pub catalog: Option<String>,
	pub options: LinkedOptions,
	pub logins: Vec<LinkedLogin>,
}

/// What the Linked Server page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent facts and permissions")]
pub struct LinkedServerForm {
	/// `None`: a new one.
	pub server: Option<LinkedServer>,
	/// Providers it may use, the one to start with first (only SQL Server's own on Linux).
	pub providers: Vec<String>,
	/// Local logins that can be mapped.
	pub logins: Vec<String>,
	pub linux: bool,
	pub managed_instance: bool,
	/// `ALTER ANY LINKED SERVER`.
	pub can_alter: bool,
	/// `ALTER ANY LOGIN`: login mappings can be changed.
	pub can_map: bool,
	/// The name asked for is already a server here (the instance itself, a remote server or a linked one).
	pub name_taken: bool,
	/// `remote proc transaction promotion` can be on: SQL Server 2017 for Linux refuses it (error 7224).
	pub can_promote: bool,
}

/// How the linked server is reached (only for a new one: changing it means dropping and making it again).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkedTarget {
	/// Another SQL Server, named by its network name (the linked server's name is that name).
	SqlServer,
	/// Through a provider.
	Provider {
		product: String,
		provider: String,
		data_source: String,
		location: Option<String>,
		/// May hold a password: travels as a secret.
		provider_string: Option<Secret>,
		catalog: Option<String>,
	},
}

/// A new linked server, or changes to one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LinkedServerChange {
	/// Its name now (`None`: a new one).
	pub original: Option<String>,
	pub name: String,
	/// A new one's target.
	pub target: Option<LinkedTarget>,
	pub options: LinkedOptions,
	/// Every mapping as it should be: ones not listed are dropped. `None` local: every other login.
	pub logins: Vec<LinkedLogin>,
}

impl LinkedServerChange {
	/// What has to be fixed before it can be saved.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let name = self.name.trim();
		if name.is_empty() {
			out.push("Give the linked server's name.".to_owned());
		} else if name.chars().count() > 128 || name.chars().any(char::is_control) {
			out.push("A linked server's name has at most 128 characters.".to_owned());
		}
		if self.original.is_none() && self.target.is_none() {
			out.push("Say how the linked server is reached.".to_owned());
		}
		let shared = |t: &str| reaches_a_share(t);
		if (self.original.is_none() && matches!(self.target, Some(LinkedTarget::SqlServer)) && shared(name))
			|| matches!(&self.target, Some(LinkedTarget::Provider { data_source, location, .. })
				if shared(data_source) || location.as_deref().is_some_and(shared))
		{
			out.push("A linked server can't point at a share or named pipe (\\\\host, //host, np:).".to_owned());
		}
		if let Some(LinkedTarget::Provider {
			provider_string: Some(p),
			..
		}) = &self.target
		{
			if p.expose().chars().count() > 4000 {
				out.push("A provider string has at most 4000 characters.".to_owned());
			}
			if p.expose().chars().any(char::is_control) {
				out.push("A provider string can't hold control characters.".to_owned());
			}
		}
		if self.options.collation_compatible && self.options.collation_name.is_some() {
			out.push("Collation compatible and a collation name can't go together: pick one.".to_owned());
		}
		if let Some(LinkedTarget::Provider {
			provider, data_source, ..
		}) = &self.target
		{
			if provider.trim().is_empty() {
				out.push("Pick the provider.".to_owned());
			}
			if data_source.trim().is_empty() {
				out.push("Give the data source (the remote server).".to_owned());
			}
		}
		if self.options.connect_timeout < 0 || self.options.query_timeout < 0 {
			out.push("Timeouts can't be negative.".to_owned());
		}
		if self
			.options
			.collation_name
			.as_deref()
			.is_some_and(|c| !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
		{
			out.push("A collation name has letters, digits and underscores only.".to_owned());
		}
		let mut locals: Vec<&Option<String>> = self.logins.iter().map(|l| &l.local).collect();
		locals.sort();
		if locals.windows(2).any(|w| w[0] == w[1]) {
			out.push("A login is mapped once.".to_owned());
		}
		for l in &self.logins {
			if let LoginMapping::Remote { user, password } = &l.mapping {
				if user.trim().is_empty() {
					out.push("A remote login needs its name.".to_owned());
				}
				if password.as_ref().is_some_and(|p| p.expose().chars().count() > 128) {
					out.push("A remote password has at most 128 characters.".to_owned());
				}
				if user.chars().any(char::is_control)
					|| password
						.as_ref()
						.is_some_and(|p| p.expose().chars().any(char::is_control))
				{
					out.push("A remote login and password can't hold control characters.".to_owned());
				}
			}
		}
		out
	}
}

/// Provider string keys known to hold nothing secret; anything else may (passwords, tokens, keys, secrets).
const HARMLESS_KEYS: [&str; 17] = [
	"encrypt",
	"trustservercertificate",
	"hostnameincertificate",
	"servercertificate",
	"server",
	"data source",
	"address",
	"addr",
	"network address",
	"database",
	"initial catalog",
	"app",
	"application name",
	"applicationintent",
	"multisubnetfailover",
	"connect timeout",
	"packet size",
];

/// A provider string to show back: `None` when any of its keys isn't one known to be harmless (it may hold a
/// password, token or key).
pub fn without_password(provider_string: &str) -> Option<String> {
	let harmless = provider_string.split(';').filter(|p| !p.trim().is_empty()).all(|part| {
		part
			.split_once('=')
			.is_some_and(|(k, _)| HARMLESS_KEYS.contains(&k.trim().to_lowercase().as_str()))
	});
	harmless.then(|| provider_string.to_owned())
}

/// The values of a provider string's keys that aren't known to be harmless: what an error must not quote.
pub fn secret_values(provider_string: &str) -> Vec<String> {
	provider_string
		.split(';')
		.filter_map(|part| part.split_once('='))
		.filter(|(k, _)| !HARMLESS_KEYS.contains(&k.trim().to_lowercase().as_str()))
		.map(|(_, v)| v.trim().to_owned())
		.filter(|v| v.chars().count() >= 3)
		.collect()
}

/// A path to another machine over SMB or named pipes: SQL Server's service account would sign in there.
fn reaches_a_share(text: &str) -> bool {
	let t = text.trim().to_lowercase();
	t.starts_with("\\\\") || t.starts_with("//") || t.starts_with("np:")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_provider_string_with_a_password_is_not_shown_back() {
		assert_eq!(
			without_password("Encrypt=yes;TrustServerCertificate=no").as_deref(),
			Some("Encrypt=yes;TrustServerCertificate=no")
		);
		assert_eq!(without_password("Server=x;PWD=s3cret"), None);
		assert_eq!(without_password("Password = a;b"), None);
		assert_eq!(
			without_password("Server=x;AccessToken=eyJ0"),
			None,
			"anything not known harmless"
		);
		assert_eq!(secret_values("Server=x;PWD=s3cret;Encrypt=yes"), ["s3cret"]);
	}

	#[test]
	fn mappings_are_checked() {
		let change = LinkedServerChange {
			name: "remote".into(),
			target: Some(LinkedTarget::SqlServer),
			logins: vec![
				LinkedLogin {
					local: None,
					mapping: LoginMapping::NoContext,
				},
				LinkedLogin {
					local: None,
					mapping: LoginMapping::OwnCredentials,
				},
			],
			..LinkedServerChange::default()
		};
		assert_eq!(change.problems(), ["A login is mapped once."]);
	}
}
