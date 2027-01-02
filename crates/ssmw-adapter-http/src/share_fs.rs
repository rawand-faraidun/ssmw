//! File operations inside a backup share, safe against a share writer (SQL Server, or anyone who can write the
//! shared volume) swapping in symbolic links, hard links, FIFOs or devices.
//!
//! On Unix every file is opened relative to the share folder with `O_NOFOLLOW` (and `O_NONBLOCK`, so a FIFO can't
//! block a thread), then checked through the open handle; an upload grows under a hidden name and is published with `linkat`, which fails instead
//! of replacing an existing file. Elsewhere the same checks run on paths (best effort).

use std::fs::File;
use std::io;
use std::path::Path;
use std::time::Duration;

use ssmw_application::audit::TARGET as AUDIT;
use ssmw_application::uploads::Unfinished;

/// Suffix of uploads in progress (`.<key>.ssmw-upload`).
const UPLOAD_SUFFIX: &str = ".ssmw-upload";
/// An unfinished upload nobody went on with for this long is deleted.
const KEEP_UNFINISHED: Duration = Duration::from_hours(24);

pub(crate) fn temp_name(key: &str) -> String {
	format!(".{key}{UPLOAD_SUFFIX}")
}

fn not_plain() -> io::Error {
	io::Error::new(io::ErrorKind::InvalidInput, "not a plain file")
}

#[cfg(unix)]
mod imp {
	use std::os::fd::OwnedFd;

	use rustix::fs::{self as rfs, AtFlags, FileType, Mode, OFlags};

	use super::{File, Path, io, not_plain};

	fn folder(root: &Path) -> io::Result<OwnedFd> {
		Ok(rfs::open(
			root,
			OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
			Mode::empty(),
		)?)
	}

	/// A symbolic link fails with ELOOP under `O_NOFOLLOW`.
	fn link_refused(e: rustix::io::Errno) -> io::Error {
		if e == rustix::io::Errno::LOOP {
			not_plain()
		} else {
			e.into()
		}
	}

	/// Size of a regular file with one link: a hard link to a file elsewhere (SSMW's own data) is refused too.
	fn plain_size(fd: &OwnedFd) -> io::Result<u64> {
		let st = rfs::fstat(fd)?;
		if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile || st.st_nlink != 1 {
			return Err(not_plain());
		}
		u64::try_from(st.st_size).map_err(|_| not_plain())
	}

	pub(crate) fn open_plain(root: &Path, name: &str) -> io::Result<(File, u64)> {
		let dir = folder(root)?;
		let fd = rfs::openat(
			&dir,
			name,
			OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
			Mode::empty(),
		)
		.map_err(link_refused)?;
		let size = plain_size(&fd)?;
		Ok((File::from(fd), size))
	}

	pub(crate) fn exists(root: &Path, name: &str) -> io::Result<bool> {
		let dir = folder(root)?;
		match rfs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
			Ok(_) => Ok(true),
			Err(rustix::io::Errno::NOENT) => Ok(false),
			Err(e) => Err(e.into()),
		}
	}

	/// The unfinished upload `name`, created when it isn't there, and how much of it has arrived.
	pub(crate) fn open_partial(root: &Path, name: &str) -> io::Result<(File, u64)> {
		let dir = folder(root)?;
		// Readable by SQL Server's account (it restores from it); the umask still applies.
		let mode = Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::ROTH;
		let fd = rfs::openat(
			&dir,
			name,
			OFlags::WRONLY | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
			mode,
		)
		.map_err(link_refused)?;
		let size = plain_size(&fd)?;
		Ok((File::from(fd), size))
	}

	/// Gives the upload `temp` of `size` bytes its name; fails when that name is taken. The file is there even if the
	/// hidden name can't be removed (the sweep does it later).
	pub(crate) fn publish(root: &Path, temp: &str, name: &str, size: u64) -> io::Result<()> {
		let dir = folder(root)?;
		let st = rfs::statat(&dir, temp, AtFlags::SYMLINK_NOFOLLOW)?;
		if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile
			|| st.st_nlink != 1
			|| u64::try_from(st.st_size).ok() != Some(size)
		{
			return Err(not_plain());
		}
		rfs::linkat(&dir, temp, &dir, name, AtFlags::empty())?;
		if let Err(e) = rfs::unlinkat(&dir, temp, AtFlags::empty()) {
			tracing::warn!(error = %e, name, "the upload is in the share, but its temporary name stays");
		}
		Ok(())
	}

	pub(crate) fn remove(root: &Path, name: &str) -> io::Result<()> {
		let dir = folder(root)?;
		Ok(rfs::unlinkat(&dir, name, AtFlags::empty())?)
	}

	#[allow(clippy::useless_conversion, reason = "the field types differ between Unix systems")]
	pub(crate) fn free_space(root: &Path) -> io::Result<u64> {
		let st = rfs::fstatvfs(folder(root)?)?;
		Ok(u64::from(st.f_bavail).saturating_mul(u64::from(st.f_frsize)))
	}
}

#[cfg(not(unix))]
mod imp {
	use super::{File, Path, io, not_plain};

	fn plain(path: &Path) -> io::Result<()> {
		let meta = std::fs::symlink_metadata(path)?;
		if meta.file_type().is_file() {
			Ok(())
		} else {
			Err(not_plain())
		}
	}

	pub(crate) fn open_plain(root: &Path, name: &str) -> io::Result<(File, u64)> {
		let path = root.join(name);
		plain(&path)?;
		let file = File::open(&path)?;
		let meta = file.metadata()?;
		if !meta.is_file() {
			return Err(not_plain());
		}
		Ok((file, meta.len()))
	}

	pub(crate) fn exists(root: &Path, name: &str) -> io::Result<bool> {
		match std::fs::symlink_metadata(root.join(name)) {
			Ok(_) => Ok(true),
			Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
			Err(e) => Err(e),
		}
	}

	pub(crate) fn open_partial(root: &Path, name: &str) -> io::Result<(File, u64)> {
		let path = root.join(name);
		match plain(&path) {
			Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
			_ => {}
		}
		let file = std::fs::OpenOptions::new()
			.write(true)
			.create(true)
			.truncate(false)
			.open(&path)?;
		let size = file.metadata()?.len();
		Ok((file, size))
	}

	/// A hard link fails when the name exists, so nothing is replaced.
	pub(crate) fn publish(root: &Path, temp: &str, name: &str, size: u64) -> io::Result<()> {
		plain(&root.join(temp))?;
		if std::fs::symlink_metadata(root.join(temp))?.len() != size {
			return Err(not_plain());
		}
		std::fs::hard_link(root.join(temp), root.join(name))?;
		if let Err(e) = std::fs::remove_file(root.join(temp)) {
			tracing::warn!(error = %e, name, "the upload is in the share, but its temporary name stays");
		}
		Ok(())
	}

	pub(crate) fn remove(root: &Path, name: &str) -> io::Result<()> {
		std::fs::remove_file(root.join(name))
	}

	/// Not asked here: a full disk stops the upload when it is full.
	#[allow(clippy::unnecessary_wraps, reason = "as on Unix")]
	pub(crate) fn free_space(_root: &Path) -> io::Result<u64> {
		Ok(u64::MAX)
	}
}

pub(crate) use imp::{exists, free_space, open_partial, open_plain, publish, remove};

/// The unfinished uploads in a share.
pub(crate) fn unfinished(root: &Path) -> io::Result<Vec<Unfinished>> {
	Ok(
		std::fs::read_dir(root)?
			.filter_map(Result::ok)
			.filter_map(|entry| {
				let name = entry.file_name().into_string().ok()?;
				let key = name.strip_prefix('.')?.strip_suffix(UPLOAD_SUFFIX)?.to_owned();
				// Not followed: `DirEntry::metadata` describes a link itself.
				let meta = entry.metadata().ok()?;
				Some(Unfinished {
					folder: root.to_owned(),
					key,
					size: meta.len(),
					age: meta.modified().ok()?.elapsed().unwrap_or_default(),
				})
			})
			.collect(),
	)
}

/// Deletes the unfinished uploads nobody went on with for a day. Returns how many.
pub(crate) fn clean_stale_uploads(root: &Path) -> usize {
	clean_older(root, KEEP_UNFINISHED)
}

fn clean_older(root: &Path, than: Duration) -> usize {
	unfinished(root)
		.unwrap_or_default()
		.iter()
		.filter(|u| u.age >= than && remove(root, &temp_name(&u.key)).is_ok())
		.inspect(|u| {
			tracing::info!(target: AUDIT, folder = %root.display(), upload = u.key, bytes = u.size, "unfinished backup file upload expired");
		})
		.count()
}

#[cfg(all(test, unix))]
mod tests {
	use super::*;

	#[test]
	fn links_and_odd_files_are_refused_and_nothing_is_replaced() {
		let root = std::env::temp_dir().join(format!("ssmw-share-fs-{}", std::process::id()));
		std::fs::create_dir_all(&root).expect("dir");
		let root = root.canonicalize().expect("canonical");
		let secret = root.join("secret.key");
		std::fs::write(&secret, b"secret").expect("write");
		std::os::unix::fs::symlink(&secret, root.join("sym.bak")).expect("symlink");
		std::fs::hard_link(&secret, root.join("hard.bak")).expect("hard link");
		std::fs::create_dir(root.join("dir.bak")).expect("dir");
		assert!(open_plain(&root, "sym.bak").is_err(), "symlink");
		assert!(open_plain(&root, "hard.bak").is_err(), "hard link");
		assert!(open_plain(&root, "dir.bak").is_err(), "directory");

		let temp = temp_name("key");
		let (mut file, size) = open_partial(&root, &temp).expect("created");
		assert_eq!(size, 0);
		std::io::Write::write_all(&mut file, b"new").expect("write");
		let (_, size) = open_partial(&root, &temp).expect("opened again");
		assert_eq!(size, 3, "what arrived is still there");
		std::os::unix::fs::symlink(&secret, root.join(temp_name("sym"))).expect("symlink");
		std::fs::hard_link(&secret, root.join(temp_name("hard"))).expect("hard link");
		assert!(open_partial(&root, &temp_name("sym")).is_err(), "symlink");
		assert!(open_partial(&root, &temp_name("hard")).is_err(), "hard link");
		assert_eq!(std::fs::read(&secret).expect("read"), b"secret");
		std::fs::write(root.join("a.bak"), b"old").expect("existing");
		assert!(publish(&root, &temp, "b.bak", 4).is_err(), "not complete");
		assert!(publish(&root, &temp, "a.bak", 3).is_err(), "name taken");
		assert_eq!(std::fs::read(root.join("a.bak")).expect("read"), b"old", "not replaced");
		assert!(
			exists(&root, "sym.bak").expect("exists"),
			"a dangling or not, a link counts as there"
		);
		assert_eq!(clean_stale_uploads(&root), 0, "kept for a day");
		assert_eq!(unfinished(&root).expect("list").len(), 3);
		assert_eq!(clean_older(&root, Duration::ZERO), 3);
		assert!(!exists(&root, &temp).expect("exists"));
		let (_, size) = open_plain(&root, "a.bak").expect("plain file");
		assert_eq!(size, 3);
		let _ = std::fs::remove_dir_all(&root);
	}
}
