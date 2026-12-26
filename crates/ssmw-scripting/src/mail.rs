//! Database Mail: turning it on, starting / stopping its queue, and the msdb calls for an account, a profile or the
//! system parameters — each in one transaction, so a refused call takes back the ones before it. An account's SMTP
//! password is written only when the batch runs on the server (`reveal`); the script a user sees has `<password>` in
//! its place, which isn't a literal, so it doesn't run as it is.

use ssmw_domain::Secret;
use ssmw_domain::mail::{MailAccount, MailAccountChange, MailAuth, MailParameter, MailProfile};
use ssmw_tsql::quote_string;

use crate::agent_objects::{Calls, bit, text};
use crate::linked::PASSWORD_PLACEHOLDER;

/// Turns on `Database Mail XPs` (an advanced option: shown just for this, then hidden again if it was).
pub fn mail_enable_script() -> String {
	"DECLARE @advanced int = (SELECT CAST(value_in_use AS int) FROM sys.configurations WHERE name = N'show advanced \
	 options');\nIF @advanced = 0\nBEGIN\n\tEXEC sys.sp_configure N'show advanced options', 1;\n\tRECONFIGURE;\nEND;\nEXEC \
	 sys.sp_configure N'Database Mail XPs', 1;\nRECONFIGURE;\nIF @advanced = 0\nBEGIN\n\tEXEC sys.sp_configure N'show \
	 advanced options', 0;\n\tRECONFIGURE;\nEND;\nGO\n"
		.to_owned()
}

/// Starts or stops Database Mail's queue (stopped, messages wait in it).
pub fn mail_state_script(start: bool) -> String {
	format!(
		"EXEC msdb.dbo.sysmail_{}_sp;\nGO\n",
		if start { "start" } else { "stop" }
	)
}

fn password(secret: Option<&Secret>, reveal: bool) -> String {
	match secret {
		Some(s) if reveal => quote_string(s.expose()),
		_ => PASSWORD_PLACEHOLDER.to_owned(),
	}
}

/// A new account, or what changed in one (`current`: as read). `sysmail_update_account_sp` takes every value; the
/// password stays when none is given and it signs in as the same user. Empty when nothing changes.
pub fn mail_account_script(change: &MailAccountChange, current: Option<&MailAccount>, reveal: bool) -> String {
	let a = &change.account;
	if current.is_some_and(|c| {
		let mut same = a.clone();
		same.id = c.id;
		same.name = same.name.trim().to_owned();
		same == *c && change.password.is_none()
	}) {
		return String::new();
	}
	let mut params: Vec<(&str, String)> = Vec::new();
	if let Some(c) = current {
		params.push(("account_id", c.id.to_string()));
	}
	params.extend([
		("account_name", text(&a.name)),
		("email_address", text(&a.email)),
		("display_name", text(&a.display_name)),
		("replyto_address", text(&a.reply_to)),
		("description", quote_string(&a.description)),
		("mailserver_name", text(&a.server)),
		("port", a.port.to_string()),
		("enable_ssl", bit(a.ssl)),
		("use_default_credentials", bit(a.auth == MailAuth::Windows)),
	]);
	if let MailAuth::Basic { user } = &a.auth {
		let same_user = current.is_some_and(|c| matches!(&c.auth, MailAuth::Basic { user: was } if was == user.trim()));
		if change.password.is_none() && same_user {
			params.push(("no_credential_change", "1".to_owned()));
		} else {
			params.push(("username", text(user)));
			params.push(("password", password(change.password.as_ref(), reveal)));
		}
	}
	let mut calls = Calls::new();
	calls.call(
		if current.is_some() {
			"sysmail_update_account_sp"
		} else {
			"sysmail_add_account_sp"
		},
		&params,
	);
	calls.finish("")
}

/// Deletes an account (the profiles that used it go on with their other accounts).
pub fn mail_drop_account_script(name: &str) -> String {
	format!(
		"EXEC msdb.dbo.sysmail_delete_account_sp @account_name = {};\nGO\n",
		quote_string(name)
	)
}

/// A new profile, or what changed in one: its name and description, its accounts and their order, and whether it is
/// public (and the default). Empty when nothing changes.
pub fn mail_profile_script(before: Option<&MailProfile>, after: &MailProfile) -> String {
	let mut calls = Calls::new();
	let name = text(&after.name);
	match before {
		None => calls.call(
			"sysmail_add_profile_sp",
			&[
				("profile_name", name.clone()),
				("description", quote_string(&after.description)),
			],
		),
		Some(b) if b.name != after.name.trim() || b.description != after.description => calls.call(
			"sysmail_update_profile_sp",
			&[
				("profile_id", b.id.to_string()),
				("profile_name", name.clone()),
				("description", quote_string(&after.description)),
			],
		),
		Some(_) => {}
	}
	let was: &[String] = before.map_or(&[], |b| &b.accounts);
	for gone in was.iter().filter(|a| !after.accounts.contains(a)) {
		calls.call(
			"sysmail_delete_profileaccount_sp",
			&[("profile_name", name.clone()), ("account_name", quote_string(gone))],
		);
	}
	// The stored numbers may have gaps or start anywhere: once the list changes, every kept account gets its place,
	// then new ones come in.
	if was != after.accounts {
		for (i, a) in after.accounts.iter().enumerate().filter(|(_, a)| was.contains(a)) {
			calls.call(
				"sysmail_update_profileaccount_sp",
				&[
					("profile_name", name.clone()),
					("account_name", quote_string(a)),
					("sequence_number", (i + 1).to_string()),
				],
			);
		}
	}
	for (i, a) in after.accounts.iter().enumerate() {
		if !was.contains(a) {
			calls.call(
				"sysmail_add_profileaccount_sp",
				&[
					("profile_name", name.clone()),
					("account_name", quote_string(a)),
					("sequence_number", (i + 1).to_string()),
				],
			);
		}
	}
	let (public, default) = before.map_or((false, false), |b| (b.public, b.default));
	let public_call = |procedure: &str, calls: &mut Calls, with_default: bool| {
		let mut params = vec![
			("principal_name", "N'public'".to_owned()),
			("profile_name", name.clone()),
		];
		if with_default {
			params.push(("is_default", bit(after.default)));
		}
		calls.call(procedure, &params);
	};
	match (public, after.public) {
		(false, true) => public_call("sysmail_add_principalprofile_sp", &mut calls, true),
		(true, false) => public_call("sysmail_delete_principalprofile_sp", &mut calls, false),
		(true, true) if default != after.default => {
			public_call("sysmail_update_principalprofile_sp", &mut calls, true);
		}
		_ => {}
	}
	calls.finish("")
}

/// Deletes a profile (messages waiting for it are not sent).
pub fn mail_drop_profile_script(name: &str) -> String {
	format!(
		"EXEC msdb.dbo.sysmail_delete_profile_sp @profile_name = {};\nGO\n",
		quote_string(name)
	)
}

/// The system parameters that changed. Empty when none did.
pub fn mail_parameters_script(before: &[MailParameter], after: &[MailParameter]) -> String {
	let mut calls = Calls::new();
	for p in after {
		if before.iter().any(|b| b.name == p.name && b.value != p.value.trim()) {
			calls.call(
				"sysmail_configure_sp",
				&[
					("parameter_name", quote_string(&p.name)),
					("parameter_value", text(&p.value)),
				],
			);
		}
	}
	calls.finish("")
}

/// A test message through a profile.
pub fn mail_test_script(profile: &str, recipients: &str, subject: &str, body: &str) -> String {
	format!(
		"EXEC msdb.dbo.sp_send_dbmail @profile_name = {}, @recipients = {}, @subject = {}, @body = {};\nGO\n",
		quote_string(profile),
		text(recipients),
		quote_string(subject),
		quote_string(body)
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn account() -> MailAccount {
		MailAccount {
			id: 3,
			name: "ops".into(),
			email: "sql@example.com".into(),
			server: "smtp.example.com".into(),
			port: 587,
			ssl: true,
			auth: MailAuth::Basic { user: "sql".into() },
			..MailAccount::default()
		}
	}

	#[test]
	fn an_account_keeps_its_password_unless_one_is_given() {
		let before = account();
		let mut change = MailAccountChange {
			original: Some("ops".into()),
			account: before.clone(),
			password: None,
		};
		assert_eq!(mail_account_script(&change, Some(&before), false), "");
		change.account.port = 25;
		let script = mail_account_script(&change, Some(&before), false);
		assert!(
			script.contains("EXEC @rc = msdb.dbo.sysmail_update_account_sp @account_id = 3,"),
			"{script}"
		);
		assert!(script.contains("@no_credential_change = 1;"), "{script}");
		change.password = Some(Secret("it's".into()));
		let shown = mail_account_script(&change, Some(&before), false);
		assert!(
			shown.contains("@username = N'sql',\n\t\t@password = <password>;"),
			"{shown}"
		);
		let sent = mail_account_script(&change, Some(&before), true);
		assert!(sent.contains("@password = N'it''s';"), "{sent}");
		change.account.auth = MailAuth::Anonymous;
		let anonymous = mail_account_script(&change, Some(&before), true);
		assert!(
			!anonymous.contains("@username") && !anonymous.contains("@password"),
			"{anonymous}"
		);
	}

	#[test]
	fn a_new_account_is_added_with_its_sign_in() {
		let mut a = account();
		a.id = 0;
		a.auth = MailAuth::Windows;
		let change = MailAccountChange {
			account: a,
			..MailAccountChange::default()
		};
		let script = mail_account_script(&change, None, false);
		assert!(
			script.contains("msdb.dbo.sysmail_add_account_sp @account_name = N'ops'"),
			"{script}"
		);
		assert!(script.contains("@use_default_credentials = 1;"), "{script}");
		assert!(!script.contains("account_id"));
	}

	#[test]
	fn a_profile_changes_its_accounts_order_and_publicity() {
		let before = MailProfile {
			id: 1,
			name: "Ops".into(),
			accounts: vec!["a".into(), "b".into(), "c".into()],
			..MailProfile::default()
		};
		assert_eq!(mail_profile_script(Some(&before), &before), "");
		let after = MailProfile {
			accounts: vec!["c".into(), "d".into(), "a".into()],
			public: true,
			default: true,
			..before.clone()
		};
		let script = mail_profile_script(Some(&before), &after);
		let at = |s: &str| script.find(s).unwrap_or_else(|| panic!("{s} missing: {script}"));
		at("sysmail_delete_profileaccount_sp @profile_name = N'Ops',\n\t\t@account_name = N'b'");
		assert!(at("@account_name = N'c',\n\t\t@sequence_number = 1") < at("sysmail_add_profileaccount_sp"));
		at("@account_name = N'd',\n\t\t@sequence_number = 2");
		at(
			"sysmail_add_principalprofile_sp @principal_name = N'public',\n\t\t@profile_name = N'Ops',\n\t\t@is_default = 1",
		);
		assert!(!script.contains("sysmail_update_profile_sp"));
		// One more at the end: the kept ones are numbered too (they may have been 10, 20, 30).
		let mut longer = before.clone();
		longer.accounts.push("d".into());
		let script = mail_profile_script(Some(&before), &longer);
		assert_eq!(
			script
				.matches("EXEC @rc = msdb.dbo.sysmail_update_profileaccount_sp")
				.count(),
			3,
			"{script}"
		);
		assert!(
			script.contains("@account_name = N'd',\n\t\t@sequence_number = 4"),
			"{script}"
		);
		let new = mail_profile_script(None, &after);
		assert!(new.contains("sysmail_add_profile_sp @profile_name = N'Ops'"), "{new}");
		assert_eq!(
			new.matches("EXEC @rc = msdb.dbo.sysmail_add_profileaccount_sp").count(),
			3
		);
	}

	#[test]
	fn only_changed_parameters_are_set() {
		let p = |name: &str, value: &str| MailParameter {
			name: name.into(),
			value: value.into(),
			description: String::new(),
		};
		let before = [p("AccountRetryAttempts", "1"), p("MaxFileSize", "1000000")];
		let after = [p("AccountRetryAttempts", "3"), p("MaxFileSize", "1000000")];
		let script = mail_parameters_script(&before, &after);
		assert!(script.contains("@parameter_name = N'AccountRetryAttempts',\n\t\t@parameter_value = N'3'"));
		assert!(!script.contains("MaxFileSize"));
		assert_eq!(mail_parameters_script(&before, &before), "");
	}
}
