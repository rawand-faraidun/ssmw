//! Serving the embedded, pre-compressed web UI.

use std::io::Read as _;
use std::sync::Arc;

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
	/// The file as it is, when it isn't kept as `gzip`.
	pub raw: Option<&'static [u8]>,
	pub br: Option<&'static [u8]>,
	pub gzip: Option<&'static [u8]>,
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
	respond(asset, &headers, method == Method::HEAD)
}

fn find(assets: &'static [Asset], path: &str) -> Option<&'static Asset> {
	let path = if path == "/" { "/index.html" } else { path };
	assets.iter().find(|a| a.path == path)
}

fn respond(asset: &'static Asset, req: &HeaderMap, head_only: bool) -> Response {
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
	let (body, encoding) = match (asset.br, asset.gzip) {
		(Some(br), _) if accepts(accept, "br") => (Bytes::from_static(br), Some("br")),
		(_, Some(gz)) if accepts(accept, "gzip") => (Bytes::from_static(gz), Some("gzip")),
		(_, Some(gz)) if asset.raw.is_none() => match unpacked(gz) {
			Ok(raw) => (raw, None),
			Err(err) => {
				tracing::error!(%err, path = asset.path, "embedded file can't be unpacked");
				return StatusCode::INTERNAL_SERVER_ERROR.into_response();
			}
		},
		_ => (Bytes::from_static(asset.raw.unwrap_or_default()), None),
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

/// For the rare client that takes no compression (every browser takes gzip).
fn unpacked(gzip: &[u8]) -> std::io::Result<Bytes> {
	let mut raw = Vec::with_capacity(gzip.len() * 4);
	flate2::read::GzDecoder::new(gzip).read_to_end(&mut raw)?;
	Ok(raw.into())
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
	use std::io::Write as _;

	use super::{accepts, unpacked};

	#[test]
	fn a_client_without_compression_gets_the_file_itself() {
		let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
		gzip.write_all(b"<html>app</html>").expect("write");
		let gzip = gzip.finish().expect("finish");
		assert_eq!(unpacked(&gzip).expect("unpack").as_ref(), b"<html>app</html>");
		assert!(unpacked(b"not gzip").is_err());
	}

	#[test]
	fn parses_accept_encoding() {
		assert!(accepts("gzip, deflate, br, zstd", "br"));
		assert!(accepts("gzip;q=0.8", "gzip"));
		assert!(!accepts("br;q=0, gzip", "br"));
		assert!(!accepts("", "gzip"));
	}
}
