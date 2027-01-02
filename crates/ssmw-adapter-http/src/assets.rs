//! Serving the embedded, pre-compressed web UI.

use std::io::{Read as _, Write as _};
use std::sync::{Arc, OnceLock};

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

use crate::AppState;

/// One embedded file. Generated at build time by `crates/ssmw-host/build.rs`.
#[derive(Debug)]
pub struct Asset {
	/// URL path, starting with `/`.
	pub path: &'static str,
	pub content_type: &'static str,
	/// Strong `ETag` value including quotes.
	pub etag: &'static str,
	/// File names with a content hash may be cached forever.
	pub immutable: bool,
	pub stored: Stored,
	/// Made when the first client asks for it. Browsers take brotli only over HTTPS and from this computer.
	pub gzip: OnceLock<Bytes>,
}

/// How the program carries a file: once, in the form that is smallest.
#[derive(Debug, Clone, Copy)]
pub enum Stored {
	Plain(&'static [u8]),
	Brotli(&'static [u8]),
}

pub(crate) async fn serve(
	State(state): State<Arc<AppState>>,
	method: Method,
	uri: Uri,
	headers: HeaderMap,
) -> Response {
	if method != Method::GET && method != Method::HEAD {
		return StatusCode::METHOD_NOT_ALLOWED.into_response();
	}
	let assets = state.config.assets;
	let path = uri.path();
	let asset = find(assets, path).or_else(|| {
		// Client-side routes fall back to the app shell; missing files with an extension are real 404s.
		let last = path.rsplit('/').next().unwrap_or_default();
		if last.contains('.') {
			None
		} else {
			find(assets, "/index.html")
		}
	});
	let Some(asset) = asset else {
		return StatusCode::NOT_FOUND.into_response();
	};
	respond(asset, &headers, method == Method::HEAD).await
}

fn find(assets: &'static [Asset], path: &str) -> Option<&'static Asset> {
	let path = if path == "/" { "/index.html" } else { path };
	assets.iter().find(|a| a.path == path)
}

async fn respond(asset: &'static Asset, req: &HeaderMap, head_only: bool) -> Response {
	let cache = if asset.immutable {
		"public, max-age=31536000, immutable"
	} else {
		"no-cache"
	};
	if req
		.get(header::IF_NONE_MATCH)
		.is_some_and(|v| v.as_bytes() == asset.etag.as_bytes())
	{
		return (
			StatusCode::NOT_MODIFIED,
			[(header::ETAG, asset.etag), (header::CACHE_CONTROL, cache)],
		)
			.into_response();
	}
	let accept = req
		.get(header::ACCEPT_ENCODING)
		.and_then(|v| v.to_str().ok())
		.unwrap_or_default();
	let (body, encoding) = match asset.stored {
		Stored::Plain(raw) => (Bytes::from_static(raw), None),
		Stored::Brotli(br) if accepts(accept, "br") => (Bytes::from_static(br), Some("br")),
		Stored::Brotli(br) => {
			let gzip = accepts(accept, "gzip");
			let made = tokio::task::spawn_blocking(move || if gzip { gzipped(asset, br) } else { unpacked(br) }).await;
			match made.map_err(std::io::Error::other).flatten() {
				Ok(body) => (body, gzip.then_some("gzip")),
				Err(err) => {
					tracing::error!(%err, path = asset.path, "embedded file can't be unpacked");
					return StatusCode::INTERNAL_SERVER_ERROR.into_response();
				}
			}
		}
	};
	let length = body.len();
	let mut res = Response::new(if head_only { Body::empty() } else { Body::from(body) });
	let h = res.headers_mut();
	h.insert(header::CONTENT_TYPE, HeaderValue::from_static(asset.content_type));
	h.insert(header::ETAG, HeaderValue::from_static(asset.etag));
	h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
	h.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
	h.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
	if let Some(encoding) = encoding {
		h.insert(header::CONTENT_ENCODING, HeaderValue::from_static(encoding));
	}
	res
}

fn unpacked(br: &[u8]) -> std::io::Result<Bytes> {
	let mut raw = Vec::with_capacity(br.len() * 4);
	brotli_decompressor::Decompressor::new(br, 64 * 1024).read_to_end(&mut raw)?;
	Ok(raw.into())
}

fn gzipped(asset: &Asset, br: &[u8]) -> std::io::Result<Bytes> {
	if let Some(made) = asset.gzip.get() {
		return Ok(made.clone());
	}
	let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
	gzip.write_all(&unpacked(br)?)?;
	let made = Bytes::from(gzip.finish()?);
	Ok(asset.gzip.get_or_init(|| made).clone())
}

fn accepts(header: &str, encoding: &str) -> bool {
	header.split(',').any(|part| {
		let mut it = part.split(';');
		let name = it.next().unwrap_or_default().trim();
		let rejected = it.any(|p| p.trim().replace(' ', "") == "q=0");
		name.eq_ignore_ascii_case(encoding) && !rejected
	})
}

#[cfg(test)]
mod tests {
	use std::io::Read as _;
	use std::sync::OnceLock;

	use axum::body::to_bytes;
	use axum::http::{HeaderMap, HeaderValue, StatusCode, header};

	use super::{Asset, Stored, accepts, respond};

	/// `<html>app</html>`, compressed with brotli.
	const PAGE_BR: &[u8] = b"\xf0\x00\x10<html>app</html>\x03";

	static PAGE: Asset = Asset {
		path: "/index.html",
		content_type: "text/html",
		etag: "\"1\"",
		immutable: false,
		stored: Stored::Brotli(PAGE_BR),
		gzip: OnceLock::new(),
	};
	static BROKEN: Asset = Asset {
		path: "/broken.js",
		content_type: "text/javascript",
		etag: "\"2\"",
		immutable: false,
		stored: Stored::Brotli(b"not brotli"),
		gzip: OnceLock::new(),
	};

	async fn get(asset: &'static Asset, accept: &'static str) -> (StatusCode, Option<HeaderValue>, Vec<u8>) {
		let mut headers = HeaderMap::new();
		headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(accept));
		let res = respond(asset, &headers, false).await;
		let encoding = res.headers().get(header::CONTENT_ENCODING).cloned();
		let status = res.status();
		let body = to_bytes(res.into_body(), 1024).await.expect("body");
		(status, encoding, body.to_vec())
	}

	#[tokio::test]
	async fn every_client_gets_the_file_in_a_form_it_takes() {
		let (_, encoding, body) = get(&PAGE, "gzip, deflate, br").await;
		assert_eq!(
			(encoding.expect("br").as_bytes(), body.as_slice()),
			(&b"br"[..], PAGE_BR)
		);

		for _ in 0..2 {
			let (_, encoding, body) = get(&PAGE, "gzip, deflate").await;
			assert_eq!(encoding.expect("gzip").as_bytes(), b"gzip");
			let mut page = String::new();
			flate2::read::GzDecoder::new(body.as_slice())
				.read_to_string(&mut page)
				.expect("gzip");
			assert_eq!(page, "<html>app</html>");
		}

		let (_, encoding, body) = get(&PAGE, "").await;
		assert_eq!((encoding, body.as_slice()), (None, &b"<html>app</html>"[..]));
	}

	#[tokio::test]
	async fn a_broken_file_is_an_error_and_not_an_empty_page() {
		assert_eq!(get(&BROKEN, "gzip").await.0, StatusCode::INTERNAL_SERVER_ERROR);
	}

	#[test]
	fn parses_accept_encoding() {
		assert!(accepts("gzip, deflate, br, zstd", "br"));
		assert!(accepts("gzip;q=0.8", "gzip"));
		assert!(!accepts("br;q=0, gzip", "br"));
		assert!(!accepts("", "gzip"));
	}
}
