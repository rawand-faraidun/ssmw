//! SQL Server Agent's operators (who hears about jobs and alerts, and when they can be paged), alerts (an error,
//! a severity or a performance counter crossing a value, and what answers it) and proxies (the account a job step
//! other than T-SQL runs in, and who may use it), as msdb keeps them.

use serde::{Deserialize, Serialize};

/// An operator, as `sysoperators` keeps it. Pager times are `hhmmss`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OperatorDefinition {
	pub name: String,
	pub enabled: bool,
	pub email: String,
	pub pager: String,
	/// The days the pager is on duty: Sunday 1, Monday 2, … Saturday 64.
	pub pager_days: i32,
	pub weekday_start: i32,
	pub weekday_end: i32,
	pub saturday_start: i32,
	pub saturday_end: i32,
	pub sunday_start: i32,
	pub sunday_end: i32,
}

/// What the Operator page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OperatorForm {
	/// `None`: a new one.
	pub operator: Option<OperatorDefinition>,
	/// The alerts that tell it, and how (1 e-mail, 2 pager, 3 both).
	pub alerts: Vec<(String, i32)>,
	/// The jobs that tell it.
	pub jobs: Vec<String>,
	/// Every operator's name: a new or renamed one can't take one.
	pub names: Vec<String>,
	/// Managed Instance has no pager.
	pub managed_instance: bool,
}

/// What an alert answers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AlertKind {
	/// An error by its number.
	#[default]
	Message,
	/// Any error of a severity (1–25).
	Severity,
	/// A performance counter crossing a value.
	Performance,
	/// A WMI event (kept as it is: SSMW doesn't edit them).
	Wmi,
}

/// A performance condition: `object|counter|instance|comparator|value`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PerformanceCondition {
	/// Without the instance's prefix (`SQLServer:`): `General Statistics`.
	pub object: String,
	pub counter: String,
	pub instance: String,
	/// `>`, `<` or `=`.
	pub comparator: String,
	pub value: String,
}

impl PerformanceCondition {
	/// Reads `SQLServer:General Statistics|User Connections||>|5` (the prefix is optional).
	pub fn parse(text: &str) -> Self {
		let parts: Vec<&str> = text.split('|').collect();
		let object = parts.first().copied().unwrap_or_default();
		let object = object.split_once(':').map_or(object, |(_, o)| o);
		let part = |i: usize| parts.get(i).copied().unwrap_or_default().to_owned();
		Self {
			object: object.to_owned(),
			counter: part(1),
			instance: part(2),
			comparator: part(3),
			value: part(4),
		}
	}

	/// As `sp_add_alert` takes it, the object with the server's `prefix` (`SQLServer:`, `MSSQL$NAME:`).
	pub fn text(&self, prefix: &str) -> String {
		format!(
			"{prefix}{}|{}|{}|{}|{}",
			self.object.trim(),
			self.counter.trim(),
			self.instance.trim(),
			self.comparator.trim(),
			self.value.trim()
		)
	}
}

/// Who an alert tells, and how.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AlertNotification {
	pub operator: String,
	pub email: bool,
	pub pager: bool,
	/// Net send (4), which SSMW doesn't offer but keeps.
	pub net_send: bool,
}

impl AlertNotification {
	/// `sp_add_notification`'s `@notification_method`: 1 e-mail, 2 pager, 3 both, 4 net send (0: none).
	pub const fn method(&self) -> i32 {
		(if self.email { 1 } else { 0 }) | (if self.pager { 2 } else { 0 }) | (if self.net_send { 4 } else { 0 })
	}
}

/// An alert, as `sysalerts` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AlertDefinition {
	pub name: String,
	pub enabled: bool,
	pub kind: AlertKind,
	pub message_id: i32,
	pub severity: i32,
	/// The database the error is raised in (events only; `None`: any).
	pub database: Option<String>,
	/// Text the error's message must contain (events only).
	pub keyword: String,
	pub condition: PerformanceCondition,
	pub wmi_namespace: String,
	pub wmi_query: String,
	/// The job it starts: its id.
	pub job_id: Option<String>,
	/// Seconds before it answers again.
	pub delay_seconds: i32,
	/// The error's text goes in the e-mail (1) and the page (2).
	pub include_description: i32,
	/// Extra text sent with it.
	pub message: String,
	pub notifications: Vec<AlertNotification>,
}

/// A performance counter and its instances (none: it has none).
pub type Counter = (String, Vec<String>);

/// What the Alert page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AlertForm {
	pub alert: Option<AlertDefinition>,
	pub operators: Vec<String>,
	/// Jobs it may start: id and name.
	pub jobs: Vec<(String, String)>,
	pub databases: Vec<String>,
	/// Performance objects (without the instance's prefix), their counters and each counter's instances.
	pub counters: Vec<(String, Vec<Counter>)>,
	/// The prefix of this server's performance objects (`SQLServer:`, `MSSQL$NAME:`).
	pub counter_prefix: String,
	/// Every alert's name.
	pub names: Vec<String>,
	pub managed_instance: bool,
	/// SQL Server Agent on Linux keeps alerts but doesn't raise them.
	pub linux: bool,
}

/// Who may use a proxy.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ProxyPrincipal {
	Login(String),
	ServerRole(String),
	MsdbRole(String),
}

impl ProxyPrincipal {
	pub fn name(&self) -> &str {
		match self {
			Self::Login(n) | Self::ServerRole(n) | Self::MsdbRole(n) => n,
		}
	}
}

/// A proxy, as `sysproxies` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProxyDefinition {
	pub name: String,
	pub credential: String,
	pub description: String,
	pub enabled: bool,
	/// The subsystems it may run (`CmdExec`, `PowerShell`, …).
	pub subsystems: Vec<String>,
	pub principals: Vec<ProxyPrincipal>,
}

/// What the Proxy page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProxyForm {
	pub proxy: Option<ProxyDefinition>,
	pub credentials: Vec<String>,
	/// The subsystems a proxy may run here (not T-SQL).
	pub subsystems: Vec<String>,
	pub logins: Vec<String>,
	pub server_roles: Vec<String>,
	pub msdb_roles: Vec<String>,
	/// Job steps that run in it: job and step name.
	pub used_by: Vec<(String, String)>,
	/// Every proxy's name.
	pub names: Vec<String>,
}

/// A name SQL Server Agent takes: given, at most 128 characters (UTF-16 units, as `sysname` counts them).
fn name_problems(out: &mut Vec<String>, name: &str) {
	if name.trim().is_empty() {
		out.push("Give it a name.".to_owned());
	} else if name.encode_utf16().count() > 128 {
		out.push("A name has at most 128 characters.".to_owned());
	}
}

/// `hhmmss` within a day.
const fn is_time(t: i32) -> bool {
	t >= 0 && t / 10_000 < 24 && t / 100 % 100 < 60 && t % 100 < 60
}

impl OperatorDefinition {
	/// What has to be fixed before it can be saved.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		name_problems(&mut out, &self.name);
		if self.email.encode_utf16().count() > 100 {
			out.push("An e-mail name has at most 100 characters.".to_owned());
		}
		if self.pager.encode_utf16().count() > 100 {
			out.push("A pager e-mail name has at most 100 characters.".to_owned());
		}
		let times = [
			self.weekday_start,
			self.weekday_end,
			self.saturday_start,
			self.saturday_end,
			self.sunday_start,
			self.sunday_end,
		];
		if !times.into_iter().all(is_time) {
			out.push("Pick the pager's hours in a day.".to_owned());
		}
		out
	}
}

impl AlertDefinition {
	/// What has to be fixed before it can be saved.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		name_problems(&mut out, &self.name);
		match self.kind {
			AlertKind::Message if self.message_id <= 0 => out.push("Give the error's number.".to_owned()),
			AlertKind::Severity if !(1..=25).contains(&self.severity) => {
				out.push("Pick a severity from 1 to 25.".to_owned());
			}
			AlertKind::Performance => {
				let c = &self.condition;
				if c.object.trim().is_empty() || c.counter.trim().is_empty() {
					out.push("Pick the performance object and counter.".to_owned());
				}
				if !matches!(c.comparator.as_str(), ">" | "<" | "=") {
					out.push("Pick how the counter compares.".to_owned());
				}
				if c.value.trim().parse::<f64>().is_err() || !c.value.trim().starts_with(|ch: char| ch.is_ascii_digit()) {
					out.push("The counter's value is a number.".to_owned());
				}
				if self.condition.text("").encode_utf16().count() > 512 {
					out.push("A performance condition has at most 512 characters.".to_owned());
				}
			}
			_ => {}
		}
		if self.keyword.encode_utf16().count() > 100 {
			out.push("The text to look for has at most 100 characters.".to_owned());
		}
		if self.message.encode_utf16().count() > 512 {
			out.push("The message to send has at most 512 characters.".to_owned());
		}
		if self.delay_seconds < 0 {
			out.push("The delay between answers can't be negative.".to_owned());
		}
		out
	}
}

impl ProxyDefinition {
	/// What has to be fixed before it can be saved.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		name_problems(&mut out, &self.name);
		if self.credential.trim().is_empty() {
			out.push("Pick the credential it runs as.".to_owned());
		}
		if self.description.encode_utf16().count() > 512 {
			out.push("A description has at most 512 characters.".to_owned());
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_performance_condition_reads_back() {
		let c = PerformanceCondition::parse("SQLServer:General Statistics|User Connections||>|5");
		assert_eq!(c.object, "General Statistics");
		assert_eq!(c.counter, "User Connections");
		assert_eq!(c.instance, "");
		assert_eq!((c.comparator.as_str(), c.value.as_str()), (">", "5"));
		assert_eq!(
			c.text("SQLServer:"),
			"SQLServer:General Statistics|User Connections||>|5"
		);
	}

	#[test]
	fn what_an_alert_needs() {
		let mut alert = AlertDefinition {
			name: "Errors".into(),
			kind: AlertKind::Severity,
			severity: 19,
			..AlertDefinition::default()
		};
		assert_eq!(alert.problems(), Vec::<String>::new());
		alert.kind = AlertKind::Performance;
		alert.condition.comparator = "!".into();
		let problems = alert.problems();
		assert!(problems.contains(&"Pick the performance object and counter.".to_owned()));
		assert!(problems.contains(&"Pick how the counter compares.".to_owned()));
		assert!(problems.contains(&"The counter's value is a number.".to_owned()));
		let operator = OperatorDefinition {
			weekday_end: 250_000,
			..OperatorDefinition::default()
		};
		assert_eq!(operator.problems().len(), 2, "no name, a time past midnight");
	}
}
