//! Files the browser saves.

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// Puts text on the clipboard from a click or key press: copied from a hidden text box (the async clipboard API needs
/// a secure context, and SSMW may be served over plain HTTP on a LAN).
pub(crate) fn copy_text(text: &str) {
	let doc = document();
	let Some(area) = doc
		.create_element("textarea")
		.ok()
		.and_then(|e| e.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
	else {
		return;
	};
	area.set_class_name("clipboard-helper");
	area.set_value(text);
	let _ = area.set_attribute("aria-hidden", "true");
	let Some(body) = doc.body() else {
		return;
	};
	let _ = body.append_child(&area);
	// The text box's own copy event writes the text, so line breaks are kept exactly.
	let owned = text.to_owned();
	let on_copy =
		wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(move |ev: web_sys::ClipboardEvent| {
			if let Some(data) = ev.clipboard_data() {
				let _ = data.set_data("text/plain", &owned);
				ev.prevent_default();
			}
		});
	let _ = area.add_event_listener_with_callback("copy", on_copy.as_ref().unchecked_ref());
	area.select();
	if let Some(html) = doc.dyn_ref::<web_sys::HtmlDocument>() {
		let _ = html.exec_command("copy");
	}
	area.remove();
}

/// Saves bytes as a download.
pub(crate) fn download(name: &str, bytes: &[u8]) {
	download_parts(name, &js_sys::Array::of1(&js_sys::Uint8Array::from(bytes)));
}

/// Saves a download made of parts (strings or byte arrays) kept by the browser, not in the page's memory.
pub(crate) fn download_parts(name: &str, parts: &js_sys::Array) {
	let options = web_sys::BlobPropertyBag::new();
	options.set_type("application/octet-stream");
	let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence_and_options(parts, &options) else {
		return;
	};
	let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
		return;
	};
	download_from(&url, name);
	let _ = web_sys::Url::revoke_object_url(&url);
}

/// Saves what `url` answers with as a download; an empty `name` leaves the name to the answer.
pub(crate) fn download_from(url: &str, name: &str) {
	if let Some(a) = document()
		.create_element("a")
		.ok()
		.and_then(|e| e.dyn_into::<web_sys::HtmlAnchorElement>().ok())
	{
		a.set_href(url);
		a.set_download(name);
		a.click();
	}
}

/// Reads the file chosen in an `<input type=file>`.
pub(crate) async fn read_file(input: &web_sys::HtmlInputElement) -> Option<(String, Vec<u8>)> {
	let file = input.files()?.get(0)?;
	let buffer = JsFuture::from(file.array_buffer()).await.ok()?;
	Some((file.name(), js_sys::Uint8Array::new(&buffer).to_vec()))
}
