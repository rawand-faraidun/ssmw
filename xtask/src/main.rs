//! `cargo xtask` — SSMW developer tasks. Run `cargo xtask help`.

#![allow(clippy::print_stdout, reason = "command line tool")]

mod arch;
mod desktop;
mod desktop_update;
mod docs;
mod icons;
mod locales;
mod npm;
mod plan_icons;
mod run;
mod size;
mod wasm;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::run::{Cmd, have};

const HELP: &str = "\
cargo xtask <command>

  doctor            report missing development tools
  fmt               format everything (rustfmt + leptosfmt, Biome, Taplo)
  check [--fast]    run every CI gate locally (--fast skips wasm clippy, deny and size)
  wasm-tests        run the unit tests of what the browser runs as WebAssembly (32 bits), in wasmtime
  arch-check        enforce the layer/dependency rules between crates
  npm               install the npm packages this machine uses (no Node; `node_modules` links to them)
  icons <dir>       write icons.css from an unpacked lucide-static package
  plan-icons        write plan-icons.css (SSMW's own plan operator icons)
  locales           add new texts to the language files, drop gone ones
  docs-check        find links of the documents that lead nowhere
  wiki <dir>        write the user guide (docs/guide) as the pages of the GitHub wiki
  size-check [--report]  compare built web assets with size-budget.toml
  ui                build the editor island and the wasm app (release) into apps/ui/dist
  wasm [--release]  build the wasm app into apps/ui/pkg (trunk's pre-build hook; default: $TRUNK_PROFILE)
  stamp             rename dist's pkg to pkg-<hash> and point index.html at it (trunk's post-build hook)
  dist              ui + release server binary (UI embedded)
  dev               run the server and `trunk serve` with live reload
  desktop dev       run the desktop app from this source (extra arguments go to the app)
  desktop check     clippy and tests of the desktop app, on the system this runs on
  desktop smoke     start the real app and let a script drive it (with SSMW_TEST_SQL_SERVER also on that server)
  desktop build     build the desktop app and its installers for this system (extra arguments go to `cargo tauri build`)
  desktop screens   build the screens if their source changed (the others do that first)
  docker            build the local Docker image ssmw:dev
  seed-db           create the SSMW test fixtures in the dev SQL Server
";

/// Crates compiled to `wasm32-unknown-unknown`.
pub(crate) const WASM_CRATES: &[&str] = &[
	"ssmw-domain",
	"ssmw-protocol",
	"ssmw-tsql",
	"ssmw-showplan",
	"ssmw-scripting",
	"ssmw-tabular",
	"ssmw-ui-kit",
	"ssmw-ui",
];

fn main() -> Result<()> {
	let args: Vec<String> = std::env::args().skip(1).collect();
	let flag = |name: &str| args.iter().any(|a| a == name);
	let root = workspace_root();
	std::env::set_current_dir(&root)?;
	match args.first().map(String::as_str) {
		Some("doctor") => {
			doctor();
			Ok(())
		}
		Some("fmt") => fmt(&root),
		Some("check") => check(&root, flag("--fast")),
		Some("wasm-tests") => wasm_tests(&root),
		Some("arch-check") => arch::check(&root),
		Some("npm") => npm::all(&root),
		Some("icons") => icons::write(&root, args.get(1)),
		Some("plan-icons") => plan_icons::write(&root),
		Some("locales") => locales::run(&root, true),
		Some("docs-check") => docs::check(&root),
		Some("wiki") => docs::wiki(&root, args.get(1)),
		Some("size-check") => size::check(&root, flag("--report")),
		Some("ui") => ui(),
		Some("stamp") => wasm::stamp(),
		Some("wasm") => wasm::build(
			&root,
			flag("--release") || std::env::var("TRUNK_PROFILE").is_ok_and(|p| p == "release"),
		),
		Some("dist") => dist(),
		Some("dev") => dev(),
		Some("desktop") => desktop::run(&root, &args[1..]),
		Some("docker") => Cmd::new("docker")
			.args([
				"buildx",
				"build",
				"-f",
				"docker/Dockerfile",
				"-t",
				"ssmw:dev",
				"--load",
				".",
			])
			.run(),
		Some("seed-db") => seed_db(&root),
		Some("help" | "-h" | "--help") | None => {
			print!("{HELP}");
			Ok(())
		}
		Some(other) => bail!("unknown command `{other}`\n\n{HELP}"),
	}
}

fn workspace_root() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.expect("xtask lives in the workspace root")
		.to_path_buf()
}

const TOOLS: &[(&str, &str)] = &[
	("cargo", "https://rustup.rs"),
	("trunk", "cargo binstall trunk"),
	(
		"wasm-opt",
		"release builds only; binaryen (version: .github/actions/setup/action.yml)",
	),
	("cargo-nextest", "cargo binstall cargo-nextest"),
	("cargo-deny", "cargo binstall cargo-deny"),
	("cargo-machete", "cargo binstall cargo-machete"),
	("leptosfmt", "cargo binstall leptosfmt"),
	("taplo", "cargo binstall taplo-cli"),
	("typos", "cargo binstall typos-cli"),
	(
		"wasmtime",
		".devcontainer/install-tool.sh wasmtime, or https://wasmtime.dev",
	),
	("curl", "your package manager"),
	("docker", "https://docs.docker.com/get-docker/"),
];

fn doctor() {
	let mut missing = 0;
	for (tool, install) in TOOLS {
		if have(tool) {
			println!("ok       {tool}");
		} else {
			missing += 1;
			println!("missing  {tool:<14} → {install}");
		}
	}
	if missing > 0 {
		println!("\n{missing} tool(s) missing — or open the repo in the devcontainer, which has everything.");
	}
}

fn fmt(root: &Path) -> Result<()> {
	// rustfmt first: leptosfmt owns the `view!` macro bodies and must have the last word.
	Cmd::new("cargo").args(["fmt", "--all"]).run()?;
	Cmd::new("leptosfmt")
		.args(["--quiet", "apps/ui/src", "crates/ssmw-ui-kit/src"])
		.run()?;
	Cmd::new("taplo").args(["fmt"]).quiet().run()?;
	npm::biome(root, &["check", "--write", "."])
}

fn check(root: &Path, fast: bool) -> Result<()> {
	let mut failures = Vec::new();
	let mut gate = |name: &str, result: Result<()>| {
		if let Err(err) = result {
			eprintln!("✗ {name}: {err:#}");
			failures.push(name.to_owned());
		} else {
			println!("✓ {name}");
		}
	};
	gate("rustfmt", Cmd::new("cargo").args(["fmt", "--all", "--check"]).run());
	gate(
		"leptosfmt",
		Cmd::new("leptosfmt")
			.args(["--check", "--quiet", "apps/ui/src", "crates/ssmw-ui-kit/src"])
			.run(),
	);
	gate("taplo", Cmd::new("taplo").args(["fmt", "--check"]).quiet().run());
	gate("biome", npm::biome(root, &["check", "."]));
	gate("typescript", npm::typecheck(root));
	gate("typos", Cmd::new("typos").run());
	gate("arch-check", arch::check(root));
	gate("locales", locales::run(root, false));
	gate("docs", docs::check(root));
	gate(
		"clippy",
		Cmd::new("cargo")
			.args([
				"clippy",
				"--workspace",
				"--exclude",
				desktop::CRATE,
				"--all-targets",
				"--locked",
				"--",
				"-D",
				"warnings",
			])
			.run(),
	);
	gate("tests", tests());
	if desktop::can_build() {
		gate("desktop", desktop::check());
	} else {
		println!("- desktop skipped (libwebkit2gtk-4.1-dev is missing)");
	}
	gate(
		"machete",
		Cmd::new("cargo-machete").args(["--skip-target-dir", "."]).run(),
	);
	if !fast {
		// The UI crate embeds the editor island bundle (wasm-bindgen `module = ...`).
		if !root.join("apps/ui/js/editor/dist/editor.js").is_file() {
			gate("editor bundle", npm::editor(root));
		}
		let mut args = vec!["clippy", "--locked", "--target", "wasm32-unknown-unknown"];
		for c in WASM_CRATES {
			args.extend(["-p", c]);
		}
		args.extend(["--", "-D", "warnings"]);
		gate("clippy (wasm)", Cmd::new("cargo").args(args).run());
		gate("tests (wasm)", wasm_tests(root));
		gate(
			"deny",
			Cmd::new("cargo").args(["deny", "--log-level", "error", "check"]).run(),
		);
		if root.join("apps/ui/dist/index.html").is_file() {
			gate("size-check", size::check(root, false));
		} else {
			println!("- size-check skipped (run `cargo xtask ui` first)");
		}
	}
	if failures.is_empty() {
		println!("\nall checks passed");
		Ok(())
	} else {
		bail!("{} check(s) failed: {}", failures.len(), failures.join(", "))
	}
}

fn tests() -> Result<()> {
	if have("cargo-nextest") {
		Cmd::new("cargo")
			.args(["nextest", "run", "--workspace", "--exclude", desktop::CRATE])
			.args(["--locked", "--no-tests=pass"])
			.run()?;
		// nextest doesn't run doctests.
		Cmd::new("cargo")
			.args(["test", "--workspace", "--exclude", desktop::CRATE, "--locked", "--doc"])
			.run()
	} else {
		Cmd::new("cargo")
			.args(["test", "--workspace", "--exclude", desktop::CRATE, "--locked"])
			.run()
	}
}

/// The unit tests of the crates the browser runs, compiled to WebAssembly: numbers there have 32 bits, so a grid's row
/// or a byte count that fits on this machine may not fit in the page. No browser is needed: the parts that talk to one
/// are linked, and only fail when a test calls them.
fn wasm_tests(root: &Path) -> Result<()> {
	const TARGET: &str = "wasm32-wasip1";
	if !have("wasmtime") {
		bail!("wasmtime not found: .devcontainer/install-tool.sh wasmtime");
	}
	let root = root.display();
	// The snapshots of the generated scripts are read from this folder.
	let runner = format!(
		"wasmtime run -W unknown-imports-trap=y --dir={root} --env INSTA_WORKSPACE_ROOT={root} --env INSTA_UPDATE=no"
	);
	let mut args = vec!["test", "--locked", "--quiet", "--no-fail-fast", "--target", TARGET];
	for c in WASM_CRATES {
		args.extend(["-p", c]);
	}
	Cmd::new("cargo")
		.args(args)
		.args(["--lib", "--tests"])
		.env("CARGO_TARGET_WASM32_WASIP1_RUNNER", runner)
		.run()
}

fn ui() -> Result<()> {
	// The pre-build hook (`cargo xtask wasm`) builds the editor island and the split wasm app.
	Cmd::new("trunk").args(["build", "--release"]).dir("apps/ui").run()
}

fn dist() -> Result<()> {
	ui()?;
	Cmd::new("cargo")
		.args(["build", "--release", "--locked", "-p", "ssmw"])
		.run()?;
	println!("built target/release/ssmw (web UI embedded)");
	Ok(())
}

fn dev() -> Result<()> {
	let mut server = Cmd::new("cargo")
		.args(["run", "-p", "ssmw", "--", "serve"])
		.env("SSMW_BIND", "127.0.0.1:8081")
		.env("SSMW_PUBLIC_URL", "http://localhost:8080")
		.env("SSMW_DATA_DIR", ".data")
		// Sign-in is off by default; these apply when running with SSMW_AUTH_MODE=local.
		.env("SSMW_ADMIN_USER", "admin")
		.env("SSMW_ADMIN_PASSWORD", "ssmw-dev-password")
		.spawn()?;
	let trunk = Cmd::new("trunk").args(["serve"]).dir("apps/ui").run();
	let _ = server.kill();
	trunk
}

fn seed_db(root: &Path) -> Result<()> {
	let fixtures = root.join("tests/fixtures/sql");
	let mut files: Vec<_> = std::fs::read_dir(&fixtures)
		.with_context(|| format!("reading {}", fixtures.display()))?
		.filter_map(|e| e.ok().map(|e| e.path()))
		.filter(|p| p.extension().is_some_and(|e| e == "sql"))
		.collect();
	files.sort();
	let server = std::env::var("SSMW_DEV_SQL_SERVER").unwrap_or_else(|_| "localhost,14333".into());
	let password = std::env::var("MSSQL_SA_PASSWORD").context("MSSQL_SA_PASSWORD is not set")?;
	// SQL Server 2017's self-signed certificate has a negative serial number, which go-sqlcmd refuses:
	// `SSMW_DEV_SQLCMD_ENCRYPT=disable` seeds such a server without TLS (SSMW itself connects to it fine).
	let encrypt = std::env::var("SSMW_DEV_SQLCMD_ENCRYPT")
		.ok()
		.filter(|mode| !mode.is_empty());
	for file in files {
		println!("seeding {}", file.display());
		let mut sqlcmd = Cmd::new("sqlcmd").args(["-S", &server, "-U", "sa", "-C", "-b"]);
		if let Some(mode) = &encrypt {
			sqlcmd = sqlcmd.args(["-N", mode]);
		}
		sqlcmd.arg("-i").arg(&file).env("SQLCMDPASSWORD", &password).run()?;
	}
	Ok(())
}
