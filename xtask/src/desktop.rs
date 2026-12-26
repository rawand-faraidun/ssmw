//! `cargo xtask desktop …`: the desktop app needs the libraries of the system it is built on, so it has its own check.
//! `cargo xtask check` runs it where those libraries are.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, Result, bail};

use crate::run::Cmd;

pub(crate) const CRATE: &str = "ssmw-desktop";

/// Installed into `target/tools` when it is needed, never for the whole computer. Keep it at the version of `tauri`.
const TAURI_CLI: &str = "2.13.1";

pub(crate) fn run(root: &Path, args: &[String]) -> Result<()> {
	let rest = args.get(1..).unwrap_or_default();
	match args.first().map(String::as_str) {
		Some("dev") => {
			screens(root)?;
			Cmd::new("cargo").args(["run", "-p", CRATE, "--"]).args(rest).run()
		}
		Some("screens") => screens(root),
		Some("check") => check(),
		Some("build") => build(root, rest),
		Some("smoke") => smoke(root),
		_ => bail!("usage: cargo xtask desktop dev | check | smoke | build | screens"),
	}
}

/// Linux needs the headers of its web view; macOS and Windows have what it takes.
pub(crate) fn can_build() -> bool {
	!cfg!(target_os = "linux")
		|| std::process::Command::new("pkg-config")
			.args(["--exists", "webkit2gtk-4.1"])
			.status()
			.is_ok_and(|s| s.success())
}

pub(crate) fn check() -> Result<()> {
	Cmd::new("cargo")
		.args([
			"clippy",
			"-p",
			CRATE,
			"--all-targets",
			"--locked",
			"--",
			"-D",
			"warnings",
		])
		.run()?;
	Cmd::new("cargo").args(["test", "-p", CRATE, "--locked"]).run()
}

/// Starts the real app on an empty data folder and lets `apps/desktop/tests/*.js` drive it, twice: the second start
/// finds what the first one left. With `SSMW_TEST_SQL_SERVER` and `MSSQL_SA_PASSWORD` it also works on that server.
fn smoke(root: &Path) -> Result<()> {
	screens(root)?;
	Cmd::new("cargo")
		.args(["build", "-p", CRATE, "--features", "smoke", "--locked"])
		.run()?;
	let app = root.join(format!("target/debug/ssmw-desktop{}", std::env::consts::EXE_SUFFIX));
	let folder = std::env::temp_dir().join(format!("ssmw-smoke-{}", std::process::id()));
	let result = ["FIRST", "SECOND", "THIRD"].iter().try_for_each(|run| {
		println!("{run}");
		let mut started = Cmd::new(&app.to_string_lossy())
			.arg("--data-dir")
			.arg(&folder)
			.env("SSMW_SMOKE", root.join("apps/desktop/tests"))
			.env("SSMW_SMOKE_RUN", run);
		for (from, to) in [("SSMW_TEST_SQL_SERVER", "SERVER"), ("MSSQL_SA_PASSWORD", "PASSWORD")] {
			if let Ok(value) = std::env::var(from) {
				started = started.env(&format!("SSMW_SMOKE_{to}"), value);
			}
		}
		started.run_within(SMOKE_TIME)
	});
	std::fs::remove_dir_all(&folder).with_context(|| format!("removing {}", folder.display()))?;
	result
}

const SMOKE_TIME: Duration = Duration::from_mins(5);

fn build(root: &Path, rest: &[String]) -> Result<()> {
	screens(root)?;
	Cmd::new(&tauri_cli(root)?.to_string_lossy())
		.args(["build", "--ci"])
		.args(rest)
		.dir(root.join("apps/desktop"))
		// Without it the macOS bundler tells Finder how to lay out the disk image, and macOS asks for permission.
		.env("CI", "true")
		.run()
}

fn tauri_cli(root: &Path) -> Result<PathBuf> {
	let tools = root.join("target/tools");
	let program = tools.join(format!("bin/cargo-tauri{}", std::env::consts::EXE_SUFFIX));
	let version = std::process::Command::new(&program).arg("--version").output();
	let current = version.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim().ends_with(TAURI_CLI));
	if !current {
		Cmd::new("cargo")
			.args(["install", "tauri-cli", "--locked", "--version", TAURI_CLI, "--root"])
			.arg(&tools)
			.run()?;
	}
	Ok(program)
}

/// Builds the screens when their source is newer than the last build.
fn screens(root: &Path) -> Result<()> {
	let built = modified(&root.join("apps/ui/dist/index.html"));
	let sources = [
		"apps/ui",
		"crates/ssmw-ui-kit",
		"crates/ssmw-protocol",
		"crates/ssmw-domain",
	];
	if built.is_some_and(|built| sources.iter().all(|dir| newest(&root.join(dir)) <= Some(built))) {
		return Ok(());
	}
	crate::ui()
}

fn modified(path: &Path) -> Option<SystemTime> {
	path.metadata().and_then(|m| m.modified()).ok()
}

/// When a file under `dir` last changed, without what a build writes there.
fn newest(dir: &Path) -> Option<SystemTime> {
	let entries = std::fs::read_dir(dir).ok()?.filter_map(Result::ok);
	entries
		.filter(|e| !matches!(e.file_name().to_str(), Some("dist" | "pkg" | "node_modules" | "target")))
		.filter_map(|e| match e.file_type() {
			Ok(kind) if kind.is_dir() => newest(&e.path()),
			_ => modified(&e.path()),
		})
		.max()
}
