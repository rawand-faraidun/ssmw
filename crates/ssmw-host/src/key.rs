//! The vault key on the data directory: one SSMW at a time (a lock file), the key checked at start, and its rotation
//! (`ssmw admin rotate-key`).
//!
//! A rotation with the key file writes the new key to `secret.key.new` first, re-seals everything in one SQLite
//! transaction, then renames it over `secret.key`. If it stops in between, the next start finishes it: the data's key
//! check tells which of the two keys the data needs.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::IsTerminal as _;
use std::io::Read as _;
use std::path::Path;

use ssmw_adapter_crypto::{Vault, write_key_file};
use ssmw_adapter_sqlite::SqliteStore;
use ssmw_application::vault_key::{self, KeyCheck};

pub const KEY_FILE: &str = "secret.key";
const NEW_KEY_FILE: &str = "secret.key.new";
const LOCK_FILE: &str = "ssmw.lock";

/// Whether this process holds the data directory.
enum Lock {
	/// Held until the process ends (or the file is dropped).
	Held(File),
	/// Another SSMW holds it.
	Busy,
	/// The file system can't lock files (some network mounts): nothing keeps a second SSMW out.
	Unsupported(String),
}

/// Takes the data directory for this process. Locks are advisory and per machine: an SSMW on another machine (or
/// another VM) sharing the folder isn't seen.
fn lock(data_dir: &Path) -> Result<Lock, String> {
	let path = data_dir.join(LOCK_FILE);
	plain_or_missing(&path)?;
	let file = OpenOptions::new()
		.create(true)
		.truncate(false)
		.write(true)
		.open(&path)
		.map_err(|e| format!("cannot open {}: {e}", path.display()))?;
	Ok(match file.try_lock() {
		Ok(()) => Lock::Held(file),
		Err(TryLockError::WouldBlock) => Lock::Busy,
		Err(TryLockError::Error(e)) => Lock::Unsupported(format!("cannot lock {}: {e}", path.display())),
	})
}

/// The data directory is this process's as long as this lives (or the process does).
#[derive(Debug)]
pub(crate) struct Hold {
	_file: Option<File>,
}

/// For the server: one SSMW per data directory (a key rotation must not run beside it).
pub(crate) fn hold(data_dir: &Path) -> Result<Hold, String> {
	match lock(data_dir)? {
		Lock::Held(file) => Ok(Hold { _file: Some(file) }),
		Lock::Busy => Err(format!("another SSMW is running on {}", data_dir.display())),
		Lock::Unsupported(why) => {
			tracing::warn!("{why}: run only one SSMW on this data directory, and stop it before the key is rotated");
			Ok(Hold { _file: None })
		}
	}
}

/// Refuses a link, folder or device where SSMW keeps a file of its own (the admin commands may run as root).
fn plain_or_missing(path: &Path) -> Result<bool, String> {
	match std::fs::symlink_metadata(path) {
		Ok(meta) if meta.file_type().is_file() => Ok(true),
		Ok(_) => Err(format!("{} is not a plain file: remove it", path.display())),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
		Err(e) => Err(format!("{}: {e}", path.display())),
	}
}

/// Makes a new or renamed file in the data directory survive a power cut.
#[cfg(unix)]
fn sync_dir(data_dir: &Path) -> Result<(), String> {
	File::open(data_dir)
		.and_then(|dir| dir.sync_all())
		.map_err(|e| format!("syncing {}: {e}", data_dir.display()))
}

/// Windows can't open a folder as a file; NTFS writes renames to its own journal.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, reason = "the other systems can fail")]
fn sync_dir(_data_dir: &Path) -> Result<(), String> {
	Ok(())
}

/// At start: finishes a rotation that stopped before its rename, or drops what it left. Not when the key is `given`
/// from somewhere else.
pub(crate) async fn settle(store: &SqliteStore, data_dir: &Path, given: bool) -> Result<(), String> {
	let pending = data_dir.join(NEW_KEY_FILE);
	if given || !plain_or_missing(&pending)? {
		return Ok(());
	}
	// Its text is on disk before the transaction starts, so one that doesn't parse never sealed anything.
	let is_new_key = match Vault::from_file(&pending) {
		Ok(new) => vault_key::is_key(store, &new).await.map_err(|e| e.to_string())?,
		Err(_) => false,
	};
	if is_new_key {
		std::fs::rename(&pending, data_dir.join(KEY_FILE)).map_err(|e| format!("finishing the key rotation: {e}"))?;
		sync_dir(data_dir)?;
		tracing::warn!("finished an interrupted key rotation: {KEY_FILE} is the new key");
	} else {
		std::fs::remove_file(&pending).map_err(|e| format!("removing {NEW_KEY_FILE}: {e}"))?;
		tracing::warn!("dropped {NEW_KEY_FILE} from a key rotation that didn't happen");
	}
	Ok(())
}

/// After the vault is loaded: its key must be the data's. `place`: where it came from, when that isn't the key file.
pub(crate) async fn check(store: &SqliteStore, vault: &Vault, place: Option<&str>) -> Result<(), String> {
	match vault_key::check(store, vault).await.map_err(|e| e.to_string())? {
		KeyCheck::Matches => Ok(()),
		KeyCheck::Recorded => {
			tracing::info!("recorded which vault key this data needs");
			Ok(())
		}
		KeyCheck::Wrong => Err(place.map_or_else(
			|| format!("{KEY_FILE} is not the key this data was sealed with: put back the key file that belongs to it"),
			|place| {
				format!(
					"the key from {place} is not the one this data was sealed with (after a key rotation, start with the \
					 new one)"
				)
			},
		)),
	}
}

/// The key file must be one the rotation can replace: a plain file of the data directory, not a link or a file
/// mounted into it (a Docker secret, a read-only bind mount).
fn replaceable(data_dir: &Path, key_file: &Path) -> Result<(), String> {
	let mounted = || {
		format!(
			"{KEY_FILE} is not a plain file of the data directory (a link or a mounted file): rotate with \
			 SSMW_SECRET_KEY, or replace the mounted key yourself"
		)
	};
	let meta = std::fs::symlink_metadata(key_file).map_err(|e| format!("{KEY_FILE}: {e}"))?;
	if !meta.file_type().is_file() {
		return Err(mounted());
	}
	#[cfg(unix)]
	{
		use std::os::unix::fs::MetadataExt as _;
		let dir = std::fs::metadata(data_dir).map_err(|e| format!("{}: {e}", data_dir.display()))?;
		if dir.dev() != meta.dev() {
			return Err(mounted());
		}
	}
	#[cfg(not(unix))]
	let _ = data_dir;
	Ok(())
}

/// The new key from standard input (a pipe), wiped from memory after use.
fn key_from_stdin() -> Result<zeroize::Zeroizing<String>, String> {
	let stdin = std::io::stdin();
	if stdin.is_terminal() {
		return Err("--new-key-stdin reads a pipe (typed here, the key would show)".into());
	}
	let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(1_024));
	stdin
		.lock()
		.take(1_024)
		.read_to_end(&mut bytes)
		.map_err(|e| format!("reading the key: {e}"))?;
	let text = std::str::from_utf8(&bytes).map_err(|_| "the new key is not text".to_owned())?;
	Ok(zeroize::Zeroizing::new(text.trim().to_owned()))
}

/// `ssmw admin rotate-key`: seals every saved password, script and history entry with a new key.
pub async fn rotate(data_dir: &Path, env_key: Option<&str>, new_key_stdin: bool) -> Result<String, String> {
	let _lock = match lock(data_dir)? {
		Lock::Held(file) => file,
		Lock::Busy => return Err("SSMW is running on this data directory: stop it first, then rotate the key".into()),
		Lock::Unsupported(why) => {
			return Err(format!(
				"{why}: this file system can't tell whether SSMW is running, and a rotation beside it would lose what \
				 it saves meanwhile"
			));
		}
	};
	let db = data_dir.join("ssmw.db");
	let store = SqliteStore::open(&db).map_err(|e| e.to_string())?;
	let key_file = data_dir.join(KEY_FILE);
	let pending = data_dir.join(NEW_KEY_FILE);
	if env_key.is_none() {
		if plain_or_missing(&pending)? {
			return Err(format!(
				"{NEW_KEY_FILE} is left from a rotation that didn't finish: start SSMW once (it finishes or drops it), \
				 then rotate again"
			));
		}
		replaceable(data_dir, &key_file)?;
	} else if !new_key_stdin {
		return Err(
			"with SSMW_SECRET_KEY, make the new key first and keep it where SSMW_SECRET_KEY comes from, then pipe it in \
			 with --new-key-stdin (SSMW never shows it, and the old key stops working)"
				.into(),
		);
	}
	let (old, _) = Vault::existing(env_key, &key_file).map_err(|e| format!("the current key: {e}"))?;
	let text = if new_key_stdin {
		key_from_stdin()?
	} else {
		Vault::new_key_text().map_err(|e| e.to_string())?
	};
	let new = Vault::from_text(&text).map_err(|e| format!("the new key: {e}"))?;
	if vault_key::check(&store, &old).await.map_err(|e| e.to_string())? == KeyCheck::Wrong {
		return Err("the current key doesn't open this data: nothing was changed".into());
	}
	if vault_key::is_key(&store, &new).await.map_err(|e| e.to_string())? {
		return Err("that is already the key of this data".into());
	}
	if env_key.is_none() {
		write_key_file(&pending, &text).map_err(|e| format!("{NEW_KEY_FILE}: {e}"))?;
		sync_dir(data_dir)?;
	}
	let done = match vault_key::rotate(&store, &old, &new).await {
		Ok(done) => done,
		Err(e) => return Err(failed(&store, &new, &pending, env_key.is_some(), &e.to_string()).await),
	};
	let counts = format!(
		"re-sealed {} saved password(s), {} script(s) and {} history entr{}",
		done.logins,
		done.scripts,
		done.history,
		if done.history == 1 { "y" } else { "ies" }
	);
	if env_key.is_some() {
		return Ok(format!(
			"{counts}: start SSMW with the new SSMW_SECRET_KEY (the old one no longer opens this data)"
		));
	}
	std::fs::rename(&pending, &key_file)
		.map_err(|e| format!("replacing {KEY_FILE}: {e} (the next start finishes it)"))?;
	sync_dir(data_dir)?;
	Ok(format!(
		"{counts} with a new {KEY_FILE}: back it up with the data (the old key no longer opens it)"
	))
}

/// A rotation that failed: whether anything changed is asked of the data, not assumed (a failed commit may still
/// have been written). The new key file goes only when the data surely doesn't need it.
async fn failed(store: &SqliteStore, new: &Vault, pending: &Path, from_env: bool, error: &str) -> String {
	match vault_key::is_key(store, new).await {
		Ok(false) => {
			if !from_env {
				let _ = std::fs::remove_file(pending);
			}
			format!("{error}: nothing was changed")
		}
		Ok(true) if from_env => format!("{error}, but the data was sealed with the new key: start SSMW with it"),
		Ok(true) => format!("{error}, but the data was sealed with the new key: start SSMW once (it puts it in place)"),
		Err(_) if from_env => format!(
			"{error}; it is unclear whether the data was sealed with the new key: start SSMW with the old key, and if \
			 it is refused, with the new one"
		),
		Err(_) => format!("{error}; start SSMW once: it keeps whichever key the data needs"),
	}
}
