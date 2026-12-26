//! The log of an app nobody sees a terminal of: `logs/ssmw.log` in the data folder, and the one before it.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use tracing_subscriber::fmt::MakeWriter;

/// A full file becomes `ssmw.old.log`, so there are never more than two.
const MOST_BYTES: u64 = 5 * 1_048_576;

#[derive(Debug)]
pub(crate) struct LogFile {
	folder: PathBuf,
	most: u64,
	now: Mutex<(File, u64)>,
}

impl LogFile {
	pub(crate) fn open(data_dir: &Path) -> io::Result<Self> {
		Self::with_limit(data_dir.join("logs"), MOST_BYTES)
	}

	fn with_limit(folder: PathBuf, most: u64) -> io::Result<Self> {
		std::fs::create_dir_all(&folder)?;
		let file = OpenOptions::new()
			.create(true)
			.append(true)
			.open(folder.join("ssmw.log"))?;
		let size = file.metadata()?.len();
		Ok(Self {
			folder,
			most,
			now: Mutex::new((file, size)),
		})
	}

	fn append(&self, line: &[u8]) -> io::Result<()> {
		let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
		if now.1 > 0 && now.1 + line.len() as u64 > self.most {
			let path = self.folder.join("ssmw.log");
			// Fails on Windows while someone reads the old file; then this one goes on.
			if std::fs::rename(&path, self.folder.join("ssmw.old.log")).is_ok() {
				*now = (File::create(&path)?, 0);
			}
		}
		now.0.write_all(line)?;
		now.1 += line.len() as u64;
		Ok(())
	}
}

/// One line of the log. `tracing` hands over each event as a whole.
#[derive(Debug)]
pub(crate) struct Line<'a>(&'a LogFile);

impl Write for Line<'_> {
	fn write(&mut self, line: &[u8]) -> io::Result<usize> {
		self.0.append(line)?;
		Ok(line.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

impl<'a> MakeWriter<'a> for LogFile {
	type Writer = Line<'a>;

	fn make_writer(&'a self) -> Line<'a> {
		Line(self)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn keeps_two_files_and_no_more() {
		let folder = std::env::temp_dir().join(format!("ssmw-log-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&folder);
		let log = LogFile::with_limit(folder.clone(), 30).expect("open");
		for n in 0..10 {
			writeln!(log.make_writer(), "line number {n}").expect("write");
		}
		drop(log);
		let read = |name: &str| std::fs::read_to_string(folder.join(name)).expect("read");
		assert_eq!(read("ssmw.log"), "line number 8\nline number 9\n");
		assert_eq!(read("ssmw.old.log"), "line number 6\nline number 7\n");
		assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 2);

		// The next start goes on where this one stopped.
		let again = LogFile::with_limit(folder.clone(), 1000).expect("open");
		writeln!(again.make_writer(), "more").expect("write");
		assert!(read("ssmw.log").ends_with("line number 9\nmore\n"));
		let _ = std::fs::remove_dir_all(&folder);
	}
}
