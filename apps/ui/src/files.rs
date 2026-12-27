//! Text for the clipboard, files to save, files the user picked.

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

/// Bytes, as [`crate::platform::save`] takes them.
pub(crate) fn parts_of(bytes: &[u8]) -> js_sys::Array {
	js_sys::Array::of1(&js_sys::Uint8Array::from(bytes))
}

/// Saves bytes as a file.
pub(crate) fn download(name: &str, bytes: &[u8]) {
	let name = name.to_owned();
	let parts = parts_of(bytes);
	leptos::task::spawn_local(async move {
		if let Err(why) = crate::platform::save(&name, &parts).await {
			crate::platform::not_saved(&name, &why);
		}
	});
}

/// Reads the file chosen in an `<input type=file>`.
pub(crate) async fn read_file(input: &web_sys::HtmlInputElement) -> Option<(String, Vec<u8>)> {
	let file = input.files()?.get(0)?;
	let buffer = JsFuture::from(file.array_buffer()).await.ok()?;
	Some((file.name(), js_sys::Uint8Array::new(&buffer).to_vec()))
}
