//! Server configuration changes as `sp_configure` + `RECONFIGURE`, all or nothing.

use std::fmt::Write as _;

use ssmw_domain::server::{Configuration, RegistryChange};
use ssmw_tsql::{comment_text, quote_string};

const SHOW_ADVANCED: &str = "show advanced options";

fn configure(out: &mut String, indent: &str, name: &str, value: i64) {
	let _ = writeln!(out, "{indent}EXEC sys.sp_configure {}, {value};", quote_string(name));
}

/// Changing one of these empties the plan cache.
#[must_use]
pub fn clears_plans(option: &str) -> bool {
	[
		"access check cache bucket count",
		"access check cache quota",
		"clr enabled",
		"cost threshold for parallelism",
		"cross db ownership chaining",
		"index create memory (KB)",
		"max degree of parallelism",
		"max server memory (MB)",
		"max text repl size (B)",
		"max worker threads",
		"min memory per query (KB)",
		"min server memory (MB)",
		"query governor cost limit",
		"query wait (s)",
		"remote query timeout (s)",
		"user options",
	]
	.contains(&option)
}

/// Sets each option to its new value inside TRY / CATCH: when RECONFIGURE refuses a value, the previous configured
/// values are put back (a refused value would otherwise stay pending and make every later RECONFIGURE on the server
/// fail). Advanced options need 'show advanced options': it is turned on for the change when it is off at run time and
/// turned back off afterwards — unless the change itself sets it. RECONFIGURE keeps SQL Server's range checks;
/// WITH OVERRIDE only for a recovery interval above 60 minutes, which needs it. `managed_instance`: options that aren't
/// dynamic apply after a failover there (there is no restart to wait for).
pub fn configure_script(options: &[Configuration], changes: &[(String, i64)], managed_instance: bool) -> String {
	let find = |name: &str| options.iter().find(|o| o.name == name);
	let own_show = changes.iter().find(|(n, _)| n == SHOW_ADVANCED).map(|(_, v)| *v);
	let advanced = changes
		.iter()
		.any(|(name, _)| name != SHOW_ADVANCED && find(name).is_some_and(|o| o.advanced));
	let override_needed = changes
		.iter()
		.any(|(name, v)| name == "recovery interval (min)" && *v > 60);
	let reconfigure = if override_needed {
		"RECONFIGURE WITH OVERRIDE;"
	} else {
		"RECONFIGURE;"
	};

	let mut out = String::from("USE [master];\nGO\n");
	let others: Vec<&str> = options
		.iter()
		.filter(|o| o.pending() && !changes.iter().any(|(n, _)| *n == o.name))
		.map(|o| o.name.as_str())
		.collect();
	if !others.is_empty() {
		let _ = writeln!(
			out,
			"-- RECONFIGURE also applies values configured earlier and still pending: {}.",
			comment_text(&others.join(", "))
		);
	}
	out.push_str(
		"DECLARE @show int = (SELECT CONVERT(int, value_in_use) FROM sys.configurations WHERE configuration_id = 518);\n\
		 BEGIN TRY\n",
	);
	if advanced {
		out.push_str(
			"\tIF @show = 0\n\tBEGIN\n\t\tEXEC sys.sp_configure N'show advanced options', 1;\n\t\tRECONFIGURE;\n\tEND\n",
		);
	}
	for (name, value) in changes.iter().filter(|(n, _)| n != SHOW_ADVANCED) {
		configure(&mut out, "\t", name, *value);
	}
	if let Some(v) = own_show {
		configure(&mut out, "\t", SHOW_ADVANCED, v);
	}
	let _ = writeln!(out, "\t{reconfigure}");
	if advanced && own_show.is_none() {
		out.push_str(
			"\tIF @show = 0\n\tBEGIN\n\t\tEXEC sys.sp_configure N'show advanced options', 0;\n\t\tRECONFIGURE;\n\tEND\n",
		);
	}
	out.push_str("END TRY\nBEGIN CATCH\n\t-- Put the configured values back, so nothing refused stays pending.\n");
	for (name, _) in changes.iter().filter(|(n, _)| n != SHOW_ADVANCED) {
		if let Some(o) = find(name) {
			configure(&mut out, "\t", name, o.value);
		}
	}
	match (own_show, find(SHOW_ADVANCED)) {
		(Some(_), Some(o)) => configure(&mut out, "\t", SHOW_ADVANCED, o.value),
		_ if advanced => out.push_str("\tIF @show = 0\n\t\tEXEC sys.sp_configure N'show advanced options', 0;\n"),
		_ => {}
	}
	out.push_str("\tRECONFIGURE;\n\tTHROW;\nEND CATCH;\n");
	let restart: Vec<&str> = changes
		.iter()
		.filter(|(name, _)| find(name).is_some_and(|o| !o.dynamic))
		.map(|(name, _)| name.as_str())
		.collect();
	if !restart.is_empty() {
		let when = if managed_instance {
			"after the next failover of the managed instance"
		} else {
			"at the next restart of SQL Server"
		};
		let _ = writeln!(out, "-- Takes effect {when}: {}.", comment_text(&restart.join(", ")));
	}
	out.push_str("GO\n");
	out
}

/// The registry settings as `xp_instance_regwrite` calls (SSMS writes them the same way); empty when nothing changed.
/// Each applies after SQL Server restarts. Call [`RegistryChange::problems`] first.
pub fn registry_script(change: &RegistryChange) -> String {
	const KEY: &str = "N'HKEY_LOCAL_MACHINE', N'Software\\Microsoft\\MSSQLServer\\MSSQLServer'";
	let mut out = String::new();
	let mut number = |value: &str, n: u8| {
		let _ = writeln!(
			out,
			"EXEC master.dbo.xp_instance_regwrite {KEY}, N'{value}', REG_DWORD, {n};"
		);
	};
	if let Some(mode) = change.login_mode {
		number("LoginMode", mode);
	}
	if let Some(level) = change.audit_level {
		number("AuditLevel", level);
	}
	for (value, path) in [
		("DefaultData", &change.data_path),
		("DefaultLog", &change.log_path),
		("BackupDirectory", &change.backup_path),
	] {
		if let Some(path) = path {
			let _ = writeln!(
				out,
				"EXEC master.dbo.xp_instance_regwrite {KEY}, N'{value}', REG_SZ, {};",
				quote_string(path.trim())
			);
		}
	}
	if !out.is_empty() {
		out.insert_str(0, "USE [master];\nGO\n");
		out.push_str("-- These apply after SQL Server restarts.\n");
	}
	out
}

/// A batch that stops the script when the option changes before it didn't land (`configure_script` puts the old
/// values back when RECONFIGURE refuses one, and a query window goes on after an error): the registry writes after it
/// then don't run either.
pub fn changes_landed_guard(changes: &[(String, i64)]) -> String {
	if changes.is_empty() {
		return String::new();
	}
	let conditions = changes
		.iter()
		.map(|(name, value)| format!("(name = {} AND CAST(value AS bigint) <> {value})", quote_string(name)))
		.collect::<Vec<_>>()
		.join("\n\tOR ");
	format!(
		"IF EXISTS (SELECT 1 FROM sys.configurations WHERE {conditions})\nBEGIN\n\tRAISERROR(N'The server options weren''t \
		 changed, so the registry isn''t either.', 16, 1);\n\tRETURN;\nEND;\n"
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn option(name: &str, value: i64, dynamic: bool, advanced: bool) -> Configuration {
		Configuration {
			id: 0,
			name: name.into(),
			value,
			value_in_use: value,
			minimum: 0,
			maximum: 32_767,
			description: String::new(),
			dynamic,
			advanced,
		}
	}

	fn options() -> Vec<Configuration> {
		vec![
			option("show advanced options", 0, true, false),
			option("max degree of parallelism", 0, true, true),
			option("user connections", 0, false, true),
			option("remote access", 1, false, false),
			option("recovery interval (min)", 0, true, true),
		]
	}

	#[test]
	fn all_or_nothing_with_advanced_options_shown_for_the_change() {
		let script = configure_script(
			&options(),
			&[
				("max degree of parallelism".into(), 4),
				("user connections".into(), 500),
			],
			false,
		);
		assert_eq!(
			script,
			"USE [master];\nGO\nDECLARE @show int = (SELECT CONVERT(int, value_in_use) FROM sys.configurations WHERE \
			 configuration_id = 518);\nBEGIN TRY\n\tIF @show = 0\n\tBEGIN\n\t\tEXEC sys.sp_configure N'show advanced \
			 options', 1;\n\t\tRECONFIGURE;\n\tEND\n\tEXEC sys.sp_configure N'max degree of parallelism', 4;\n\tEXEC \
			 sys.sp_configure N'user connections', 500;\n\tRECONFIGURE;\n\tIF @show = 0\n\tBEGIN\n\t\tEXEC \
			 sys.sp_configure N'show advanced options', 0;\n\t\tRECONFIGURE;\n\tEND\nEND TRY\nBEGIN CATCH\n\t-- Put the \
			 configured values back, so nothing refused stays pending.\n\tEXEC sys.sp_configure N'max degree of \
			 parallelism', 0;\n\tEXEC sys.sp_configure N'user connections', 0;\n\tIF @show = 0\n\t\tEXEC \
			 sys.sp_configure N'show advanced options', 0;\n\tRECONFIGURE;\n\tTHROW;\nEND CATCH;\n-- Takes effect at \
			 the next restart of SQL Server: user connections.\nGO\n"
		);
		let plain = configure_script(&options(), &[("remote access".into(), 0)], true);
		assert!(!plain.contains("N'show advanced options', 1") && plain.contains("N'remote access', 0;"));
		assert!(plain.contains("after the next failover"));
	}

	#[test]
	fn turning_show_advanced_on_with_an_advanced_change_sticks() {
		let script = configure_script(
			&options(),
			&[
				("show advanced options".into(), 1),
				("max degree of parallelism".into(), 2),
			],
			false,
		);
		assert!(
			script.contains("\tEXEC sys.sp_configure N'show advanced options', 1;\n\tRECONFIGURE;\nEND TRY"),
			"{script}"
		);
		assert!(!script.contains("\tIF @show = 0\n\tBEGIN\n\t\tEXEC sys.sp_configure N'show advanced options', 0;"));
	}

	#[test]
	fn long_recovery_intervals_need_override_and_pending_values_are_named() {
		let mut opts = options();
		opts[3].value_in_use = 0;
		let script = configure_script(&opts, &[("recovery interval (min)".into(), 90)], false);
		assert!(script.contains("RECONFIGURE WITH OVERRIDE;"));
		assert!(script.contains("-- RECONFIGURE also applies values configured earlier and still pending: remote access."));
	}
	#[test]
	fn registry_settings_write_like_ssms() {
		let change = RegistryChange {
			login_mode: Some(2),
			backup_path: Some("D:\\Back'up".into()),
			..RegistryChange::default()
		};
		assert_eq!(
			registry_script(&change),
			"USE [master];\nGO\nEXEC master.dbo.xp_instance_regwrite N'HKEY_LOCAL_MACHINE', \
			 N'Software\\Microsoft\\MSSQLServer\\MSSQLServer', N'LoginMode', REG_DWORD, 2;\nEXEC \
			 master.dbo.xp_instance_regwrite N'HKEY_LOCAL_MACHINE', N'Software\\Microsoft\\MSSQLServer\\MSSQLServer', \
			 N'BackupDirectory', REG_SZ, N'D:\\Back''up';\n-- These apply after SQL Server restarts.\n"
		);
		assert_eq!(registry_script(&RegistryChange::default()), "");
	}
}
