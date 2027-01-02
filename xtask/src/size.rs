//! Size budget gate for the web bundle (`size-budget.toml`).

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Budgets {
	/// Asset kind (`wasm`, `lazy`, `js`, `css`, `font`, `locale`, `total`) → max brotli bytes.
	brotli: BTreeMap<String, u64>,
}

fn kind(file: &str) -> Option<&'static str> {
	match file.rsplit_once('.').map(|(_, e)| e) {
		// `#[lazy]` chunks (wasm-split), fetched on first use: not part of the first load.
		Some("wasm")
			if file
				.rsplit('/')
				.next()
				.is_some_and(|n| n.starts_with("split_") || n.starts_with("chunk_")) =>
		{
			Some("lazy")
		}
		Some("wasm") => Some("wasm"),
		Some("js" | "mjs") => Some("js"),
		Some("css" | "svg") => Some("css"),
		Some("woff2") => Some("font"),
		Some("json") if file.starts_with("locales/") => Some("locale"),
		_ => None,
	}
}

fn brotli_len(data: &[u8]) -> Result<u64> {
	let mut out = Vec::new();
	let params = brotli::enc::BrotliEncoderParams {
		quality: 11,
		lgwin: 22,
		..Default::default()
	};
	brotli::BrotliCompress(&mut &data[..], &mut out, &params)?;
	Ok(out.len() as u64)
}

fn collect(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
	for entry in std::fs::read_dir(dir)? {
		let path = entry?.path();
		if path.is_dir() {
			// Trunk's staging directory is not shipped.
			if path.file_name().is_some_and(|n| n != ".stage") {
				collect(&path, out)?;
			}
		} else {
			out.push(path);
		}
	}
	Ok(())
}

pub(crate) fn check(root: &Path, report: bool) -> Result<()> {
	let budgets: Budgets =
		toml::from_str(&std::fs::read_to_string(root.join("size-budget.toml")).context("reading size-budget.toml")?)?;
	let dist = root.join("apps/ui/dist");
	let mut totals: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
	// Of `lazy` and `locale` files a page loads one at a time: the budget is for the largest.
	let mut largest: BTreeMap<&str, u64> = BTreeMap::new();
	let mut files = Vec::new();
	collect(&dist, &mut files).with_context(|| format!("reading {}", dist.display()))?;
	files.sort();
	for path in files {
		let name = path.strip_prefix(&dist).unwrap_or(&path).to_string_lossy().into_owned();
		let Some(kind) = kind(&name) else { continue };
		let data = std::fs::read(&path)?;
		let br = brotli_len(&data)?;
		if report {
			println!("{:<48} {:>10} raw {:>10} br", name, data.len(), br);
		}
		if matches!(kind, "lazy" | "locale") {
			let most = largest.entry(kind).or_default();
			*most = br.max(*most);
		}
		let t = totals.entry(kind).or_default();
		t.0 += data.len() as u64;
		t.1 += br;
	}
	let total_br: u64 = totals
		.iter()
		.filter(|(k, _)| !matches!(**k, "lazy" | "font" | "locale"))
		.map(|(_, t)| t.1)
		.sum();
	totals.extend(largest.into_iter().map(|(kind, br)| (kind, (0, br))));
	let mut over = Vec::new();
	let mut line = |kind: &str, actual: u64| {
		let budget = budgets.brotli.get(kind).copied();
		let status = match budget {
			Some(b) if actual > b => {
				over.push(format!("{kind}: {actual} > {b}"));
				"OVER"
			}
			Some(_) => "ok",
			None => "-",
		};
		println!(
			"{kind:<6} {:>9} B br  budget {:>9}  {status}",
			actual,
			budget.map_or("-".into(), |b| b.to_string())
		);
	};
	for (kind, (_, br)) in &totals {
		line(kind, *br);
	}
	line("total", total_br);
	if over.is_empty() {
		Ok(())
	} else {
		bail!("size budget exceeded: {}", over.join(", "))
	}
}
