//! Database Mail: what the Database Mail page shows and changes — whether it is on, its accounts (the SMTP servers it
//! sends through), its profiles (accounts in the order they are tried), its system parameters and what it sent. An
//! account's SMTP password travels as a [`Secret`] and is sent only in a server-side batch, never through a query
//! window.

use serde::{Deserialize, Serialize};

use crate::Secret;

/// How an account signs in to its SMTP server.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MailAuth {
	/// Without signing in.
	#[default]
	Anonymous,
	/// As SQL Server's service account (`use_default_credentials`).
	Windows,
	/// With a user name and password (kept in a credential by SQL Server).
	Basic { user: String },
}

/// An account as read.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MailAccount {
	/// 0: a new one.
	pub id: i32,
	pub name: String,
	pub description: String,
	/// The sender's address.
	pub email: String,
	pub display_name: String,
	pub reply_to: String,
	/// The SMTP server.
	pub server: String,
	pub port: i32,
	pub ssl: bool,
	pub auth: MailAuth,
}

impl MailAccount {
	/// A new account's defaults (port 25, no sign-in).
	pub fn new() -> Self {
		Self {
			port: 25,
			..Self::default()
		}
	}
}

/// A profile: the accounts it tries, in order, and whether every msdb user may send with it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MailProfile {
	/// 0: a new one.
	pub id: i32,
	pub name: String,
	pub description: String,
	/// Account names, first tried first.
	pub accounts: Vec<String>,
	/// Public: any user of msdb in `DatabaseMailUserRole` may use it.
	pub public: bool,
	/// The default public profile (used when a sender names none).
	pub default: bool,
}

/// A system parameter (`sysmail_configure_sp`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MailParameter {
	pub name: String,
	pub value: String,
	pub description: String,
}

/// A message Database Mail was given.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MailItem {
	pub id: i32,
	pub profile: String,
	pub recipients: String,
	pub subject: String,
	/// `sent`, `unsent`, `retrying` or `failed`.
	pub status: String,
	/// When it was asked for (server time).
	pub requested: String,
	pub sent: Option<String>,
}

/// A line of Database Mail's own log.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MailLogEntry {
	pub id: i32,
	/// `error`, `warning`, `information`, …
	pub kind: String,
	pub time: String,
	pub description: String,
	/// The message it is about, if any.
	pub item: Option<i32>,
}

/// What the Database Mail page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent facts and permissions")]
pub struct MailForm {
	/// Express has no Database Mail.
	pub available: bool,
	/// `Database Mail XPs` is on.
	pub enabled: bool,
	/// Its queue is taking messages (`sysmail_start_sp`).
	pub started: bool,
	pub accounts: Vec<MailAccount>,
	pub profiles: Vec<MailProfile>,
	pub parameters: Vec<MailParameter>,
	/// The latest messages, newest first.
	pub items: Vec<MailItem>,
	/// The latest log lines, newest first.
	pub log: Vec<MailLogEntry>,
	/// sysadmin: accounts, profiles and parameters can be changed.
	pub can_change: bool,
}

/// A new account, or changes to one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MailAccountChange {
	/// Its name now (`None`: a new one).
	pub original: Option<String>,
	pub account: MailAccount,
	/// The SMTP password (`None`: the one stored stays; only for an account that signs in as the same user).
	pub password: Option<Secret>,
}

/// An address list as `sp_send_dbmail` takes it: addresses split by `;`.
fn addresses_fit(text: &str) -> bool {
	text
		.split(';')
		.map(str::trim)
		.filter(|a| !a.is_empty())
		.all(|a| a.contains('@') && !a.chars().any(|c| c.is_whitespace() || c == ','))
}

fn too_long(text: &str, most: usize) -> bool {
	text.encode_utf16().count() > most
}

impl MailAccountChange {
	/// What has to be fixed before it can be saved.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let a = &self.account;
		if a.name.trim().is_empty() {
			out.push("Give the account a name.".to_owned());
		} else if too_long(a.name.trim(), 128) {
			out.push("An account's name has at most 128 characters.".to_owned());
		}
		if a.email.trim().is_empty() {
			out.push("Give the e-mail address it sends from.".to_owned());
		} else if !addresses_fit(&a.email) || a.email.contains(';') {
			out.push("The e-mail address doesn't look like one.".to_owned());
		}
		if !a.reply_to.trim().is_empty() && (!addresses_fit(&a.reply_to) || a.reply_to.contains(';')) {
			out.push("The reply-to address doesn't look like one.".to_owned());
		}
		if a.server.trim().is_empty() {
			out.push("Give the SMTP server.".to_owned());
		}
		if !(1..=65535).contains(&a.port) {
			out.push("The port is a number from 1 to 65535.".to_owned());
		}
		if [&a.email, &a.display_name, &a.reply_to]
			.iter()
			.any(|t| too_long(t, 128))
			|| too_long(&a.server, 128)
			|| too_long(&a.description, 256)
		{
			out.push("A field is longer than SQL Server keeps.".to_owned());
		}
		if let MailAuth::Basic { user } = &a.auth {
			if user.trim().is_empty() {
				out.push("Give the user name it signs in with.".to_owned());
			} else if too_long(user.trim(), 128) {
				out.push("A user name has at most 128 characters.".to_owned());
			}
			if self.original.is_none() && self.password.is_none() {
				out.push("Give the password it signs in with.".to_owned());
			}
		}
		if let Some(p) = &self.password {
			if too_long(p.expose(), 128) {
				out.push("A password has at most 128 characters.".to_owned());
			}
			if p.expose().trim() != p.expose() {
				out.push("A password can't start or end with a space: Database Mail leaves it out.".to_owned());
			}
			if p.expose().chars().any(char::is_control) {
				out.push("A password can't have line breaks or control characters.".to_owned());
			}
		}
		let user = match &a.auth {
			MailAuth::Basic { user } => user.as_str(),
			_ => "",
		};
		if [a.name.as_str(), &a.email, &a.display_name, &a.reply_to, &a.server, user]
			.iter()
			.any(|t| t.trim().chars().any(char::is_control))
		{
			out.push("A field has a line break or a control character.".to_owned());
		}
		out
	}
}

impl MailProfile {
	/// What has to be fixed before it can be saved (`others`: the other profiles' names).
	pub fn problems(&self, others: &[&str]) -> Vec<String> {
		let mut out = Vec::new();
		let name = self.name.trim();
		if name.is_empty() {
			out.push("Give the profile a name.".to_owned());
		} else if too_long(name, 128) {
			out.push("A profile's name has at most 128 characters.".to_owned());
		} else if others.iter().any(|o| o.trim().eq_ignore_ascii_case(name)) {
			out.push("Another profile has this name.".to_owned());
		} else if name.chars().any(char::is_control) {
			out.push("A name can't have line breaks or control characters.".to_owned());
		}
		if too_long(&self.description, 256) {
			out.push("A description has at most 256 characters.".to_owned());
		}
		if self.default && !self.public {
			out.push("Only a public profile can be the default.".to_owned());
		}
		out
	}
}

/// What has to be fixed in the system parameters before they can be saved: a number stays one (SQL Server keeps any
/// text it is given, and cuts a long one).
pub fn parameter_problems(before: &[MailParameter], after: &[MailParameter]) -> Vec<String> {
	let number = |v: &str| v.trim().parse::<u64>().is_ok();
	let mut out = Vec::new();
	for p in after {
		let name = &p.name;
		if before.iter().any(|b| b.name == *name && number(&b.value)) && !number(&p.value) {
			out.push(format!("{name} is a whole number."));
		}
		if too_long(p.value.trim(), 256) {
			out.push(format!("{name} has at most 256 characters."));
		}
	}
	out
}

/// A test message's recipients look like addresses.
pub fn recipients_fit(text: &str) -> bool {
	!text.trim().is_empty() && addresses_fit(text)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_account_needs_its_address_server_and_sign_in() {
		let mut c = MailAccountChange {
			account: MailAccount::new(),
			..MailAccountChange::default()
		};
		assert_eq!(c.problems().len(), 3, "{:?}", c.problems());
		c.account.name = "ops".into();
		c.account.email = "sql@example.com".into();
		c.account.server = "smtp.example.com".into();
		assert_eq!(c.problems(), Vec::<String>::new());
		c.account.auth = MailAuth::Basic { user: "sql".into() };
		assert_eq!(c.problems(), vec!["Give the password it signs in with.".to_owned()]);
		c.original = Some("ops".into());
		assert!(c.problems().is_empty(), "the stored one stays");
		c.account.email = "a@b; c@d".into();
		c.account.port = 0;
		assert_eq!(c.problems().len(), 2);
		c.account.email = "a@b".into();
		c.account.port = 25;
		c.password = Some(Secret("one\ntwo".into()));
		c.account.auth = MailAuth::Basic { user: "s\tql".into() };
		assert_eq!(c.problems().len(), 2, "{:?}", c.problems());
	}

	#[test]
	fn profiles_and_recipients() {
		let mut p = MailProfile {
			name: "Ops".into(),
			default: true,
			..MailProfile::default()
		};
		assert_eq!(p.problems(&["ops"]).len(), 2);
		p.public = true;
		assert_eq!(p.problems(&["other"]), Vec::<String>::new());
		assert!(recipients_fit("a@b.c; d@e.f"));
		assert!(!recipients_fit("a@b.c, d@e.f"));
		assert!(!recipients_fit(" "));
	}

	#[test]
	fn a_numeric_parameter_stays_a_number() {
		let p = |name: &str, value: &str| MailParameter {
			name: name.into(),
			value: value.into(),
			description: String::new(),
		};
		let before = [p("AccountRetryDelay", "60"), p("ProhibitedExtensions", "exe")];
		assert_eq!(parameter_problems(&before, &before), Vec::<String>::new());
		let after = [
			p("AccountRetryDelay", "soon"),
			p("ProhibitedExtensions", &"x,".repeat(200)),
		];
		assert_eq!(parameter_problems(&before, &after).len(), 2);
	}
}
