//! What the web product takes from its environment, set in the app's Settings and kept in `settings.json`. SSMW reads
//! it at its start, so a change needs another one.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ssmw_application::shares::{Share, Shares};
use ssmw_application::targets::TargetPolicy;
use ssmw_domain::audit::AuditLevel;
use ssmw_domain::entra::is_client_id;
use ssmw_host::{EntraOptions, HostConfig};
use tauri::{AppHandle, State, WebviewWindow};

use crate::closing::Then;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Options {
	read_only: bool,
	query_history: bool,
	/// `off`, `admin` or `all`.
	audit: String,
	/// 0: for good.
	audit_keep_days: u32,
	max_rows: u64,
	/// Seconds a script may run; 0: no limit.
	query_timeout: u64,
	allowed_targets: String,
	/// Empty: Microsoft's own for tools.
	entra_client_id: String,
	shares: Vec<Folder>,
}

/// A folder both SQL Server and this computer reach.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Folder {
	/// As SQL Server names it.
	server: String,
	local: PathBuf,
}

impl Default for Options {
	fn default() -> Self {
		let host = HostConfig::new(PathBuf::new());
		Self {
			read_only: host.read_only,
			query_history: host.query_history,
			audit: host.audit.code().to_owned(),
			audit_keep_days: host.audit_keep_days,
			max_rows: host.max_rows,
			query_timeout: 0,
			allowed_targets: "*".to_owned(),
			entra_client_id: String::new(),
			shares: Vec::new(),
		}
	}
}

impl Options {
	/// A file that can't be read is an error: with the defaults, SSMW would allow what somebody switched off.
	pub(crate) fn load(data_dir: &Path) -> Result<Self, String> {
		let file = data_dir.join(FILE);
		let options: Self = match std::fs::read(&file) {
			Ok(text) => serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", file.display()))?,
			Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
			Err(err) => return Err(format!("{}: {err}", file.display())),
		};
		options.check().map_err(|e| format!("{}: {e}", file.display()))?;
		Ok(options)
	}

	fn check(&self) -> Result<(TargetPolicy, AuditLevel), String> {
		let targets = TargetPolicy::parse(&self.allowed_targets).map_err(|e| e.to_string())?;
		let audit = AuditLevel::parse(&self.audit).ok_or("what to record is off, admin or all")?;
		if self.max_rows == 0 {
			return Err("at least one row is kept".to_owned());
		}
		let client_id = self.entra_client_id.trim();
		if !client_id.is_empty() && !is_client_id(client_id) {
			return Err(format!("`{client_id}` is not a client ID: that is a GUID"));
		}
		Ok((targets, audit))
	}

	pub(crate) fn apply(&self, config: HostConfig) -> Result<HostConfig, String> {
		let (targets, audit) = self.check()?;
		Ok(HostConfig {
			read_only: self.read_only,
			query_history: self.query_history,
			audit,
			audit_keep_days: self.audit_keep_days,
			max_rows: self.max_rows,
			query_timeout: (self.query_timeout > 0).then(|| Duration::from_secs(self.query_timeout)),
			targets,
			shares: self.shares()?,
			entra: EntraOptions {
				client_id: Some(self.entra_client_id.clone()),
				authority: None,
			},
			..config
		})
	}

	/// The folders that are there: one on a drive that isn't connected must not keep SSMW from starting.
	fn shares(&self) -> Result<Shares, String> {
		let there = self.shares.iter().filter(|folder| {
			let there = folder.local.is_dir();
			if !there {
				tracing::warn!(folder = %folder.local.display(), "this backup folder isn't there; it is left out");
			}
			there
		});
		let shares = there.map(|folder| Share {
			server_path: folder.server.trim().trim_end_matches(['/', '\\']).to_owned(),
			local: folder.local.clone(),
		});
		Shares::checked(shares.collect()).map_err(|e| e.to_string())
	}
}

const FILE: &str = "settings.json";

#[derive(Debug)]
pub(crate) struct Chosen {
	data_dir: PathBuf,
	/// What SSMW started with.
	running: Options,
	next: Mutex<Options>,
	/// Folders the user picked in a dialog. The page can't name others.
	picked: Mutex<Vec<PathBuf>>,
}

impl Chosen {
	pub(crate) fn new(data_dir: &Path, running: Options) -> Self {
		Self {
			data_dir: data_dir.to_owned(),
			next: Mutex::new(running.clone()),
			running,
			picked: Mutex::default(),
		}
	}

	fn save(&self, options: Options) -> Result<bool, String> {
		options.check()?;
		let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
		let picked = self.picked.lock().unwrap_or_else(PoisonError::into_inner);
		for folder in &options.shares {
			let known = next
				.shares
				.iter()
				.map(|f| &f.local)
				.chain(&*picked)
				.any(|p| *p == folder.local);
			if !known {
				return Err("this folder was not chosen".to_owned());
			}
			if folder.server.trim().is_empty() {
				return Err("how SQL Server names the folder is missing".to_owned());
			}
		}
		let text = serde_json::to_vec_pretty(&options).map_err(|e| e.to_string())?;
		crate::kept::replace(&self.data_dir.join(FILE), &text).map_err(|e| e.to_string())?;
		*next = options;
		Ok(*next != self.running)
	}
}

/// What the page shows.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Shown {
	options: Options,
	/// Something changed since the start.
	restart: bool,
	data_folder: PathBuf,
}

#[tauri::command]
pub(crate) async fn app_options(chosen: State<'_, Chosen>) -> Result<Shown, String> {
	let options = chosen.next.lock().unwrap_or_else(PoisonError::into_inner).clone();
	Ok(Shown {
		restart: options != chosen.running,
		options,
		data_folder: chosen.data_dir.clone(),
	})
}

/// Keeps them for the next start. Returns whether they differ from what runs now.
#[tauri::command]
pub(crate) async fn set_app_options(chosen: State<'_, Chosen>, options: Options) -> Result<bool, String> {
	chosen.save(options)
}

/// Asks for a folder on this computer.
#[tauri::command]
pub(crate) async fn choose_folder(window: WebviewWindow, chosen: State<'_, Chosen>) -> Result<Option<PathBuf>, String> {
	let folder = crate::dialogs::folder(&window).await;
	if let Some(folder) = &folder {
		chosen
			.picked
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.push(folder.clone());
	}
	Ok(folder)
}

/// Ends SSMW and starts it again, after the same question as closing.
#[tauri::command]
pub(crate) async fn restart_app(app: AppHandle) -> Result<(), String> {
	if crate::closing::request(&app, Then::StartAgain) {
		app.request_restart();
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn dir(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("ssmw-options-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("folder");
		dir
	}

	#[test]
	fn kept_for_the_next_start() {
		let dir = dir("keep");
		let first = Options::load(&dir).expect("the defaults");
		assert_eq!(first, Options::default());
		let chosen = Chosen::new(&dir, first.clone());
		let changed = Options {
			read_only: true,
			query_timeout: 60,
			..first.clone()
		};
		assert!(chosen.save(changed.clone()).expect("saved"), "needs another start");
		assert_eq!(Options::load(&dir).expect("read"), changed);
		let config = changed.apply(HostConfig::new(dir.clone())).expect("a configuration");
		assert!(config.read_only);
		assert_eq!(config.query_timeout, Some(Duration::from_secs(60)));
		assert!(!chosen.save(first).expect("saved"), "as it runs now");
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn what_makes_no_sense_is_refused() {
		let dir = dir("refuse");
		let chosen = Chosen::new(&dir, Options::default());
		let refused = |change: fn(&mut Options)| {
			let mut options = Options::default();
			change(&mut options);
			chosen.save(options).is_err()
		};
		assert!(refused(|o| "some".clone_into(&mut o.audit)));
		assert!(refused(|o| o.max_rows = 0));
		assert!(refused(|o| o.allowed_targets = "10.0.0.0/99".into()));
		assert!(refused(|o| o.entra_client_id = "mine".into()));
		assert!(
			refused(|o| {
				o.shares = vec![Folder {
					server: "/backup".into(),
					local: std::env::temp_dir(),
				}];
			}),
			"a folder nobody picked"
		);
		assert!(!dir.join(FILE).exists());
		std::fs::write(dir.join(FILE), "{ \"readOnly\": ").expect("write");
		assert!(Options::load(&dir).is_err(), "never the defaults for a broken file");
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn a_folder_that_is_gone_is_left_out() {
		let dir = dir("shares");
		let chosen = Chosen::new(&dir, Options::default());
		chosen.picked.lock().expect("lock").push(dir.clone());
		let folder = |local: PathBuf| Folder {
			server: "/var/opt/mssql/backup".into(),
			local,
		};
		let options = Options {
			shares: vec![folder(dir.clone())],
			..Options::default()
		};
		chosen.save(options.clone()).expect("a picked folder");
		assert_eq!(options.shares().expect("shares").local_folders().len(), 1);
		let gone = Options {
			shares: vec![folder(dir.join("gone"))],
			..Options::default()
		};
		assert_eq!(gone.shares().expect("shares").local_folders().len(), 0);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
