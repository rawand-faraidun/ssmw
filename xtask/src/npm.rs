//! The npm packages the build needs, without Node or a package manager: `CodeMirror` (bundled into the editor island)
//! and three programs that are native binaries in npm packages — esbuild, TypeScript and Biome.
//!
//! `package-lock.json` beside the editor names every package's address and SHA-512. Each task takes the packages it
//! needs for this machine: downloaded, checked, and unpacked below `target/npm`, where each machine (a Mac and its
//! containers) has its own. `node_modules` beside the editor is a link there. Nothing in a package runs while it is
//! installed. The lock stays a normal npm one, so Dependabot updates it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256, Sha512};

use crate::run::Cmd;

const EDITOR: &str = "apps/ui/js/editor";
const REGISTRY: &str = "https://registry.npmjs.org/";

#[derive(Deserialize)]
struct Lock {
	packages: BTreeMap<String, Package>,
}

/// What `package.json` asks for (also the lock's first entry, as it was when the lock was made).
#[derive(Deserialize, PartialEq, Eq, Default)]
struct Wants {
	#[serde(default)]
	dependencies: BTreeMap<String, String>,
	#[serde(default, rename = "devDependencies")]
	dev_dependencies: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Package {
	#[serde(flatten)]
	wants: Wants,
	#[serde(default)]
	dev: bool,
	#[serde(default)]
	resolved: String,
	#[serde(default)]
	integrity: String,
	#[serde(default)]
	cpu: Vec<String>,
	#[serde(default)]
	os: Vec<String>,
	#[serde(default)]
	libc: Vec<String>,
}

impl Package {
	/// Whether it is for this machine; most are for every one.
	fn fits(&self) -> bool {
		let has = |list: &[String], what: &str| list.is_empty() || list.iter().any(|l| l == what);
		has(&self.os, os()) && has(&self.cpu, cpu()) && has(&self.libc, "glibc")
	}
}

/// This machine in npm's words.
fn os() -> &'static str {
	match std::env::consts::OS {
		"macos" => "darwin",
		"windows" => "win32",
		other => other,
	}
}

fn cpu() -> &'static str {
	match std::env::consts::ARCH {
		"aarch64" => "arm64",
		"x86_64" => "x64",
		other => other,
	}
}

/// Installs every package this machine uses (a new devcontainer: Biome for the Git hook, `node_modules` for editors).
pub(crate) fn all(root: &Path) -> Result<()> {
	install(root, |_, _| true).map(drop)
}

/// Bundles the editor island: `apps/ui/js/editor/dist/editor.js`, which the web crate embeds.
pub(crate) fn editor(root: &Path) -> Result<()> {
	let esbuild = format!("@esbuild/{}-{}", os(), cpu());
	let modules = install(root, |name, package| !package.dev || name == esbuild)?;
	Cmd::new(&program(&modules, &format!("{esbuild}/bin/esbuild"))?)
		.args([
			"src/index.ts",
			"--bundle",
			"--format=esm",
			"--minify",
			"--target=es2022",
			"--legal-comments=none",
			"--outfile=dist/editor.js",
		])
		.dir(root.join(EDITOR))
		.quiet()
		.run()
}

/// Puts one file of browser tests and everything it imports into one script for the desktop app's page
/// (`apps/desktop/tests/e2e/playwright.js` stands in for Playwright there).
pub(crate) fn tests_for_app(root: &Path, spec: &Path, script: &Path) -> Result<()> {
	const START: &str = "addEventListener('load',async()=>{const get=name=>window.__TAURI_INTERNALS__.invoke('smoke',{ask:{do:'setting',name}});\
		globalThis.process={env:{SSMW_E2E_APP:'1',SSMW_E2E_SQL_SERVER:await get('SERVER'),\
		MSSQL_SA_PASSWORD:await get('PASSWORD'),SSMW_E2E_SHARE:await get('SHARE'),\
		SSMW_TEST_KERBEROS_SERVER:await get('DOMAIN')}};";
	let esbuild = format!("@esbuild/{}-{}", os(), cpu());
	let modules = install(root, |name, package| !package.dev || name == esbuild)?;
	let driver = root.join("apps/desktop/tests/e2e/playwright.js");
	Cmd::new(&program(&modules, &format!("{esbuild}/bin/esbuild"))?)
		.arg(spec)
		.args(["--bundle", "--format=iife", "--target=es2022", "--footer:js=})"])
		.arg(format!("--banner:js={START}"))
		.arg(format!("--alias:@playwright/test={}", driver.display()))
		.arg(format!("--alias:node:fs={}", driver.display()))
		.arg(format!("--outfile={}", script.display()))
		.quiet()
		.run()
}

/// Checks the island's types.
pub(crate) fn typecheck(root: &Path) -> Result<()> {
	let typescript = format!("@typescript/typescript-{}-{}", os(), cpu());
	let modules = install(root, |name, package| !package.dev || name == typescript)?;
	Cmd::new(&program(&modules, &format!("{typescript}/lib/tsc"))?)
		.arg("--noEmit")
		.dir(root.join(EDITOR))
		.run()
}

/// Runs Biome on the whole repository.
pub(crate) fn biome(root: &Path, args: &[&str]) -> Result<()> {
	let biome = format!("@biomejs/cli-{}-{}", os(), cpu());
	// The other package has the schema `biome.json` names, for editors.
	let modules = install(root, |name, _| name == biome || name == "@biomejs/biome")?;
	Cmd::new(&program(&modules, &format!("{biome}/biome"))?)
		.args(args)
		.run()
}

fn program(modules: &Path, path: &str) -> Result<String> {
	let program = modules.join(path).with_extension(std::env::consts::EXE_EXTENSION);
	ensure!(
		program.is_file(),
		"package-lock.json has no {path} (on Linux, glibc only)"
	);
	Ok(program.to_string_lossy().into_owned())
}

/// Unpacks the locked packages that are `wanted` (by name) and not there yet; gives their `node_modules`.
fn install(root: &Path, wanted: impl Fn(&str, &Package) -> bool) -> Result<PathBuf> {
	let lock = std::fs::read(root.join(EDITOR).join("package-lock.json")).context("reading package-lock.json")?;
	let store = root.join("target/npm");
	// Another lock, another directory: what is unpacked never changes.
	let name = format!("{}-{}-{}", os(), cpu(), short(&Sha256::digest(&lock)));
	let modules = store.join(&name).join("node_modules");
	let lock: Lock = serde_json::from_slice(&lock).context("package-lock.json")?;
	let wants: Wants =
		serde_json::from_slice(&std::fs::read(root.join(EDITOR).join("package.json"))?).context("package.json")?;
	ensure!(
		lock.packages.get("").is_some_and(|me| me.wants == wants),
		"package.json and package-lock.json differ: update the lock (docs/development.md, \"To change one by hand\")"
	);
	let mut missing = Vec::new();
	for (path, package) in &lock.packages {
		// The first entry is the editor itself.
		if path.is_empty() {
			continue;
		}
		let folder = folder(path)?;
		if package.fits() && wanted(folder, package) && !modules.join(folder).join("package.json").is_file() {
			missing.push((folder, package));
		}
	}
	if !missing.is_empty() {
		std::fs::create_dir_all(&modules)?;
		let archives = download(&store, &missing)?;
		for ((folder, _), archive) in missing.iter().zip(&archives) {
			unpack(archive, &store, &modules.join(folder)).with_context(|| format!("unpacking {folder}"))?;
		}
		println!("installed {} npm packages (no Node needed)", missing.len());
	}
	link(&root.join(EDITOR).join("node_modules"), &name)?;
	Ok(modules)
}

/// Unpacks beside the place and moves it there complete: another run may be doing the same.
fn unpack(archive: &Path, store: &Path, place: &Path) -> Result<()> {
	let new = store.join(format!("unpack-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&new);
	std::fs::create_dir_all(&new)?;
	// Checked already, but nothing but files and folders comes out of it (no links or devices).
	let list = std::process::Command::new("tar").arg("-tvzf").arg(archive).output()?;
	ensure!(list.status.success(), "can't read {}", archive.display());
	let list = String::from_utf8_lossy(&list.stdout);
	ensure!(
		list
			.lines()
			.all(|l| (l.starts_with('-') || l.starts_with('d')) && !l.contains(" link to ")),
		"{} has links or special files",
		archive.display()
	);
	// With today's date (`-m`): a cache of `target/` drops files as old as the ones in a package.
	Cmd::new("tar")
		.arg("-xzmf")
		.arg(archive)
		.arg("-C")
		.arg(&new)
		.args(["--strip-components=1", "--no-same-owner", "--no-same-permissions"])
		.quiet()
		.run()?;
	std::fs::create_dir_all(place.parent().context("no place")?)?;
	if std::fs::rename(&new, place).is_err() {
		// Folders without files are what such a cache left of a package. A complete one is another run's.
		if !place.join("package.json").is_file() {
			let _ = std::fs::remove_dir_all(place);
			let _ = std::fs::rename(&new, place);
		}
		let _ = std::fs::remove_dir_all(&new);
		ensure!(place.join("package.json").is_file(), "can't write {}", place.display());
	}
	Ok(())
}

/// Points `node_modules` at this machine's packages: esbuild, TypeScript and editors look for them there.
fn link(at: &Path, name: &str) -> Result<()> {
	let target = Path::new("../../../../target/npm").join(name).join("node_modules");
	if std::fs::read_link(at).is_ok_and(|now| now == target) {
		return Ok(());
	}
	// A directory is an installation of npm's or an earlier one's.
	if at.symlink_metadata().is_ok_and(|m| m.is_dir()) {
		std::fs::remove_dir_all(at).with_context(|| format!("removing {}", at.display()))?;
	}
	let new = at.with_extension(std::process::id().to_string());
	#[cfg(unix)]
	std::os::unix::fs::symlink(&target, &new)?;
	#[cfg(windows)]
	std::os::windows::fs::symlink_dir(&target, &new)?;
	std::fs::rename(&new, at).with_context(|| format!("linking {}", at.display()))
}

/// A package's name, from its path in the lock: where it goes in `node_modules`.
fn folder(path: &str) -> Result<&str> {
	match path.strip_prefix("node_modules/") {
		Some(folder) if !folder.split(['/', '\\']).any(|part| matches!(part, "" | "." | "..")) => Ok(folder),
		_ => bail!("{path}: not a package's place"),
	}
}

/// The packages' archives, kept under their checksum. Kept ones are checked again: what is in them will run.
fn download(store: &Path, packages: &[(&str, &Package)]) -> Result<Vec<PathBuf>> {
	let mut archives = Vec::new();
	let mut missing = Vec::new();
	let mut curl = Cmd::new("curl").args(["-fsSL", "--globoff", "--retry", "3", "--parallel"]);
	curl = curl.args(["--proto", "=https", "--proto-redir", "=https"]);
	for (name, package) in packages {
		ensure!(
			package.resolved.starts_with(REGISTRY),
			"{name}: only packages from {REGISTRY}"
		);
		let sum = package
			.integrity
			.strip_prefix("sha512-")
			.and_then(|sum| STANDARD.decode(sum).ok())
			.filter(|sum| sum.len() == 64)
			.with_context(|| format!("{name}: no SHA-512 in package-lock.json"))?;
		let archive = store.join(format!("{}.tgz", short(&sum)));
		if !is(&archive, &sum) {
			let part = archive.with_extension(format!("{}.part", std::process::id()));
			curl = curl.arg("-o").arg(&part).arg(&package.resolved);
			missing.push((*name, part, archive.clone(), sum));
		}
		archives.push(archive);
	}
	if !missing.is_empty() {
		curl.run()?;
	}
	for (name, part, archive, sum) in missing {
		if !is(&part, &sum) {
			let _ = std::fs::remove_file(&part);
			bail!("{name}: the download isn't what package-lock.json names (SHA-512)");
		}
		std::fs::rename(part, archive)?;
	}
	Ok(archives)
}

/// Whether the file is there with this SHA-512.
fn is(file: &Path, sum: &[u8]) -> bool {
	std::fs::read(file).is_ok_and(|bytes| Sha512::digest(&bytes).as_slice() == sum)
}

/// Enough of a checksum for a file's name.
fn short(sum: &[u8]) -> String {
	URL_SAFE_NO_PAD.encode(&sum[..18])
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn packages_stay_in_node_modules() {
		assert_eq!(folder("node_modules/@lezer/lr").ok(), Some("@lezer/lr"));
		assert_eq!(folder("node_modules/a/node_modules/b").ok(), Some("a/node_modules/b"));
		for outside in [
			"",
			"a",
			"node_modules/../a",
			"node_modules//a",
			"/node_modules/a",
			"node_modules/..\\a",
		] {
			assert!(folder(outside).is_err(), "{outside}");
		}
	}

	#[test]
	fn only_this_machines_binaries() {
		let package = |os: &[&str], libc: &[&str]| Package {
			wants: Wants::default(),
			dev: false,
			resolved: String::new(),
			integrity: String::new(),
			cpu: Vec::new(),
			os: os.iter().map(ToString::to_string).collect(),
			libc: libc.iter().map(ToString::to_string).collect(),
		};
		assert!(package(&[], &[]).fits());
		assert!(package(&[super::os()], &["glibc"]).fits());
		assert!(!package(&["aix"], &[]).fits());
		assert!(!package(&[], &["musl"]).fits());
	}

	#[test]
	fn a_package_without_its_files_is_unpacked_again() {
		let store = std::env::temp_dir().join(format!("ssmw-npm-test-{}", std::process::id()));
		let package = store.join("package");
		std::fs::create_dir_all(&package).unwrap();
		std::fs::write(package.join("package.json"), "{}").unwrap();
		let archive = store.join("a.tgz");
		Cmd::new("tar")
			.arg("-czf")
			.arg(&archive)
			.arg("-C")
			.arg(&store)
			.arg("package")
			.quiet()
			.run()
			.unwrap();
		// What a cache leaves: the folders.
		let place = store.join("node_modules").join("a");
		std::fs::create_dir_all(place.join("dist")).unwrap();
		unpack(&archive, &store, &place).unwrap();
		assert!(place.join("package.json").is_file());
		// And a complete one stays.
		std::fs::write(place.join("mark"), "").unwrap();
		unpack(&archive, &store, &place).unwrap();
		assert!(place.join("mark").is_file());
		std::fs::remove_dir_all(&store).unwrap();
	}
}
