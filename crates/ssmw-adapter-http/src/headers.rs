//! Security headers applied to every response.

use axum::Router;
use axum::http::{HeaderName, HeaderValue};
use tower_http::set_header::SetResponseHeaderLayer;

/// Strict CSP: only same-origin scripts (plus the hashed inline boot script), WebAssembly compilation allowed,
/// no inline style (`CodeMirror` runs in a shadow root so it uses constructable stylesheets, which CSP does not block).
/// `in_app`: the page may also call the app around it, which answers at Tauri's `ipc:` address (Windows: as a host name).
pub(crate) fn csp(script_hashes: &str, in_app: bool) -> String {
	let app = if in_app { " ipc: http://ipc.localhost" } else { "" };
	let extra = if script_hashes.is_empty() {
		String::new()
	} else {
		format!(" {script_hashes}")
	};
	format!(
		"default-src 'self'; script-src 'self' 'wasm-unsafe-eval'{extra}; style-src 'self'; img-src 'self' data:; \
		 font-src 'self'; connect-src 'self'{app}; object-src 'none'; base-uri 'none'; form-action 'self'; \
		 frame-ancestors 'none'"
	)
}

const HEADERS: &[(&str, &str)] = &[
	("x-content-type-options", "nosniff"),
	("referrer-policy", "no-referrer"),
	("cross-origin-opener-policy", "same-origin"),
	("cross-origin-resource-policy", "same-origin"),
	("permissions-policy", "camera=(), microphone=(), geolocation=()"),
];

pub(crate) fn apply(mut router: Router, csp: &str) -> Router {
	if let Ok(value) = HeaderValue::from_str(csp) {
		router = router.layer(SetResponseHeaderLayer::if_not_present(
			HeaderName::from_static("content-security-policy"),
			value,
		));
	}
	for (name, value) in HEADERS {
		router = router.layer(SetResponseHeaderLayer::if_not_present(
			HeaderName::from_static(name),
			HeaderValue::from_static(value),
		));
	}
	router
}
