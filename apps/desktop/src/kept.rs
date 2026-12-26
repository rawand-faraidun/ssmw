//! What the page keeps in its browser storage (unsaved scripts, theme, panes), kept by the app.
//!
//! The window forgets everything when the app ends: its address has another port at each start, and storage belongs to
//! an address with its port. So every change comes here too, goes into `page.json`, and is put back before the page
//! starts.

use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;

/// All of it together; the page itself keeps far less.
const MOST_BYTES: usize = 16 * 1_048_576;
/// Changes within this time are written together.
const WRITE_AFTER: Duration = Duration::from_millis(500);

#[derive(Debug)]
pub(crate) struct Kept {
	file: PathBuf,
	values: Mutex<(BTreeMap<String, String>, bool)>,
	changed: Notify,
}

impl Kept {
	/// A file that can't be read is put aside: the app starts, and nothing overwrites what may still be saved by hand.
	pub(crate) fn load(data_dir: &Path) -> Self {
		let file = data_dir.join("page.json");
		let values = match std::fs::read(&file) {
			Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|err| {
				tracing::warn!(%err, "page.json can't be read; it is now page.broken.json");
				let _ = std::fs::rename(&file, data_dir.join("page.broken.json"));
				BTreeMap::new()
			}),
			Err(err) => {
				if err.kind() != io::ErrorKind::NotFound {
					tracing::warn!(%err, "page.json can't be read");
				}
				BTreeMap::new()
			}
		};
		Self {
			file,
			values: Mutex::new((values, false)),
			changed: Notify::new(),
		}
	}

	/// As JSON, for the script that puts it back.
	pub(crate) fn json(&self) -> String {
		let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
		serde_json::to_string(&values.0).unwrap_or_else(|_| "{}".to_owned())
	}

	/// Keeps `value`, or forgets the key.
	pub(crate) fn set(&self, key: String, value: Option<String>) -> Result<(), String> {
		let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
		let (map, dirty) = &mut *values;
		if let Some(value) = value {
			let others: usize = map
				.iter()
				.filter(|(k, _)| **k != key)
				.map(|(k, v)| k.len() + v.len())
				.sum();
			if others + key.len() + value.len() > MOST_BYTES {
				return Err("too much to keep".to_owned());
			}
			map.insert(key, value);
		} else {
			map.remove(&key);
		}
		*dirty = true;
		drop(values);
		self.changed.notify_one();
		Ok(())
	}

	/// Writes changes as they come, until the app ends.
	pub(crate) async fn write_changes(&self) {
		loop {
			self.changed.notified().await;
			tokio::time::sleep(WRITE_AFTER).await;
			self.write();
		}
	}

	/// Writes what isn't written yet.
	pub(crate) fn write(&self) {
		let text = {
			let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
			if !std::mem::take(&mut values.1) {
				return;
			}
			serde_json::to_vec(&values.0).unwrap_or_default()
		};
		if let Err(err) = replace(&self.file, &text) {
			tracing::warn!(%err, "page.json can't be written");
			// The next change, or the end of the app, tries again.
			self.values.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
		}
	}
}

/// Writes a small file of the app's own in one step: after a crash there is the old one or the new one.
pub(crate) fn replace(file: &Path, content: &[u8]) -> io::Result<()> {
	let new = file.with_extension("new");
	let mut options = std::fs::OpenOptions::new();
	options.create(true).truncate(true).write(true);
	#[cfg(unix)]
	std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
	let mut out = options.open(&new)?;
	out.write_all(content)?;
	out.sync_all()?;
	drop(out);
	std::fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn keeps_values_across_starts_and_puts_a_broken_file_aside() {
		let dir = std::env::temp_dir().join(format!("ssmw-kept-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("folder");
		let kept = Kept::load(&dir);
		assert_eq!(kept.json(), "{}");
		kept.write();
		assert!(!dir.join("page.json").exists(), "nothing to write");
		kept.set("ssmw.theme".into(), Some("dark".into())).expect("keep");
		kept.set("ssmw.gone".into(), Some("x".into())).expect("keep");
		kept.set("ssmw.gone".into(), None).expect("forget");
		assert!(kept.set("big".into(), Some("x".repeat(MOST_BYTES))).is_err());
		kept.write();
		assert_eq!(Kept::load(&dir).json(), r#"{"ssmw.theme":"dark"}"#);

		std::fs::write(dir.join("page.json"), "{not json").expect("write");
		assert_eq!(Kept::load(&dir).json(), "{}");
		assert_eq!(
			std::fs::read_to_string(dir.join("page.broken.json")).expect("aside"),
			"{not json"
		);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
