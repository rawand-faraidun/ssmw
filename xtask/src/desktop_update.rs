//! `cargo xtask desktop update`: tries the way from one version to the next with the real app, its real installer
//! files and a key made for this run. An older SSMW looks for a newer one at a server here, refuses it once with a
//! byte changed, then takes it and starts as the newer one.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

use crate::run::Cmd;

const NEWER: &str = "99.0.0";
const TIME: Duration = Duration::from_mins(3);

/// What the installer tool writes for this system, and how a release calls it. Windows' installer would put SSMW on
/// this computer, so it isn't tried here.
const KIND: (&str, &str, &str) = if cfg!(target_os = "macos") {
	if cfg!(target_arch = "aarch64") {
		("app", "macos/SSMW.app.tar.gz", "macos-aarch64.app.tar.gz")
	} else {
		("app", "macos/SSMW.app.tar.gz", "macos-universal.app.tar.gz")
	}
} else if cfg!(target_arch = "aarch64") {
	("appimage", "appimage/", "linux-aarch64.AppImage")
} else {
	("appimage", "appimage/", "linux-x86_64.AppImage")
};

pub(crate) fn run(root: &Path, tauri: &Path) -> Result<()> {
	if cfg!(windows) {
		bail!("not on Windows: the installer would put this SSMW on the computer");
	}
	let base = std::env::temp_dir().join(format!("ssmw-update-{}", std::process::id()));
	std::fs::create_dir_all(&base)?;
	// An app started through a link (`/var` on a Mac) doesn't update itself.
	let base = base.canonicalize()?;
	let result = update(root, tauri, &base);
	std::fs::remove_dir_all(&base).with_context(|| format!("removing {}", base.display()))?;
	result
}

fn update(root: &Path, tauri: &Path, base: &Path) -> Result<()> {
	let key = base.join("key");
	Cmd::new(&tauri.to_string_lossy())
		.args(["signer", "generate", "--ci", "--password", "only here", "--write-keys"])
		.arg(&key)
		.quiet()
		.run()?;
	let public = std::fs::read_to_string(key.with_extension("pub"))?;
	let listener = TcpListener::bind("127.0.0.1:0")?;
	let address = format!("http://{}", listener.local_addr()?);
	let releases = base.join("releases");
	std::fs::create_dir_all(&releases)?;
	let build = |version: &str| -> Result<PathBuf> {
		let settings = serde_json::json!({
			"version": version,
			"bundle": { "createUpdaterArtifacts": true },
			"plugins": { "updater": { "pubkey": public.trim(), "endpoints": [format!("{address}/ssmw-desktop.json")] } }
		});
		let bundles = root.join("target/debug/bundle");
		// An older file would be taken for this one.
		let _ = std::fs::remove_dir_all(bundles.join("appimage"));
		Cmd::new(&tauri.to_string_lossy())
			.args([
				"build",
				"--ci",
				"--debug",
				"--features",
				"smoke",
				"--bundles",
				KIND.0,
				"--config",
			])
			.arg(settings.to_string())
			.dir(root.join("apps/desktop"))
			.env("CI", "true")
			.env("TAURI_SIGNING_PRIVATE_KEY", &key)
			.env("TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "only here")
			.run()?;
		Ok(bundles)
	};

	let bundles = build(NEWER)?;
	let built = if KIND.1.ends_with('/') {
		image(&bundles.join(KIND.1))?
	} else {
		bundles.join(KIND.1)
	};
	let name = format!("ssmw-desktop-{NEWER}-{}", KIND.2);
	std::fs::copy(&built, releases.join(&name)).with_context(|| built.display().to_string())?;
	std::fs::copy(with(&built, ".sig"), releases.join(with(Path::new(&name), ".sig")))?;
	crate::desktop::feed(NEWER, &releases)?;
	// The feed names the place of a release; here it is this computer.
	let feed = releases.join("ssmw-desktop.json");
	let text = std::fs::read_to_string(&feed)?;
	let place = format!("{}/releases/download/v{NEWER}", env!("CARGO_PKG_REPOSITORY"));
	std::fs::write(&feed, text.replace(&place, &address))?;
	let changed = Arc::new(AtomicBool::new(false));
	let (seen, folder) = (Arc::clone(&changed), releases.clone());
	std::thread::spawn(move || {
		for stream in listener.incoming().flatten() {
			let (seen, folder) = (Arc::clone(&seen), folder.clone());
			// One that says nothing must not keep the others waiting.
			std::thread::spawn(move || {
				if let Err(err) = answer(stream, &folder, &seen) {
					eprintln!("the server for updates: {err}");
				}
			});
		}
	});

	let bundles = build(env!("CARGO_PKG_VERSION"))?;
	let app = if cfg!(target_os = "macos") {
		let app = base.join("SSMW.app");
		// Keeps the links and rights inside.
		Cmd::new("cp")
			.arg("-R")
			.arg(bundles.join("macos/SSMW.app"))
			.arg(&app)
			.run()?;
		app.join("Contents/MacOS/ssmw-desktop")
	} else {
		let app = base.join("SSMW.AppImage");
		std::fs::copy(image(&bundles.join(KIND.1))?, &app)?;
		app
	};
	let (data, scripts) = (base.join("data"), base.join("scripts"));
	std::fs::create_dir_all(&data)?;
	std::fs::create_dir_all(&scripts)?;
	let tests = root.join("apps/desktop/tests");
	std::fs::copy(tests.join("00-driver.js"), scripts.join("00-driver.js"))?;
	std::fs::copy(tests.join("update/10-update.js"), scripts.join("10-update.js"))?;
	crate::desktop::driven(&app, &data, &scripts)
		.env("SSMW_SMOKE_RUN", "UPDATE")
		.env("SSMW_SMOKE_NEWER", NEWER)
		.run_within(TIME)?;
	// The first one ended; the one it started says that it is there.
	let end = Instant::now() + TIME;
	while !data.join("updated.txt").is_file() {
		anyhow::ensure!(Instant::now() < end, "the newer SSMW didn't start");
		std::thread::sleep(Duration::from_millis(200));
	}
	anyhow::ensure!(changed.load(Ordering::Relaxed), "the changed file was never asked for");
	// Its last words, and the files it has open.
	std::thread::sleep(Duration::from_secs(3));
	println!("✓  from {} to {NEWER}", env!("CARGO_PKG_VERSION"));
	Ok(())
}

fn with(path: &Path, ending: &str) -> PathBuf {
	let mut name = path.as_os_str().to_owned();
	name.push(ending);
	PathBuf::from(name)
}

fn image(folder: &Path) -> Result<PathBuf> {
	std::fs::read_dir(folder)
		.with_context(|| folder.display().to_string())?
		.filter_map(|e| e.ok().map(|e| e.path()))
		.find(|p| p.extension().is_some_and(|e| e == "AppImage"))
		.with_context(|| format!("no AppImage in {}", folder.display()))
}

/// One file for each request. The first time, the installer comes with one byte changed.
fn answer(mut stream: TcpStream, folder: &Path, changed: &AtomicBool) -> std::io::Result<()> {
	stream.set_read_timeout(Some(Duration::from_secs(10)))?;
	let mut request = Vec::new();
	let mut piece = [0; 1024];
	while !request.windows(4).any(|w| w == b"\r\n\r\n") {
		let n = stream.read(&mut piece)?;
		if n == 0 {
			break;
		}
		request.extend_from_slice(&piece[..n]);
	}
	let request = String::from_utf8_lossy(&request);
	let name = request.split(' ').nth(1).unwrap_or_default().trim_start_matches('/');
	println!("asked for {name}");
	let Some(mut file) = (!name.contains(['/', '\\']))
		.then(|| std::fs::read(folder.join(name)).ok())
		.flatten()
	else {
		return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
	};
	if name != "ssmw-desktop.json" && !changed.swap(true, Ordering::Relaxed) {
		let middle = file.len() / 2;
		file[middle] ^= 1;
	}
	write!(
		stream,
		"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
		file.len()
	)?;
	stream.write_all(&file)
}
