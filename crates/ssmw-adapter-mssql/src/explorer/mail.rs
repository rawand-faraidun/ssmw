//! Database Mail: the page's data, and saving an account (the msdb calls from `ssmw_scripting::mail`, with the SMTP
//! password, sent as a plain batch and wiped afterwards).

use ssmw_application::ports::SqlSession;
use ssmw_application::{Error, Result};
use ssmw_domain::mail::{
	MailAccount, MailAccountChange, MailAuth, MailForm, MailItem, MailLogEntry, MailParameter, MailProfile,
};

use super::Row;
use super::security::scrub;

pub(super) async fn mail_form(session: &mut dyn SqlSession) -> Result<MailForm> {
	let sets = session
		.query(include_str!("../../sql/server/mail_form.sql"), &[], 5_000)
		.await?;
	let rows = |i: usize| {
		sets
			.get(i)
			.into_iter()
			.flat_map(|rows| rows.rows.iter().map(move |r| Row(rows, r)))
	};
	let text = |r: &Row<'_>, name: &str| r.text(name).unwrap_or_default();
	let head = rows(0).next();
	let accounts = rows(1)
		.map(|r| MailAccount {
			id: super::int32(r, "account_id").unwrap_or_default(),
			name: text(&r, "name"),
			description: text(&r, "description"),
			email: text(&r, "email_address"),
			display_name: text(&r, "display_name"),
			reply_to: text(&r, "replyto_address"),
			server: text(&r, "servername"),
			port: super::int32(r, "port").unwrap_or(25),
			ssl: r.flag("enable_ssl"),
			auth: match r.text("username") {
				Some(user) => MailAuth::Basic { user },
				None if r.flag("use_default_credentials") => MailAuth::Windows,
				None => MailAuth::Anonymous,
			},
		})
		.collect();
	let mut profiles: Vec<MailProfile> = rows(2)
		.map(|r| MailProfile {
			id: super::int32(r, "profile_id").unwrap_or_default(),
			name: text(&r, "name"),
			description: text(&r, "description"),
			accounts: Vec::new(),
			public: r.flag("is_public"),
			default: r.flag("is_default"),
		})
		.collect();
	for r in rows(3) {
		let id = super::int32(r, "profile_id");
		if let Some(p) = profiles.iter_mut().find(|p| Some(p.id) == id) {
			p.accounts.push(text(&r, "account"));
		}
	}
	Ok(MailForm {
		available: head.is_some_and(|h| h.flag("available")),
		enabled: head.is_some_and(|h| h.flag("enabled")),
		started: head.is_some_and(|h| h.flag("started")),
		accounts,
		profiles,
		parameters: rows(4)
			.map(|r| MailParameter {
				name: text(&r, "paramname"),
				value: text(&r, "paramvalue"),
				description: text(&r, "description"),
			})
			.collect(),
		items: rows(5)
			.map(|r| MailItem {
				id: super::int32(r, "mailitem_id").unwrap_or_default(),
				profile: text(&r, "profile"),
				recipients: text(&r, "recipients"),
				subject: text(&r, "subject"),
				status: text(&r, "sent_status"),
				requested: text(&r, "requested"),
				sent: r.text("sent"),
			})
			.collect(),
		log: rows(6)
			.map(|r| MailLogEntry {
				id: super::int32(r, "log_id").unwrap_or_default(),
				kind: text(&r, "event_type"),
				time: text(&r, "logged"),
				description: text(&r, "description"),
				item: super::int32(r, "mailitem_id"),
			})
			.collect(),
		// The form is read only by sysadmins (it refuses everyone else).
		can_change: head.is_some(),
	})
}

/// Adds an account, or changes one from how it is now (read again here). The password goes in a plain batch, never
/// as a parameter.
pub(super) async fn save_mail_account(
	session: &mut dyn SqlSession,
	change: &MailAccountChange,
	seen: Option<&MailAccount>,
) -> Result<()> {
	let form = mail_form(session).await?;
	// By its exact name first: a case-sensitive server can have both `Ops` and `ops`.
	let find = |name: &str| {
		let name = name.trim();
		let accounts = &form.accounts;
		accounts
			.iter()
			.find(|a| a.name == name)
			.or_else(|| accounts.iter().find(|a| a.name.eq_ignore_ascii_case(name)))
	};
	let current = match change.original.as_deref() {
		Some(original) => {
			let Some(current) = find(original) else {
				return Err(Error::NotFound);
			};
			if seen.is_some_and(|s| s != current) {
				return Err(Error::Conflict(
					"The account changed since this page loaded it: reload it and make the change again.".into(),
				));
			}
			Some(current)
		}
		None => None,
	};
	let renamed_onto = find(&change.account.name).filter(|a| current.is_none_or(|c| c.id != a.id));
	if renamed_onto.is_some() {
		return Err(Error::Conflict("Another account has this name.".into()));
	}
	// A new user name needs its password: SQL Server keeps the old one only for the old user.
	if let MailAuth::Basic { user } = &change.account.auth
		&& change.password.is_none()
		&& !current.is_some_and(|c| matches!(&c.auth, MailAuth::Basic { user: was } if was == user.trim()))
	{
		return Err(Error::Invalid(format!("Give the password for {}.", user.trim())));
	}
	let statement = zeroize::Zeroizing::new(ssmw_scripting::mail::mail_account_script(change, current, true));
	if statement.is_empty() {
		return Ok(());
	}
	let batch = statement.trim_end().trim_end_matches("GO").trim_end();
	let result = session.query(batch, &[], 0).await;
	result
		.map(|_| ())
		.map_err(|e| scrub(e, change.password.as_ref().map(ssmw_domain::Secret::expose)))
}
