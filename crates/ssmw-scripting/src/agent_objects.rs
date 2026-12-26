//! SQL Server Agent operators, alerts and proxies: the msdb calls for a new one or for what changed, in one
//! transaction (a failed call takes back the ones before it), and for deleting one.

use std::fmt::Write as _;

use ssmw_domain::agent_objects::{
	AlertDefinition, AlertKind, AlertNotification, OperatorDefinition, ProxyDefinition, ProxyPrincipal,
};
use ssmw_tsql::quote_string;

/// A batch of msdb calls.
pub(crate) struct Calls {
	body: String,
}

impl Calls {
	pub(crate) const fn new() -> Self {
		Self { body: String::new() }
	}

	/// A statement of its own in the transaction.
	pub(crate) fn line(&mut self, statement: &str) {
		let _ = writeln!(self.body, "\t{statement}");
	}

	pub(crate) fn call(&mut self, procedure: &str, params: &[(&str, String)]) {
		let _ = write!(self.body, "\tEXEC @rc = msdb.dbo.{procedure}");
		for (i, (name, value)) in params.iter().enumerate() {
			let _ = write!(self.body, "{}@{name} = {value}", if i == 0 { " " } else { ",\n\t\t" });
		}
		let _ = writeln!(
			self.body,
			";\n\tIF @rc <> 0 THROW 50000, N'msdb.dbo.{procedure} failed.', 1;"
		);
	}

	/// The calls in one transaction; `undo` runs after a rollback (telling Agent its cache is wrong again).
	pub(crate) fn finish(self, undo: &str) -> String {
		if self.body.is_empty() {
			return String::new();
		}
		format!(
			"SET XACT_ABORT ON;\nDECLARE @rc int = 0;\nBEGIN TRY\n\tBEGIN TRANSACTION;\n{}\tCOMMIT TRANSACTION;\n\tSET \
			 XACT_ABORT OFF;\nEND TRY\nBEGIN CATCH\n\tIF @@TRANCOUNT > 0 ROLLBACK TRANSACTION;\n{undo}\tSET XACT_ABORT \
			 OFF;\n\tTHROW;\nEND CATCH;\nGO\n",
			self.body
		)
	}
}

pub(crate) fn text(value: &str) -> String {
	quote_string(value.trim())
}

/// A name changed only in case (`dba` → `DBA`): msdb's own check finds the old row and refuses, so it goes
/// through this name first.
pub(crate) const RENAMING: &str = "N'~ssmw renaming'";

/// How a rename is sent: not at all, straight, or through [`RENAMING`] (case only).
pub(crate) fn rename(before: &str, after: &str) -> Option<bool> {
	let (b, a) = (before.trim(), after.trim());
	(b != a).then(|| b.to_lowercase() == a.to_lowercase())
}

pub(crate) fn bit(on: bool) -> String {
	u8::from(on).to_string()
}

/// New Operator, or what changed in one (`sp_update_operator` takes every value; an empty address clears it).
pub fn operator_save_script(before: Option<&OperatorDefinition>, after: &OperatorDefinition) -> String {
	if before == Some(after) {
		return String::new();
	}
	let mut calls = Calls::new();
	let mut params = vec![
		("name", text(before.map_or(&after.name, |b| &b.name))),
		("enabled", bit(after.enabled)),
		("email_address", text(&after.email)),
		("pager_address", text(&after.pager)),
		("weekday_pager_start_time", after.weekday_start.to_string()),
		("weekday_pager_end_time", after.weekday_end.to_string()),
		("saturday_pager_start_time", after.saturday_start.to_string()),
		("saturday_pager_end_time", after.saturday_end.to_string()),
		("sunday_pager_start_time", after.sunday_start.to_string()),
		("sunday_pager_end_time", after.sunday_end.to_string()),
		("pager_days", after.pager_days.to_string()),
	];
	match before {
		None => calls.call("sp_add_operator", &params),
		Some(b) => {
			if let Some(case_only) = rename(&b.name, &after.name) {
				if case_only {
					calls.call(
						"sp_update_operator",
						&[("name", text(&b.name)), ("new_name", RENAMING.to_owned())],
					);
					RENAMING.clone_into(&mut params[0].1);
				}
				params.insert(1, ("new_name", text(&after.name)));
			}
			calls.call("sp_update_operator", &params);
		}
	}
	calls.finish("\tEXEC msdb.dbo.sp_sqlagent_notify @op_type = N'G', @error_flag = 0;\n")
}

/// Delete Operator (its alerts' and jobs' notifications go with it).
pub fn operator_drop_script(name: &str) -> String {
	delete("sp_delete_operator", "name", name)
}

/// One msdb call on its own (it raises its own errors): what the explorer's Delete… runs.
fn delete(procedure: &str, param: &str, name: &str) -> String {
	format!("EXEC msdb.dbo.{procedure} @{param} = {};\nGO\n", text(name))
}

/// The type of alert as `sp_add_alert` / `sp_update_alert` take it; the other types' values cleared (`N''`, 0).
fn alert_type_params(a: &AlertDefinition, prefix: &str) -> Vec<(&'static str, String)> {
	let none = || "N''".to_owned();
	let event = |message: i32, severity: i32| {
		vec![
			("message_id", message.to_string()),
			("severity", severity.to_string()),
			("database_name", a.database.as_deref().map_or_else(none, text)),
			(
				"event_description_keyword",
				if a.keyword.trim().is_empty() {
					none()
				} else {
					text(&a.keyword)
				},
			),
			("performance_condition", none()),
		]
	};
	match a.kind {
		AlertKind::Message => event(a.message_id, 0),
		AlertKind::Severity => event(0, a.severity),
		AlertKind::Performance => vec![
			("message_id", "0".to_owned()),
			("severity", "0".to_owned()),
			("database_name", none()),
			("event_description_keyword", none()),
			("performance_condition", quote_string(&a.condition.text(prefix))),
		],
		AlertKind::Wmi => vec![
			("wmi_namespace", text(&a.wmi_namespace)),
			("wmi_query", text(&a.wmi_query)),
		],
	}
}

/// The operators an alert tells that changed: deleted, updated or added.
fn notification_calls(calls: &mut Calls, name: &str, was: &[AlertNotification], after: &[AlertNotification]) {
	let operator = |n: &AlertNotification| text(&n.operator);
	for gone in was
		.iter()
		.filter(|w| w.method() != 0 && !after.iter().any(|n| n.operator == w.operator && n.method() != 0))
	{
		calls.call(
			"sp_delete_notification",
			&[("alert_name", name.to_owned()), ("operator_name", operator(gone))],
		);
	}
	for n in after.iter().filter(|n| n.method() != 0) {
		let procedure = match was.iter().find(|w| w.operator == n.operator && w.method() != 0) {
			Some(w) if w.method() == n.method() => continue,
			Some(_) => "sp_update_notification",
			None => "sp_add_notification",
		};
		calls.call(
			procedure,
			&[
				("alert_name", name.to_owned()),
				("operator_name", operator(n)),
				("notification_method", n.method().to_string()),
			],
		);
	}
}

/// New Alert, or what changed in one, and who it tells: `sp_add_alert` / `sp_update_alert` (every value), then
/// `sp_delete_notification` / `sp_update_notification` / `sp_add_notification` for the operators that changed.
/// `prefix` is the server's performance object prefix (`SQLServer:`).
pub fn alert_save_script(before: Option<&AlertDefinition>, after: &AlertDefinition, prefix: &str) -> String {
	if before == Some(after) {
		return String::new();
	}
	let mut calls = Calls::new();
	let name = text(&after.name);
	let main_changed = before.is_none_or(|b| {
		AlertDefinition {
			notifications: Vec::new(),
			..b.clone()
		} != AlertDefinition {
			notifications: Vec::new(),
			..after.clone()
		}
	});
	if main_changed {
		let mut params = vec![("name", text(before.map_or(&after.name, |b| &b.name)))];
		if let Some(b) = before
			&& let Some(case_only) = rename(&b.name, &after.name)
		{
			if case_only {
				calls.call(
					"sp_update_alert",
					&[("name", text(&b.name)), ("new_name", RENAMING.to_owned())],
				);
				RENAMING.clone_into(&mut params[0].1);
			}
			params.push(("new_name", name.clone()));
		}
		params.push(("enabled", bit(after.enabled)));
		params.push(("delay_between_responses", after.delay_seconds.to_string()));
		params.push((
			"notification_message",
			if after.message.trim().is_empty() {
				"N''".to_owned()
			} else {
				text(&after.message)
			},
		));
		params.push(("include_event_description_in", after.include_description.to_string()));
		params.extend(alert_type_params(after, prefix));
		// No job: an empty name (`sp_update_alert` turns it into none); a new alert just leaves it out.
		match (&after.job_id, before) {
			(Some(id), _) => params.push(("job_id", quote_string(id))),
			(None, Some(_)) => params.push(("job_name", "N''".to_owned())),
			(None, None) => {}
		}
		let procedure = if before.is_some() {
			"sp_update_alert"
		} else {
			"sp_add_alert"
		};
		calls.call(procedure, &params);
		if before.is_none() {
			// Agent was told of the new alert: if it is rolled back, Agent is told it is gone.
			calls.line(&format!(
				"SET @newAlert = (SELECT id FROM msdb.dbo.sysalerts WHERE name = {name});"
			));
		}
	}
	notification_calls(
		&mut calls,
		&name,
		before.map_or(&[], |b| &b.notifications),
		&after.notifications,
	);
	// Agent was told of each change as it went: a rollback has it read the alert again (or forget a new one).
	let undo = if before.is_some() {
		format!(
			"\tDECLARE @alertId int = (SELECT id FROM msdb.dbo.sysalerts WHERE name = {});\n\tIF @alertId IS NOT NULL \
			 EXEC msdb.dbo.sp_sqlagent_notify @op_type = N'A', @alert_id = @alertId, @action_type = N'U', \
			 @error_flag = 0;\n",
			text(before.map_or(&after.name, |b| &b.name))
		)
	} else {
		"\tIF @newAlert IS NOT NULL AND NOT EXISTS (SELECT 1 FROM msdb.dbo.sysalerts WHERE id = @newAlert)\n\t\tEXEC \
		 msdb.dbo.sp_sqlagent_notify @op_type = N'A', @alert_id = @newAlert, @action_type = N'D', @error_flag = 0;\n"
			.to_owned()
	};
	let script = calls.finish(&undo);
	if before.is_none() {
		// Declared before the transaction, so the CATCH sees it whatever failed.
		return script.replacen("DECLARE @rc int = 0;", "DECLARE @rc int = 0, @newAlert int;", 1);
	}
	script
}

/// Delete Alert.
pub fn alert_drop_script(name: &str) -> String {
	delete("sp_delete_alert", "name", name)
}

fn principal_param(p: &ProxyPrincipal) -> (&'static str, String) {
	match p {
		ProxyPrincipal::Login(n) => ("login_name", text(n)),
		ProxyPrincipal::ServerRole(n) => ("fixed_server_role", text(n)),
		ProxyPrincipal::MsdbRole(n) => ("msdb_role", text(n)),
	}
}

/// New Proxy, or what changed in one: `sp_add_proxy` / `sp_update_proxy`, the subsystems granted or revoked, and
/// the logins and roles that may use it.
pub fn proxy_save_script(before: Option<&ProxyDefinition>, after: &ProxyDefinition) -> String {
	if before == Some(after) {
		return String::new();
	}
	let mut calls = Calls::new();
	let proxy = text(&after.name);
	match before {
		None => calls.call(
			"sp_add_proxy",
			&[
				("proxy_name", proxy.clone()),
				("credential_name", text(&after.credential)),
				("enabled", bit(after.enabled)),
				("description", text(&after.description)),
			],
		),
		Some(b)
			if (&b.name, &b.credential, b.enabled, &b.description)
				!= (&after.name, &after.credential, after.enabled, &after.description) =>
		{
			let mut params = vec![("proxy_name", text(&b.name))];
			if rename(&b.name, &after.name).is_some() {
				params.push(("new_name", proxy.clone()));
			}
			params.push(("credential_name", text(&after.credential)));
			params.push(("enabled", bit(after.enabled)));
			params.push(("description", text(&after.description)));
			calls.call("sp_update_proxy", &params);
			// `sp_update_proxy` keeps the old description for an empty one.
			if after.description.trim().is_empty() && !b.description.trim().is_empty() {
				calls.line(&format!(
					"UPDATE msdb.dbo.sysproxies SET description = NULL WHERE name = {proxy};"
				));
			}
		}
		Some(_) => {}
	}
	let (subsystems, principals): (&[String], &[ProxyPrincipal]) =
		before.map_or((&[], &[]), |b| (&b.subsystems, &b.principals));
	for gone in subsystems.iter().filter(|s| !after.subsystems.contains(s)) {
		calls.call(
			"sp_revoke_proxy_from_subsystem",
			&[("proxy_name", proxy.clone()), ("subsystem_name", text(gone))],
		);
	}
	for added in after.subsystems.iter().filter(|s| !subsystems.contains(s)) {
		calls.call(
			"sp_grant_proxy_to_subsystem",
			&[("proxy_name", proxy.clone()), ("subsystem_name", text(added))],
		);
	}
	for gone in principals.iter().filter(|p| !after.principals.contains(p)) {
		calls.call(
			"sp_revoke_login_from_proxy",
			&[("name", text(gone.name())), ("proxy_name", proxy.clone())],
		);
	}
	for added in after.principals.iter().filter(|p| !principals.contains(p)) {
		calls.call(
			"sp_grant_login_to_proxy",
			&[principal_param(added), ("proxy_name", proxy.clone())],
		);
	}
	calls.finish("")
}

/// Delete Proxy (SQL Server refuses while job steps run in it).
pub fn proxy_drop_script(name: &str) -> String {
	delete("sp_delete_proxy", "proxy_name", name)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::agent_objects::PerformanceCondition;

	use super::*;

	#[test]
	fn an_operator_is_added_then_changed() {
		let op = OperatorDefinition {
			name: "DBA".into(),
			enabled: true,
			email: "dba@example.com".into(),
			weekday_start: 90_000,
			weekday_end: 180_000,
			..OperatorDefinition::default()
		};
		let add = operator_save_script(None, &op);
		assert!(
			add.contains("EXEC @rc = msdb.dbo.sp_add_operator @name = N'DBA',"),
			"{add}"
		);
		assert!(add.starts_with("SET XACT_ABORT ON;") && add.ends_with("END CATCH;\nGO\n"));
		let mut renamed = op.clone();
		renamed.name = "DBAs".into();
		renamed.email = String::new();
		let update = operator_save_script(Some(&op), &renamed);
		assert!(
			update.contains("sp_update_operator @name = N'DBA',\n\t\t@new_name = N'DBAs',"),
			"{update}"
		);
		assert!(update.contains("@email_address = N''"), "{update}");
		assert_eq!(operator_save_script(Some(&op), &op), "");
		let mut spaced = op.clone();
		spaced.name = "DBA ".into();
		assert!(!operator_save_script(Some(&op), &spaced).contains("@new_name"));
		let mut cased = op.clone();
		cased.name = "dba".into();
		let case = operator_save_script(Some(&op), &cased);
		assert!(
			case.contains("@name = N'DBA',\n\t\t@new_name = N'~ssmw renaming';")
				&& case.contains("@name = N'~ssmw renaming',\n\t\t@new_name = N'dba',"),
			"{case}"
		);
		assert!(case.contains("COMMIT TRANSACTION;\n\tSET XACT_ABORT OFF;"), "{case}");
	}

	#[test]
	fn net_send_is_kept_and_a_proxy_description_is_cleared() {
		let alert = AlertDefinition {
			name: "a".into(),
			kind: AlertKind::Severity,
			severity: 17,
			notifications: vec![AlertNotification {
				operator: "o".into(),
				net_send: true,
				..AlertNotification::default()
			}],
			..AlertDefinition::default()
		};
		let mut mail = alert.clone();
		mail.notifications[0].email = true;
		let script = alert_save_script(Some(&alert), &mail, "SQLServer:");
		assert!(
			script.contains("sp_update_notification") && script.contains("@notification_method = 5"),
			"{script}"
		);
		let proxy = ProxyDefinition {
			name: "p".into(),
			credential: "c".into(),
			description: "old".into(),
			..ProxyDefinition::default()
		};
		let mut cleared = proxy.clone();
		cleared.description.clear();
		let script = proxy_save_script(Some(&proxy), &cleared);
		assert!(
			script.contains("UPDATE msdb.dbo.sysproxies SET description = NULL WHERE name = N'p';"),
			"{script}"
		);
	}

	#[test]
	fn an_alert_moves_between_types_and_operators() {
		let alert = AlertDefinition {
			name: "Severity 19".into(),
			enabled: true,
			kind: AlertKind::Severity,
			severity: 19,
			notifications: vec![AlertNotification {
				operator: "DBA".into(),
				email: true,
				..AlertNotification::default()
			}],
			..AlertDefinition::default()
		};
		let add = alert_save_script(None, &alert, "SQLServer:");
		assert!(
			add.contains("DECLARE @rc int = 0, @newAlert int;") && add.contains("@action_type = N'D'"),
			"{add}"
		);
		assert!(add.contains("sp_add_alert @name = N'Severity 19'"), "{add}");
		assert!(add.contains("@severity = 19") && add.contains("@message_id = 0"));
		assert!(add.contains("sp_add_notification @alert_name = N'Severity 19',\n\t\t@operator_name = N'DBA',"));
		let mut counter = alert.clone();
		counter.kind = AlertKind::Performance;
		counter.condition = PerformanceCondition::parse("General Statistics|User Connections||>|100");
		counter.notifications[0].pager = true;
		let update = alert_save_script(Some(&alert), &counter, "SQLServer:");
		assert!(update.contains("@performance_condition = N'SQLServer:General Statistics|User Connections||>|100'"));
		assert!(
			update.contains("@database_name = N''") && update.contains("@job_name = N''"),
			"{update}"
		);
		assert!(update.contains("sp_update_notification") && update.contains("@notification_method = 3"));
		let mut nobody = alert.clone();
		nobody.notifications.clear();
		let only = alert_save_script(Some(&alert), &nobody, "SQLServer:");
		assert!(
			only.contains("sp_delete_notification") && !only.contains("sp_update_alert"),
			"{only}"
		);
	}

	#[test]
	fn a_proxy_grants_what_was_added_and_revokes_what_went() {
		let proxy = ProxyDefinition {
			name: "Files".into(),
			credential: "FileShare".into(),
			enabled: true,
			subsystems: vec!["CmdExec".into()],
			principals: vec![ProxyPrincipal::Login("etl".into())],
			..ProxyDefinition::default()
		};
		let add = proxy_save_script(None, &proxy);
		assert!(add.contains("sp_add_proxy @proxy_name = N'Files',\n\t\t@credential_name = N'FileShare',"));
		assert!(add.contains("sp_grant_proxy_to_subsystem") && add.contains("@login_name = N'etl'"));
		let mut changed = proxy.clone();
		changed.subsystems = vec!["PowerShell".into()];
		changed.principals = vec![ProxyPrincipal::MsdbRole("etl_role".into())];
		let edit = proxy_save_script(Some(&proxy), &changed);
		assert!(!edit.contains("sp_update_proxy"), "{edit}");
		assert!(edit.contains("sp_revoke_proxy_from_subsystem @proxy_name = N'Files',\n\t\t@subsystem_name = N'CmdExec'"));
		assert!(edit.contains("sp_revoke_login_from_proxy @name = N'etl'") && edit.contains("@msdb_role = N'etl_role'"));
		assert!(proxy_drop_script("Files").contains("sp_delete_proxy @proxy_name = N'Files'"));
	}
}
