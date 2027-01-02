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
		Some("e2e") => e2e(root, rest),
		Some("update") => {
			screens(root)?;
			crate::desktop_update::run(root, &tauri_cli(root)?)
		}
		Some("feed") => match rest {
			[version, folder] => feed(version, Path::new(folder)),
			_ => bail!("usage: cargo xtask desktop feed <version> <folder with the installers>"),
		},
		_ => bail!("usage: cargo xtask desktop dev | check | smoke | e2e | build | screens | feed | update"),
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

/// Starts the real app on an empty data folder and lets `apps/desktop/tests/*.js` drive it, three times: each start
/// finds what the one before left. With `SSMW_TEST_SQL_SERVER` and `MSSQL_SA_PASSWORD` it also works on that server.
fn smoke(root: &Path) -> Result<()> {
	let app = for_scripts(root)?;
	let folder = std::env::temp_dir().join(format!("ssmw-smoke-{}", std::process::id()));
	let result = ["FIRST", "SECOND", "THIRD"].iter().try_for_each(|run| {
		println!("{run}");
		let app = driven(&app, &folder, &root.join("apps/desktop/tests")).env("SSMW_SMOKE_RUN", run);
		// Later starts are like one from the file manager.
		let app = if *run == "FIRST" {
			app
		} else {
			app.arg(folder.join("one.sql"))
		};
		app.run_within(SMOKE_TIME)
	});
	remove(&folder)?;
	result
}

/// Deletes what a test wrote. On Windows the web view's own processes end a moment after the app and hold its files.
fn remove(folder: &Path) -> Result<()> {
	let mut tries = 20;
	loop {
		match std::fs::remove_dir_all(folder) {
			Err(_) if tries > 0 => {
				tries -= 1;
				std::thread::sleep(Duration::from_millis(500));
			}
			done => return done.with_context(|| format!("removing {}", folder.display())),
		}
	}
}

/// The app with the feature that lets a script drive it.
fn for_scripts(root: &Path) -> Result<PathBuf> {
	screens(root)?;
	Cmd::new("cargo")
		.args(["build", "-p", CRATE, "--features", "smoke", "--locked"])
		.run()?;
	Ok(root.join(format!("target/debug/ssmw-desktop{}", std::env::consts::EXE_SUFFIX)))
}

/// It, with data in `folder`, driven by the scripts in `scripts`, with the SQL Server they may use.
pub(crate) fn driven(app: &Path, folder: &Path, scripts: &Path) -> Cmd {
	let mut started = Cmd::new(&app.to_string_lossy())
		.arg("--data-dir")
		.arg(folder)
		.env("SSMW_SMOKE", scripts);
	for (from, to) in [
		("SSMW_TEST_SQL_SERVER", "SERVER"),
		("MSSQL_SA_PASSWORD", "PASSWORD"),
		("SSMW_TEST_KERBEROS_SERVER", "DOMAIN"),
	] {
		if let Ok(value) = std::env::var(from) {
			started = started.env(&format!("SSMW_SMOKE_{to}"), value);
		}
	}
	started
}

/// The browser tests (`tests/e2e/specs`) in the real app, each file in an app of its own. `rest`: names of files, and
/// `-g <pattern>` for the titles. `SSMW_TEST_SHARE=<folder on the SQL Server>=<the same folder here>` lets them move
/// backup files too.
fn e2e(root: &Path, rest: &[String]) -> Result<()> {
	let mut names = Vec::new();
	let mut only = String::new();
	let mut rest = rest.iter();
	while let Some(arg) = rest.next() {
		if arg == "-g" {
			only.clone_from(rest.next().context("-g: which titles?")?);
		} else {
			names.push(arg.trim_end_matches(".spec"));
		}
	}
	let mut specs: Vec<PathBuf> = std::fs::read_dir(root.join("tests/e2e/specs"))?
		.filter_map(|e| e.ok().map(|e| e.path()))
		.filter(|p| p.to_string_lossy().ends_with(".spec.ts"))
		// The web product's ways to sign in, to SSMW and to SQL Server; and what a checker for browsers looks at.
		.filter(|p| {
			!["a11y.spec.ts", "accounts.spec.ts", "entra.spec.ts", "kerberos.spec.ts", "modes.spec.ts"]
				.iter()
				.any(|f| p.ends_with(f))
		})
		.filter(|p| {
			names.is_empty()
				|| names
					.iter()
					.any(|n| p.file_name().is_some_and(|f| f == format!("{n}.spec.ts").as_str()))
		})
		.collect();
	specs.sort();
	anyhow::ensure!(!specs.is_empty(), "no such file in tests/e2e/specs");
	let app = for_scripts(root)?;
	let base = std::env::temp_dir().join(format!("ssmw-e2e-{}", std::process::id()));
	let mut failed = Vec::new();
	for spec in &specs {
		let name = spec.file_name().unwrap_or_default().to_string_lossy().into_owned();
		println!("{name}");
		let (data, scripts) = (base.join("data"), base.join("scripts"));
		std::fs::create_dir_all(&data)?;
		std::fs::create_dir_all(&scripts)?;
		crate::npm::tests_for_app(root, spec, &scripts.join("tests.js"))?;
		let mut run = driven(&app, &data, &scripts).env("SSMW_SMOKE_ONLY", &only);
		if let Some((server, local)) = std::env::var("SSMW_TEST_SHARE")
			.ok()
			.as_deref()
			.and_then(|s| s.split_once('='))
		{
			let shares = serde_json::json!({ "shares": [{ "server": server, "local": local }] });
			std::fs::write(data.join("settings.json"), shares.to_string())?;
			run = run.env("SSMW_SMOKE_SHARE", "1");
		}
		if let Err(error) = run.run_within(E2E_TIME) {
			println!("{error}");
			failed.push(name);
		}
		remove(&base)?;
	}
	anyhow::ensure!(failed.is_empty(), "failed: {}", failed.join(", "));
	Ok(())
}

const E2E_TIME: Duration = Duration::from_mins(10);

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

/// What installed apps read to find a newer version (`apps/desktop/src/updates.rs`): for each system the file that
/// replaces the app, and its signature. The files are named as in a release: `ssmw-desktop-<version>-<system>.<kind>`.
pub(crate) fn feed(version: &str, folder: &Path) -> Result<()> {
	const KINDS: [(&str, &[&str]); 7] = [
		("macos-universal.app.tar.gz", &["darwin-aarch64", "darwin-x86_64"]),
		("windows-x86_64.exe", &["windows-x86_64"]),
		("linux-x86_64.AppImage", &["linux-x86_64", "linux-x86_64-appimage"]),
		("linux-x86_64.deb", &["linux-x86_64-deb"]),
		("linux-aarch64.AppImage", &["linux-aarch64", "linux-aarch64-appimage"]),
		("linux-aarch64.deb", &["linux-aarch64-deb"]),
		// Tried on one kind of Mac only.
		("macos-aarch64.app.tar.gz", &["darwin-aarch64"]),
	];
	let mut platforms = serde_json::Map::new();
	for (kind, systems) in KINDS {
		let name = format!("ssmw-desktop-{version}-{kind}");
		let Ok(signature) = std::fs::read_to_string(folder.join(format!("{name}.sig"))) else {
			continue;
		};
		anyhow::ensure!(folder.join(&name).is_file(), "{name}: a signature without its file");
		let url = format!("{}/releases/download/v{version}/{name}", env!("CARGO_PKG_REPOSITORY"));
		for system in systems {
			platforms.insert(
				(*system).to_owned(),
				serde_json::json!({ "url": url, "signature": signature.trim() }),
			);
		}
	}
	anyhow::ensure!(!platforms.is_empty(), "no signed file in {}", folder.display());
	let feed = serde_json::json!({ "version": version, "platforms": platforms });
	let file = folder.join("ssmw-desktop.json");
	std::fs::write(&file, serde_json::to_string_pretty(&feed)? + "\n")?;
	println!(
		"{}: {}",
		file.display(),
		platforms.keys().cloned().collect::<Vec<_>>().join(", ")
	);
	Ok(())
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
		"crates/ssmw-scripting",
		"crates/ssmw-tabular",
		"crates/ssmw-tsql",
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
