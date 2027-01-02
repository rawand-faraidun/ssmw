//! Files the user chose in a dialog of the system. The page never sees or names a path: it gets a number for a file
//! that was chosen, and can read or write that one. The last scripts and plans are remembered for the next start.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::kept::replace;

/// Larger files aren't scripts.
const MOST_READ: u64 = 256 * 1_048_576;
/// Files in the list of recent ones.
const MOST_RECENT: usize = 12;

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
	/// Scripts and plans that were read or written, newest first.
	recent: Vec<PathBuf>,
	/// Where that list is kept.
	list: Option<PathBuf>,
	/// Files the system asked to open that the page didn't take yet.
	to_open: Vec<PathBuf>,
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

/// Scripts and plans; results and other exports aren't opened again.
fn is_document(path: &Path) -> bool {
	let extension = path.extension().unwrap_or_default();
	extension.eq_ignore_ascii_case("sql") || extension.eq_ignore_ascii_case("sqlplan")
}

impl Inner {
	/// Remembers a path the user chose. The same file keeps its number.
	fn choose(&mut self, path: PathBuf) -> Chosen {
		let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
		let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
		let known = self.known.iter().find(|(_, k)| k.path == path).map(|(file, _)| *file);
		let file = known.unwrap_or_else(|| {
			self.last += 1;
			let file = self.last;
			let known = Known {
				path,
				seen: None,
				writing: None,
			};
			self.known.insert(file, known);
			file
		});
		Chosen { file, name, folder }
	}

	fn used(&mut self, path: &Path, there: bool) {
		if !is_document(path) || there && self.recent.first().is_some_and(|first| first == path) {
			return;
		}
		self.recent.retain(|p| p != path);
		if there {
			self.recent.insert(0, path.to_owned());
			self.recent.truncate(MOST_RECENT);
		}
		self.write_recent();
	}

	fn write_recent(&self) {
		let Some(list) = &self.list else {
			return;
		};
		let paths: Vec<&str> = self.recent.iter().filter_map(|p| p.to_str()).collect();
		let written = serde_json::to_vec(&paths)
			.map_err(io::Error::other)
			.and_then(|text| replace(list, &text));
		if let Err(err) = written {
			tracing::warn!(%err, "the list of recent files can't be written");
		}
	}
}

impl Files {
	/// With the recent files of the last time.
	pub(crate) fn load(data_dir: &Path) -> Self {
		let list = data_dir.join("recent.json");
		let recent = std::fs::read(&list).unwrap_or_default();
		Self(Mutex::new(Inner {
			recent: serde_json::from_slice(&recent).unwrap_or_default(),
			list: Some(list),
			..Inner::default()
		}))
	}

	fn inner(&self) -> MutexGuard<'_, Inner> {
		self.0.lock().unwrap_or_else(PoisonError::into_inner)
	}

	fn with<T>(&self, file: u32, act: impl FnOnce(&mut Known) -> io::Result<T>) -> Result<T, String> {
		let mut inner = self.inner();
		let known = inner.known.get_mut(&file).ok_or("this file was not chosen")?;
		act(known).map_err(|e| e.to_string())
	}

	/// The file was read or written, or it isn't there any more.
	fn used(&self, file: u32, there: bool) {
		let mut inner = self.inner();
		if let Some(path) = inner.known.get(&file).map(|k| k.path.clone()) {
			inner.used(&path, there);
		}
	}

	/// Remembers a path the user chose. The same file keeps its number.
	pub(crate) fn choose(&self, path: PathBuf) -> Chosen {
		self.inner().choose(path)
	}

	pub(crate) fn recent(&self) -> Vec<Chosen> {
		let mut inner = self.inner();
		let paths = inner.recent.clone();
		paths.into_iter().map(|p| inner.choose(p)).collect()
	}

	pub(crate) fn forget_recent(&self) {
		let mut inner = self.inner();
		inner.recent.clear();
		inner.write_recent();
	}

	/// The system wants these opened: they were named at the start, or chosen in the file manager.
	pub(crate) fn wanted(&self, paths: impl IntoIterator<Item = PathBuf>) {
		self.inner().to_open.extend(paths);
	}

	/// Gives the page the files the system wants opened, once.
	pub(crate) fn to_open(&self) -> Vec<Chosen> {
		let mut inner = self.inner();
		let paths = std::mem::take(&mut inner.to_open);
		paths.into_iter().map(|p| inner.choose(p)).collect()
	}

	pub(crate) fn read(&self, file: u32) -> Result<Vec<u8>, String> {
		let mut gone = false;
		let read = self.with(file, |known| {
			let seen = stamp(&known.path);
			gone = seen.is_none();
			if seen.is_some_and(|(_, size)| size > MOST_READ) {
				return Err(io::Error::other("the file is too large"));
			}
			let bytes = std::fs::read(&known.path)?;
			known.seen = seen;
			Ok(bytes)
		});
		if read.is_ok() || gone {
			self.used(file, !gone);
		}
		read
	}

	/// What the file is now, when that isn't what the page last read or wrote: another program changed it, or the page
	/// never read it. The text only tells one change from the next. A deleted file didn't change.
	pub(crate) fn changed(&self, file: u32) -> Result<Option<String>, String> {
		self.with(file, |known| {
			let now = stamp(&known.path).filter(|now| known.seen != Some(*now));
			Ok(now.map(|(at, size)| {
				let at = at.duration_since(UNIX_EPOCH).unwrap_or_default();
				format!("{}.{:09} {size}", at.as_secs(), at.subsec_nanos())
			}))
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
		let ended = self.with(file, |known| {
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
			if done.is_ok() {
				known.seen = stamp(&known.path);
			}
			done
		});
		if ended.is_ok() {
			self.used(file, true);
		}
		ended
	}

	pub(crate) fn cancel(&self, file: u32) -> Result<(), String> {
		self.with(file, |known| {
			drop_part(known);
			Ok(())
		})
	}

	/// Removes what unfinished saves left.
	pub(crate) fn close(&self) {
		let mut inner = self.inner();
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
		assert_eq!(files.changed(chosen.file).expect("known"), None);
		std::fs::write(&path, "SELECT 1, 2").expect("someone else");
		let changed = files.changed(chosen.file).expect("known");
		assert!(changed.is_some());
		assert_eq!(files.changed(chosen.file).expect("known"), changed, "the same change");
		files.read(chosen.file).expect("read");
		assert_eq!(files.changed(chosen.file).expect("known"), None);

		files.begin(chosen.file).expect("begin");
		files.piece(chosen.file, b"half").expect("piece");
		files.close();
		assert_eq!(std::fs::read(&path).expect("untouched"), b"SELECT 1, 2");
		assert_eq!(std::fs::read_dir(&dir).expect("folder").count(), 1);
		assert!(files.end(chosen.file).is_err());
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn recent_files_are_there_at_the_next_start() {
		let dir = folder("recent");
		let files = Files::load(&dir);
		assert_eq!(files.recent().len(), 0);
		for number in 0..MOST_RECENT + 2 {
			let path = dir.join(format!("{number}.sql"));
			std::fs::write(&path, "SELECT 1").expect("write");
			let file = files.choose(path).file;
			files.read(file).expect("read");
		}
		let csv = files.choose(dir.join("rows.csv")).file;
		files.begin(csv).expect("begin");
		files.end(csv).expect("end");
		files.choose(dir.join("only looked at.sql"));

		let files = Files::load(&dir);
		let recent = files.recent();
		assert_eq!(recent.len(), MOST_RECENT);
		assert_eq!(recent[0].name, format!("{}.sql", MOST_RECENT + 1));
		assert!(files.changed(recent[0].file).expect("known").is_some(), "not read yet");
		files.read(recent[3].file).expect("read");
		assert_eq!(files.recent()[0], recent[3]);

		std::fs::remove_file(dir.join(&recent[0].name)).expect("remove");
		assert!(files.read(recent[0].file).is_err());
		assert!(!files.recent().contains(&recent[0]), "it is gone");
		files.forget_recent();
		assert_eq!(Files::load(&dir).recent().len(), 0);
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn the_page_gets_what_the_system_wants_opened_once() {
		let files = Files::default();
		files.wanted([PathBuf::from("/a/one.sql"), PathBuf::from("/a/two.sqlplan")]);
		let names: Vec<_> = files.to_open().into_iter().map(|c| c.name).collect();
		assert_eq!(names, ["one.sql", "two.sqlplan"]);
		assert_eq!(files.to_open().len(), 0);
	}

	#[test]
	fn only_chosen_files_are_reached() {
		let files = Files::default();
		assert!(files.read(1).is_err());
		assert!(files.begin(7).is_err());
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
