//! Builds the wasm app into `apps/ui/pkg`: cargo → wasm-split (`#[lazy]` functions into chunks fetched on
//! first use) → wasm-bindgen → wasm-opt. Trunk runs this as its pre-build hook and copies `pkg` into `dist`;
//! it no longer builds the Rust itself, because the split has to happen between the link and wasm-bindgen.
//! Trunk's post-build hook (`stamp`) then renames the copy to `pkg-<content hash>`: a page loaded before an upgrade
//! must not fetch a chunk of the new build into the old module, and hashed files can be cached for good.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use wasm_split_cli_support::{BernoulliCost, CostModel};

use crate::run::Cmd;

/// The JS module wasm-bindgen generates (and the stem of `<name>_bg.wasm`).
const OUT_NAME: &str = "ssmw-ui";
/// The chunk loader the split main module imports.
const LOADER: &str = "__wasm_split.js";

/// `release`: the size-optimised `wasm-release` profile plus wasm-opt; otherwise a quick debug build.
pub(crate) fn build(root: &Path, release: bool) -> Result<()> {
	// The wasm crate embeds the editor island bundle (wasm-bindgen `module = ...`).
	crate::npm::editor(root)?;
	let profile = if release { "wasm-release" } else { "dev" };
	Cmd::new("cargo")
		.args([
			"build",
			"--locked",
			"-p",
			"ssmw-ui",
			"--lib",
			"--target",
			"wasm32-unknown-unknown",
			"--profile",
			profile,
		])
		.run()?;
	let dir = if release { "wasm-release" } else { "debug" };
	let linked = root
		.join("target/wasm32-unknown-unknown")
		.join(dir)
		.join("ssmw_ui.wasm");
	let input = std::fs::read(&linked).with_context(|| format!("reading {}", linked.display()))?;

	let split_dir = root.join("target/wasm-split");
	let _ = std::fs::remove_dir_all(&split_dir);
	let main = split_dir.join("main.wasm");
	let main_module = format!("./{OUT_NAME}.js");
	let link_name = format!("./{LOADER}");
	let mut options = wasm_split_cli_support::Options::new(&input);
	options.output_dir = &split_dir;
	options.main_out_path = &main;
	options.main_module = &main_module;
	options.link_name = &link_name;
	// Code that several chunks share goes into the first load when the splitter expects it to be needed anyway. Its
	// default (each chunk loaded with a chance of 5%) adds up to "nearly always" over our fifty chunks, and one more
	// screen moved 60 KB into the first load.
	options.cost_model = Some(CostModel::Binary(BernoulliCost {
		request_cost: 16 * 1024,
		load_probability: 0.02,
	}));
	let split = wasm_split_cli_support::transform(options).map_err(|e| anyhow!("wasm-split: {e:?}"))?;

	let pkg = root.join("apps/ui/pkg");
	let _ = std::fs::remove_dir_all(&pkg);
	wasm_bindgen_cli_support::Bindgen::new()
		.input_path(&main)
		.out_name(OUT_NAME)
		.web(true)?
		.typescript(false)
		// The chunks link against the main module's exports by their original names.
		.keep_lld_exports(true)
		.demangle(false)
		.generate(&pkg)
		.context("wasm-bindgen")?;
	let mut wasm = vec![pkg.join(format!("{OUT_NAME}_bg.wasm"))];
	for chunk in &split.split_modules {
		let name = chunk.file_name().context("chunk name")?;
		std::fs::copy(chunk, pkg.join(name))?;
		wasm.push(pkg.join(name));
	}
	std::fs::copy(split_dir.join(LOADER), pkg.join(LOADER)).context("copying the chunk loader")?;

	if release {
		let opt = wasm_opt()?;
		for file in &wasm {
			Cmd::new(&opt.to_string_lossy())
				.args(["-Oz", "--converge"])
				// The features rustc enables by default on wasm32-unknown-unknown (chunks carry no feature section).
				.args([
					"--enable-bulk-memory",
					"--enable-mutable-globals",
					"--enable-nontrapping-float-to-int",
					"--enable-reference-types",
					"--enable-sign-ext",
					"--enable-multivalue",
				])
				.arg(file)
				.arg("-o")
				.arg(file)
				.run()?;
		}
	}
	println!(
		"built {} ({} lazy chunk(s))",
		pkg.strip_prefix(root).unwrap_or(&pkg).display(),
		split.split_modules.len()
	);
	Ok(())
}

/// Binaryen's `wasm-opt`: `$WASM_OPT` or `PATH` (the version CI pins: `.github/actions/setup/action.yml`).
fn wasm_opt() -> Result<PathBuf> {
	if let Some(path) = std::env::var_os("WASM_OPT") {
		return Ok(path.into());
	}
	if crate::run::have("wasm-opt") {
		return Ok("wasm-opt".into());
	}
	bail!("wasm-opt not found: install binaryen (https://github.com/WebAssembly/binaryen/releases) or set WASM_OPT")
}

/// Trunk's post-build hook: renames the staged `pkg` to `pkg-<hash of its files>` and points `index.html` at it.
pub(crate) fn stamp() -> Result<()> {
	let staging =
		PathBuf::from(std::env::var_os("TRUNK_STAGING_DIR").context("TRUNK_STAGING_DIR not set (a trunk hook)")?);
	let pkg = staging.join("pkg");
	let mut files = Vec::new();
	collect(&pkg, &mut files)?;
	files.sort();
	// FNV-1a over names and contents: a cache key, not a security property.
	let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
	for file in &files {
		let name = file.strip_prefix(&pkg).unwrap_or(file).to_string_lossy().into_owned();
		for byte in name.bytes().chain(std::fs::read(file)?) {
			hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
		}
	}
	let name = format!("pkg-{hash:016x}");
	std::fs::rename(&pkg, staging.join(&name))?;
	let index = staging.join("index.html");
	let html = std::fs::read_to_string(&index)?;
	let stamped = html.replace("/pkg/", &format!("/{name}/"));
	if stamped == html {
		bail!("index.html does not reference /pkg/");
	}
	std::fs::write(&index, stamped)?;
	Ok(())
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
	for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
		let path = entry?.path();
		if path.is_dir() {
			collect(&path, out)?;
		} else {
			out.push(path);
		}
	}
	Ok(())
}
