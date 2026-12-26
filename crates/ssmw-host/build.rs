//! Embeds the built screens (`apps/ui/dist`, or `$SSMW_UI_DIST`) into the program, compressed with brotli and gzip and
//! without a third, plain copy of what compresses. Without built screens a placeholder page is embedded, so the server
//! still runs.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

use sha2::{Digest, Sha256};

const PLACEHOLDER: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>SSMW</title></head>\
<body><h1>SSMW</h1><p>The web UI was not built. Run <code>cargo xtask dist</code>.</p></body></html>";

fn main() {
	println!("cargo:rerun-if-env-changed=SSMW_UI_DIST");
	let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
	let dist = env::var_os("SSMW_UI_DIST").map_or_else(|| manifest.join("../../apps/ui/dist"), PathBuf::from);
	let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
	let assets_dir = out.join("assets");
	let _ = fs::remove_dir_all(&assets_dir);
	fs::create_dir_all(&assets_dir).expect("create assets dir");

	let mut files = Vec::new();
	if dist.join("index.html").is_file() {
		println!("cargo:rerun-if-changed={}", dist.display());
		collect(&dist, &dist, &mut files);
	} else {
		println!(
			"cargo:warning=web UI not built ({} missing); embedding placeholder page",
			dist.join("index.html").display()
		);
		files.push(("/index.html".to_owned(), PLACEHOLDER.as_bytes().to_vec()));
	}
	files.sort_by(|a, b| a.0.cmp(&b.0));

	let mut code = String::from("pub(crate) static ASSETS: &[ssmw_adapter_http::Asset] = &[\n");
	for (i, (url, raw)) in files.iter().enumerate() {
		let hash = Sha256::digest(raw);
		let etag: String = hash.iter().take(12).fold(String::new(), |mut s, b| {
			let _ = write!(s, "{b:02x}");
			s
		});
		let compressible = is_compressible(url) && raw.len() > 512;
		let br = compressible
			.then(|| write_variant(&assets_dir, i, "br", &brotli_compress(raw), raw.len()))
			.flatten();
		let gz = compressible
			.then(|| write_variant(&assets_dir, i, "gz", &gzip_compress(raw), raw.len()))
			.flatten();
		// Whoever takes neither gets the gzip copy unpacked (`ssmw_adapter_http::assets`).
		let plain = gz.is_none().then(|| {
			let path = assets_dir.join(format!("{i}.raw"));
			fs::write(&path, raw).expect("write raw");
			path.display().to_string()
		});
		let _ = writeln!(
			code,
			"\tssmw_adapter_http::Asset {{ path: {url:?}, content_type: {ct:?}, etag: \"\\\"{etag}\\\"\", immutable: {imm}, \
			 raw: {raw}, br: {br}, gzip: {gz} }},",
			ct = content_type(url),
			imm = is_hashed(url),
			raw = opt_include(plain.as_deref()),
			br = opt_include(br.as_deref()),
			gz = opt_include(gz.as_deref()),
		);
	}
	code.push_str("];\n");

	// Trunk injects an inline module script that boots the wasm. Allow exactly that script via CSP hashes
	// instead of 'unsafe-inline'.
	let index = files
		.iter()
		.find(|(url, _)| url == "/index.html")
		.map(|(_, raw)| String::from_utf8_lossy(raw));
	let hashes: Vec<String> = index
		.map(|html| {
			inline_scripts(&html)
				.iter()
				.map(|s| format!("'sha256-{}'", base64(&Sha256::digest(s.as_bytes()))))
				.collect()
		})
		.unwrap_or_default();
	let _ = writeln!(
		code,
		"pub(crate) const CSP_SCRIPT_HASHES: &str = {:?};",
		hashes.join(" ")
	);
	fs::write(out.join("assets.rs"), code).expect("write assets.rs");
}

/// Bodies of `<script>` elements without a `src` attribute.
fn inline_scripts(html: &str) -> Vec<&str> {
	let mut out = Vec::new();
	let mut rest = html;
	while let Some(start) = rest.find("<script") {
		let after = &rest[start..];
		let Some(tag_end) = after.find('>') else { break };
		let tag = &after[..tag_end];
		let body_start = start + tag_end + 1;
		let Some(close) = rest[body_start..].find("</script>") else {
			break;
		};
		if !tag.contains("src=") {
			out.push(&rest[body_start..body_start + close]);
		}
		rest = &rest[body_start + close + "</script>".len()..];
	}
	out
}

fn base64(data: &[u8]) -> String {
	const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
	for chunk in data.chunks(3) {
		let b = [
			chunk[0],
			chunk.get(1).copied().unwrap_or(0),
			chunk.get(2).copied().unwrap_or(0),
		];
		let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
		for i in 0..4 {
			if i <= chunk.len() {
				out.push(char::from(TABLE[(n >> (18 - 6 * i)) as usize & 63]));
			} else {
				out.push('=');
			}
		}
	}
	out
}

fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, Vec<u8>)>) {
	for entry in fs::read_dir(dir).expect("read dist") {
		let path = entry.expect("dir entry").path();
		if path.is_dir() {
			collect(root, &path, files);
		} else {
			// Skip pre-compressed siblings and source maps; we compress ourselves.
			let skip = path
				.extension()
				.and_then(|e| e.to_str())
				.is_some_and(|e| e.eq_ignore_ascii_case("br") || e.eq_ignore_ascii_case("gz") || e.eq_ignore_ascii_case("map"));
			if skip {
				continue;
			}
			let rel = path
				.strip_prefix(root)
				.expect("relative")
				.to_string_lossy()
				.replace('\\', "/");
			files.push((format!("/{rel}"), fs::read(&path).expect("read asset")));
		}
	}
}

fn write_variant(dir: &Path, i: usize, ext: &str, data: &[u8], raw_len: usize) -> Option<String> {
	// Only keep a compressed variant when it actually saves at least 5 %.
	if data.len() * 100 >= raw_len * 95 {
		return None;
	}
	let path = dir.join(format!("{i}.{ext}"));
	fs::write(&path, data).expect("write variant");
	Some(path.display().to_string())
}

fn opt_include(path: Option<&str>) -> String {
	path.map_or_else(|| "None".to_owned(), |p| format!("Some(include_bytes!({p:?}))"))
}

fn brotli_compress(data: &[u8]) -> Vec<u8> {
	let mut out = Vec::new();
	let params = brotli::enc::BrotliEncoderParams {
		quality: 11,
		lgwin: 22,
		..Default::default()
	};
	brotli::BrotliCompress(&mut &data[..], &mut out, &params).expect("brotli");
	out
}

fn gzip_compress(data: &[u8]) -> Vec<u8> {
	let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
	enc.write_all(data).expect("gzip");
	enc.finish().expect("gzip")
}

fn is_compressible(url: &str) -> bool {
	!matches!(
		ext(url),
		"png" | "jpg" | "jpeg" | "webp" | "avif" | "woff2" | "gz" | "br" | "zip"
	)
}

/// Trunk emits `name-<16 hex>.ext`; such files never change content and can be cached forever.
/// A content hash in the file name (`main-<hash>.css`) or in a directory (`/pkg-<hash>/…`, the wasm app).
fn is_hashed(url: &str) -> bool {
	url.split('/').any(|segment| {
		let stem = segment.rsplit_once('.').map_or(segment, |(s, _)| s);
		stem
			.rsplit_once('-')
			.is_some_and(|(_, h)| h.len() >= 8 && h.chars().all(|c| c.is_ascii_hexdigit()))
	})
}

fn ext(url: &str) -> &str {
	url.rsplit_once('.').map_or("", |(_, e)| e)
}

fn content_type(url: &str) -> &'static str {
	match ext(url) {
		"html" => "text/html; charset=utf-8",
		"js" | "mjs" => "text/javascript; charset=utf-8",
		"css" => "text/css; charset=utf-8",
		"wasm" => "application/wasm",
		"json" => "application/json",
		"webmanifest" => "application/manifest+json",
		"svg" => "image/svg+xml",
		"png" => "image/png",
		"ico" => "image/x-icon",
		"woff2" => "font/woff2",
		"txt" => "text/plain; charset=utf-8",
		_ => "application/octet-stream",
	}
}
