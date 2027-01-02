//! Facts about a connected SQL Server instance.

use serde::{Deserialize, Serialize};

/// `SERVERPROPERTY('EngineEdition')` values that change what SSMW can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
	/// SQL Server on Windows or Linux (Express, Standard, Enterprise, Developer…).
	SqlServer,
	/// Azure SQL Database (no `msdb` jobs, no `BACKUP`, database-scoped).
	AzureSqlDatabase,
	/// Azure SQL Managed Instance.
	AzureSqlManagedInstance,
	/// Azure Synapse / other cloud engines (limited support).
	Other(i32),
}

impl Engine {
	pub const fn from_engine_edition(value: i32) -> Self {
		match value {
			1..=4 => Self::SqlServer,
			5 => Self::AzureSqlDatabase,
			8 => Self::AzureSqlManagedInstance,
			other => Self::Other(other),
		}
	}
}

/// Server facts shown in Object Explorer and used to gate features and catalog queries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
	/// `@@SERVERNAME` (or the logical server for Azure).
	pub server_name: String,
	/// e.g. `17.0.5035.5`.
	pub product_version: String,
	/// 13 = 2016, 14 = 2017, 15 = 2019, 16 = 2022, 17 = 2025.
	pub major_version: u8,
	/// e.g. `Enterprise Developer Edition (64-bit)`.
	pub edition: String,
	pub engine: Engine,
	/// e.g. `RTM`, `CU10`.
	pub product_level: String,
	/// `Windows` or `Linux`.
	pub host_platform: String,
	/// Login SSMW connected as (`SUSER_SNAME()`).
	pub login: String,
}

impl ServerInfo {
	/// Marketing name of the version, e.g. `SQL Server 2022`.
	pub fn product_name(&self) -> String {
		let year = match self.major_version {
			11 => "2012",
			12 => "2014",
			13 => "2016",
			14 => "2017",
			15 => "2019",
			16 => "2022",
			17 => "2025",
			_ => return format!("SQL Server {}", self.product_version),
		};
		match self.engine {
			Engine::AzureSqlDatabase => "Azure SQL Database".to_owned(),
			Engine::AzureSqlManagedInstance => "Azure SQL Managed Instance".to_owned(),
			_ => format!("SQL Server {year}"),
		}
	}

	/// Online index operations (`REBUILD WITH (ONLINE = ON)`): Enterprise, Developer before 2025 (Enterprise
	/// features), Enterprise Developer, and Azure SQL. Not Standard, Web, Express — nor 2025's Standard Developer.
	pub fn online_index_ops(&self) -> bool {
		match self.engine {
			Engine::AzureSqlDatabase | Engine::AzureSqlManagedInstance => true,
			Engine::Other(_) => false,
			Engine::SqlServer => {
				self.edition.contains("Enterprise")
					|| (self.edition.contains("Developer") && !self.edition.contains("Standard"))
			}
		}
	}
}

/// One server configuration option (`sys.configurations`, what `sp_configure` changes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Configuration {
	pub id: i32,
	pub name: String,
	/// Configured (takes effect at RECONFIGURE or the next restart).
	pub value: i64,
	/// Running now.
	pub value_in_use: i64,
	pub minimum: i64,
	pub maximum: i64,
	pub description: String,
	/// Applies at RECONFIGURE; otherwise at the next restart.
	pub dynamic: bool,
	/// Needs 'show advanced options' to change.
	pub advanced: bool,
}

impl Configuration {
	/// Configured but not running yet (waits for RECONFIGURE or a restart).
	pub fn pending(&self) -> bool {
		// 'min server memory (MB)' always runs with at least 16 while configured 0.
		self.value != self.value_in_use && !(self.name == "min server memory (MB)" && self.value == 0)
	}

	/// Values `sp_configure` accepts: within the range, or 0 (several options' default even below their minimum).
	pub const fn accepts(&self, value: i64) -> bool {
		value == 0 || (value >= self.minimum && value <= self.maximum)
	}

	/// Changed here only by people who know why: SQL Server refuses RECONFIGURE once it is changed.
	pub fn locked(&self) -> bool {
		self.name == "allow updates"
	}
}

/// The options, and whether this login may change them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Configurations {
	pub options: Vec<Configuration>,
	/// ALTER SETTINGS.
	pub can_alter: bool,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn engines_and_names() {
		assert_eq!(Engine::from_engine_edition(3), Engine::SqlServer);
		assert_eq!(Engine::from_engine_edition(5), Engine::AzureSqlDatabase);
		assert_eq!(Engine::from_engine_edition(8), Engine::AzureSqlManagedInstance);
		let info = ServerInfo {
			server_name: "s".into(),
			product_version: "16.0.4135.4".into(),
			major_version: 16,
			edition: "Developer".into(),
			engine: Engine::SqlServer,
			product_level: "RTM".into(),
			host_platform: "Linux".into(),
			login: "sa".into(),
		};
		assert_eq!(info.product_name(), "SQL Server 2022");
		let edition = |e: &str| ServerInfo {
			edition: e.into(),
			..info.clone()
		};
		assert!(edition("Developer Edition (64-bit)").online_index_ops());
		assert!(edition("Enterprise Developer Edition (64-bit)").online_index_ops());
		assert!(edition("Enterprise Edition: Core-based Licensing (64-bit)").online_index_ops());
		assert!(!edition("Standard Developer Edition (64-bit)").online_index_ops());
		assert!(!edition("Standard Edition (64-bit)").online_index_ops());
		assert!(!edition("Express Edition (64-bit)").online_index_ops());
	}
}

/// Where the server keeps files by default (backup dialog, restore relocation).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerPaths {
	/// `InstanceDefaultBackupPath` (SQL Server 2019+), else the `BackupDirectory` registry value.
	pub backup: Option<String>,
	pub data: Option<String>,
	pub log: Option<String>,
	/// Paths use `/` (Linux) rather than `\` (Windows).
	pub linux: bool,
}

impl ServerPaths {
	/// The path separator of the server's file system.
	pub const fn separator(&self) -> char {
		if self.linux { '/' } else { '\\' }
	}

	/// `folder` joined with `file`, with exactly one separator between them.
	pub fn join(&self, folder: &str, file: &str) -> String {
		let sep = self.separator();
		format!("{}{sep}{file}", folder.trim_end_matches(['/', '\\']))
	}

	/// Folder for new backups: the default backup folder, else the data folder.
	pub fn backup_folder(&self) -> String {
		self.backup.clone().or_else(|| self.data.clone()).unwrap_or_else(|| {
			if self.linux {
				"/var/opt/mssql/data".into()
			} else {
				"C:\\".into()
			}
		})
	}
}

#[cfg(test)]
mod paths_tests {
	use super::*;

	#[test]
	fn free_space_comes_from_the_drive_holding_the_path() {
		let drive = |path: &str, free: u64| ServerDrive {
			path: path.into(),
			free_bytes: Some(free),
		};
		let windows = [drive("C:\\", 1), drive("D:\\", 2), drive("D:\\Mounted\\", 3)];
		assert_eq!(free_space(&windows, "d:\\Backup"), Some(2));
		assert_eq!(free_space(&windows, "D:\\Mounted\\x"), Some(3));
		assert_eq!(free_space(&windows, "D:\\Mounted"), Some(3));
		assert_eq!(free_space(&windows, "D:\\MountedOther"), Some(2));
		assert_eq!(free_space(&windows, "D:"), Some(2));
		assert_eq!(free_space(&windows, "E:\\"), None);
		assert_eq!(free_space(&[drive("/", 9)], "/var/opt/mssql"), Some(9));
		assert_eq!(free_space(&[], "/"), None);
	}

	#[test]
	fn joins_with_the_servers_separator() {
		let linux = ServerPaths {
			backup: Some("/var/opt/mssql/backup/".into()),
			linux: true,
			..ServerPaths::default()
		};
		assert_eq!(
			linux.join(&linux.backup_folder(), "a.bak"),
			"/var/opt/mssql/backup/a.bak"
		);
		let windows = ServerPaths {
			data: Some("D:\\Data\\".into()),
			..ServerPaths::default()
		};
		assert_eq!(windows.join(&windows.backup_folder(), "a.bak"), "D:\\Data\\a.bak");
	}
}

/// A file or folder on the SQL Server machine (server file browser).
/// What the Server Properties page shows: facts about the instance, and the settings kept in its registry.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent facts SQL Server reports")]
pub struct ServerProperties {
	pub name: String,
	pub edition: String,
	pub version: String,
	pub level: Option<String>,
	pub update_level: Option<String>,
	pub collation: Option<String>,
	pub clustered: bool,
	/// Always On availability groups are enabled.
	pub hadr: bool,
	pub full_text: bool,
	/// The authentication running now: Windows only (else SQL Server and Windows).
	pub windows_only: bool,
	/// The registry's `LoginMode` (1 Windows only, 2 mixed): what applies after a restart. `None`: not read (not on
	/// Windows, or refused).
	pub login_mode: Option<u8>,
	/// The registry's `AuditLevel`: 0 none, 1 successful logins, 2 failed logins, 3 both.
	pub audit_level: Option<u8>,
	pub linux: bool,
	/// The operating system (2017+).
	pub host: Option<String>,
	/// Needs `VIEW SERVER STATE`.
	pub cpus: Option<i32>,
	pub memory_mb: Option<i64>,
	/// UTC.
	pub started: Option<String>,
	pub data_path: Option<String>,
	pub log_path: Option<String>,
	pub backup_path: Option<String>,
	/// May change the registry (`sysadmin`).
	pub sysadmin: bool,
	pub managed_instance: bool,
}

impl ServerProperties {
	/// The registry can be changed here: SQL Server on Windows, by a sysadmin.
	pub fn registry(&self) -> bool {
		!self.linux && !self.managed_instance && self.sysadmin && self.login_mode.is_some()
	}
}

/// Changes to the settings SQL Server keeps in its registry (each applies after a restart).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RegistryChange {
	/// 1 Windows only, 2 mixed.
	pub login_mode: Option<u8>,
	/// 0–3.
	pub audit_level: Option<u8>,
	pub data_path: Option<String>,
	pub log_path: Option<String>,
	pub backup_path: Option<String>,
}

impl RegistryChange {
	/// What has to be fixed before it can be scripted.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		if self.login_mode.is_some_and(|m| !(1..=2).contains(&m)) {
			out.push("Pick Windows only or SQL Server and Windows authentication.".to_owned());
		}
		if self.audit_level.is_some_and(|a| a > 3) {
			out.push("Pick what login auditing records.".to_owned());
		}
		for path in [&self.data_path, &self.log_path, &self.backup_path]
			.into_iter()
			.flatten()
		{
			if path.trim().is_empty() || path.chars().any(char::is_control) {
				out.push("A default folder needs a path.".to_owned());
			}
		}
		out
	}
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerEntry {
	pub name: String,
	pub directory: bool,
	pub size: u64,
	/// `yyyy-mm-dd hh:mm:ss`.
	pub modified: String,
}

/// A folder's listing; `truncated` when it has more entries than were sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerFolder {
	pub path: String,
	pub entries: Vec<ServerEntry>,
	pub truncated: bool,
}

/// A fixed drive of the SQL Server machine (`C:\`; `/` on Linux) and its free space.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerDrive {
	pub path: String,
	pub free_bytes: Option<u64>,
}

/// Free space of the drive `path` is on: the drive with the longest path that starts it (ignoring case and the
/// kind of slash, as Windows does). `None` when no drive holds it or its free space is unknown.
pub fn free_space(drives: &[ServerDrive], path: &str) -> Option<u64> {
	let norm = |p: &str| p.replace('\\', "/").to_lowercase();
	let path = norm(path);
	drives
		.iter()
		.filter(|d| {
			let root = norm(&d.path);
			!root.is_empty()
				&& (path.starts_with(&root) || path == root.trim_end_matches('/'))
				&& (root.ends_with('/') || path.len() == root.len() || path[root.len()..].starts_with('/'))
		})
		.max_by_key(|d| d.path.len())
		.and_then(|d| d.free_bytes)
}
