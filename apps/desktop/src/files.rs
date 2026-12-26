//! Files the user chose in a dialog of the system. The page never sees or names a path: it gets a number for a file
//! that was chosen, and can read or write that one.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

/// Larger files aren't scripts.
const MOST_READ: u64 = 256 * 1_048_576;

/// A chosen file, as the page knows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Chosen {
	pub(crate) file: u32,
	pub(crate) name: String,
	/// To tell files of one name apart; shown, never sent back.
	pub(crate) folder: String,
}

#[derive(Debug, Default)]
pub(crate) struct Files(Mutex<Inner>);

#[derive(Debug, Default)]
struct Inner {
	last: u32,
	known: HashMap<u32, Known>,
	/// Where the next download of the page goes.
	download: Option<PathBuf>,
}

#[derive(Debug)]
struct Known {
	path: PathBuf,
	/// As it was when the page last read or wrote it.
	seen: Option<Stamp>,
	writing: Option<Writing>,
}

/// A file being written goes beside its target first: one that fails half way leaves the old one alone.
#[derive(Debug)]
struct Writing {
	out: File,
	part: PathBuf,
	target: PathBuf,
}

/// Tells whether a file on disk changed.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
	let meta = path.metadata().ok()?;
	Some((meta.modified().ok()?, meta.len()))
}

impl Files {
	fn with<T>(&self, file: u32, act: impl FnOnce(&mut Known) -> io::Result<T>) -> Result<T, String> {
		let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
		let known = inner.known.get_mut(&file).ok_or("this file was not chosen")?;
		act(known).map_err(|e| e.to_string())
	}

	/// Remembers a path the user chose. The same file keeps its number.
	pub(crate) fn choose(&self, path: PathBuf) -> Chosen {
		let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
		let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
		let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
		let known = inner.known.iter().find(|(_, k)| k.path == path).map(|(file, _)| *file);
		let file = known.unwrap_or_else(|| {
			inner.last += 1;
			let file = inner.last;
			let known = Known {
				path,
				seen: None,
				writing: None,
			};
			inner.known.insert(file, known);
			file
		});
		Chosen { file, name, folder }
	}

	pub(crate) fn read(&self, file: u32) -> Result<Vec<u8>, String> {
		self.with(file, |known| {
			let seen = stamp(&known.path);
			if seen.is_some_and(|(_, size)| size > MOST_READ) {
				return Err(io::Error::other("the file is too large"));
			}
			let bytes = std::fs::read(&known.path)?;
			known.seen = seen;
			Ok(bytes)
		})
	}

	/// Whether another program changed the file since the page read or wrote it. A deleted file didn't change.
	pub(crate) fn changed(&self, file: u32) -> Result<bool, String> {
		self.with(file, |known| {
			let now = stamp(&known.path);
			Ok(known.seen.is_some() && now.is_some() && now != known.seen)
		})
	}

	pub(crate) fn begin(&self, file: u32) -> Result<(), String> {
		self.with(file, |known| {
			drop_part(known);
			// Through a link: the file it points at gets the new content, not the link's place.
			let target = std::fs::canonicalize(&known.path).unwrap_or_else(|_| known.path.clone());
			let mut name = target.file_name().unwrap_or_default().to_os_string();
			name.push(format!(".{}.part", std::process::id()));
			let part = target.with_file_name(name);
			let out = new_file(&part, target.exists())?;
			known.writing = Some(Writing { out, part, target });
			Ok(())
		})
	}

	pub(crate) fn piece(&self, file: u32, bytes: &[u8]) -> Result<(), String> {
		self.with(file, |known| {
			let writing = known.writing.as_mut().ok_or(io::ErrorKind::InvalidInput)?;
			writing.out.write_all(bytes)
		})
	}

	pub(crate) fn end(&self, file: u32) -> Result<(), String> {
		self.with(file, |known| {
			let Writing { out, part, target } = known.writing.take().ok_or(io::ErrorKind::InvalidInput)?;
			let done = (|| {
				if let Ok(old) = target.metadata() {
					if old.permissions().readonly() {
						return Err(io::Error::from(io::ErrorKind::PermissionDenied));
					}
					out.set_permissions(old.permissions())?;
				}
				out.sync_all()?;
				drop(out);
				std::fs::rename(&part, &target)
			})();
			if done.is_err() {
				let _ = std::fs::remove_file(&part);
			}
			known.seen = stamp(&known.path);
			done
		})
	}

	pub(crate) fn cancel(&self, file: u32) -> Result<(), String> {
		self.with(file, |known| {
			drop_part(known);
			Ok(())
		})
	}

	/// The page's next download goes into this file.
	pub(crate) fn expect_download(&self, file: u32) -> Result<(), String> {
		let path = self.with(file, |known| Ok(known.path.clone()))?;
		self.0.lock().unwrap_or_else(PoisonError::into_inner).download = Some(path);
		Ok(())
	}

	/// Where a download that starts now goes. None expected: it isn't the user's.
	pub(crate) fn take_download(&self) -> Option<PathBuf> {
		self.0.lock().unwrap_or_else(PoisonError::into_inner).download.take()
	}

	/// Removes what unfinished saves left.
	pub(crate) fn close(&self) {
		let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
		inner.known.values_mut().for_each(drop_part);
	}
}

/// A file that must not be there yet, not even as a link somebody put there. What replaces a file (`private`) is closed
/// to others until it has that file's permissions.
fn new_file(path: &Path, private: bool) -> io::Result<File> {
	let mut options = File::options();
	options.write(true).create_new(true);
	#[cfg(unix)]
	if private {
		std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
	}
	#[cfg(not(unix))]
	let _ = private;
	options.open(path)
}

fn drop_part(known: &mut Known) {
	if let Some(Writing { out, part, .. }) = known.writing.take() {
		drop(out);
		let _ = std::fs::remove_file(part);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn folder(name: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("ssmw-files-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("folder");
		dir
	}

	#[test]
	fn saves_in_pieces_and_notices_changes_by_others() {
		let dir = folder("save");
		let files = Files::default();
		let path = dir.join("query.sql");
		let chosen = files.choose(path.clone());
		assert_eq!(
			(chosen.name.as_str(), chosen.folder),
			("query.sql", dir.display().to_string())
		);
		assert_eq!(files.choose(path.clone()).file, chosen.file);

		files.begin(chosen.file).expect("begin");
		files.piece(chosen.file, b"SELECT ").expect("piece");
		assert!(!path.exists(), "nothing half written under its name");
		files.piece(chosen.file, b"1").expect("piece");
		files.end(chosen.file).expect("end");
		assert_eq!(files.read(chosen.file).expect("read"), b"SELECT 1");
		assert!(!files.changed(chosen.file).expect("known"));
		std::fs::write(&path, "SELECT 1, 2").expect("someone else");
		assert!(files.changed(chosen.file).expect("known"));
		files.read(chosen.file).expect("read");
		assert!(!files.changed(chosen.file).expect("known"));

		files.begin(chosen.file).expect("begin");
		files.piece(chosen.file, b"half").expect("piece");
		files.close();
		assert_eq!(std::fs::read(&path).expect("untouched"), b"SELECT 1, 2");
		assert_eq!(std::fs::read_dir(&dir).expect("folder").count(), 1);
		assert!(files.end(chosen.file).is_err());
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn only_chosen_files_are_reached() {
		let files = Files::default();
		assert!(files.read(1).is_err());
		assert!(files.begin(7).is_err());
		assert!(files.expect_download(1).is_err());
		assert_eq!(files.take_download(), None);
	}

	#[cfg(unix)]
	#[test]
	fn a_half_written_file_is_private_and_never_goes_through_a_link() {
		use std::os::unix::fs::PermissionsExt as _;
		let dir = folder("part");
		let (path, victim) = (dir.join("query.sql"), dir.join("victim"));
		std::fs::write(&path, "old").expect("write");
		std::fs::write(&victim, "keep").expect("write");
		let part = dir.join(format!("query.sql.{}.part", std::process::id()));
		let files = Files::default();
		let file = files.choose(path).file;
		files.begin(file).expect("begin");
		assert_eq!(part.metadata().expect("part").permissions().mode() & 0o777, 0o600);
		files.cancel(file).expect("cancel");
		std::os::unix::fs::symlink(&victim, &part).expect("link");
		assert!(files.begin(file).is_err());
		assert_eq!(std::fs::read(&victim).expect("untouched"), b"keep");
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[cfg(unix)]
	#[test]
	fn a_link_stays_a_link_and_the_mode_stays_too() {
		use std::os::unix::fs::PermissionsExt as _;
		let dir = folder("link");
		let (real, link) = (dir.join("real.sql"), dir.join("link.sql"));
		std::fs::write(&real, "old").expect("write");
		std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).expect("mode");
		std::os::unix::fs::symlink(&real, &link).expect("link");
		let files = Files::default();
		let file = files.choose(link.clone()).file;
		files.begin(file).expect("begin");
		files.piece(file, b"new").expect("piece");
		files.end(file).expect("end");
		assert_eq!(std::fs::read(&real).expect("read"), b"new");
		assert!(link.symlink_metadata().expect("link").file_type().is_symlink());
		assert_eq!(real.metadata().expect("meta").permissions().mode() & 0o777, 0o640);

		std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o440)).expect("mode");
		files.begin(file).expect("begin");
		assert!(files.end(file).is_err(), "a write-protected file stays as it is");
		let _ = std::fs::remove_dir_all(&dir);
	}
}
