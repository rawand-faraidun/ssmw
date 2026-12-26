//! Small process runner with readable errors.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result, bail};

pub(crate) struct Cmd {
	inner: Command,
	display: String,
	quiet: bool,
}

impl Cmd {
	pub(crate) fn new(program: &str) -> Self {
		Self {
			inner: Command::new(program),
			display: program.to_owned(),
			quiet: false,
		}
	}

	pub(crate) fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
		self.display.push(' ');
		self.display.push_str(&arg.as_ref().to_string_lossy());
		self.inner.arg(arg);
		self
	}

	pub(crate) fn args<I, S>(mut self, args: I) -> Self
	where
		I: IntoIterator<Item = S>,
		S: AsRef<OsStr>,
	{
		for a in args {
			self = self.arg(a);
		}
		self
	}

	pub(crate) fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Self {
		self.inner.env(key, value);
		self
	}

	pub(crate) fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
		self.inner.current_dir(dir.into());
		self
	}

	/// Hide stderr/stdout unless the command fails (for chatty tools).
	pub(crate) fn quiet(mut self) -> Self {
		self.quiet = true;
		self
	}

	pub(crate) fn run(mut self) -> Result<()> {
		if self.quiet {
			let out = self
				.inner
				.output()
				.with_context(|| format!("failed to start `{}`", self.display))?;
			if !out.status.success() {
				eprintln!("{}", String::from_utf8_lossy(&out.stdout));
				eprintln!("{}", String::from_utf8_lossy(&out.stderr));
				bail!("`{}` failed ({})", self.display, out.status);
			}
			return Ok(());
		}
		let status = self
			.inner
			.status()
			.with_context(|| format!("failed to start `{}`", self.display))?;
		if !status.success() {
			bail!("`{}` failed ({status})", self.display);
		}
		Ok(())
	}

	/// Runs it, and stops it when it takes longer than `limit`.
	pub(crate) fn run_within(self, limit: std::time::Duration) -> Result<()> {
		let display = self.display.clone();
		let mut child = self.spawn()?;
		let end = std::time::Instant::now() + limit;
		loop {
			if let Some(status) = child.try_wait()? {
				if !status.success() {
					bail!("`{display}` failed ({status})");
				}
				return Ok(());
			}
			if std::time::Instant::now() > end {
				let _ = child.kill();
				let _ = child.wait();
				bail!("`{display}` didn't end within {} seconds", limit.as_secs());
			}
			std::thread::sleep(std::time::Duration::from_millis(100));
		}
	}

	pub(crate) fn spawn(mut self) -> Result<Child> {
		self
			.inner
			.stdin(Stdio::null())
			.spawn()
			.with_context(|| format!("failed to start `{}`", self.display))
	}
}

/// Whether a program is on `PATH`.
pub(crate) fn have(program: &str) -> bool {
	let Some(paths) = std::env::var_os("PATH") else {
		return false;
	};
	std::env::split_paths(&paths).any(|dir| {
		let p = dir.join(program);
		p.is_file() || p.with_extension("exe").is_file()
	})
}
