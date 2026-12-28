//! Bindings to the `CodeMirror` island (`js/editor`, built by `cargo xtask wasm`).

use leptos::html;
use leptos::prelude::*;
use ssmw_tsql::complete::{Completion, ItemKind};
use ssmw_tsql::diagnostics::Diagnostic;
use ssmw_ui_kit::tr;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/js/editor/dist/editor.js")]
extern "C" {
	/// Handle to one `CodeMirror` instance.
	pub(crate) type EditorHandle;

	#[wasm_bindgen(js_name = createEditor)]
	fn create_editor(parent: &web_sys::HtmlElement, options: &JsValue) -> EditorHandle;

	#[wasm_bindgen(method, js_name = getExecutableText)]
	pub(crate) fn executable_text(this: &EditorHandle) -> String;

	#[wasm_bindgen(method, js_name = getSelectedText)]
	fn selected_text(this: &EditorHandle) -> String;

	#[wasm_bindgen(method, js_name = setSplit)]
	fn set_split(this: &EditorHandle, on: bool);

	#[wasm_bindgen(method, js_name = getExecutableLine)]
	pub(crate) fn executable_line(this: &EditorHandle) -> u32;

	#[wasm_bindgen(method, js_name = goToLine)]
	fn go_to_line(this: &EditorHandle, line: u32);

	#[wasm_bindgen(method, js_name = getText)]
	fn text(this: &EditorHandle) -> String;

	#[wasm_bindgen(method, js_name = setText)]
	fn set_text(this: &EditorHandle, text: &str);

	#[wasm_bindgen(method)]
	fn focus(this: &EditorHandle);

	#[wasm_bindgen(method)]
	fn command(this: &EditorHandle, name: &str);

	#[wasm_bindgen(method)]
	fn suggest(this: &EditorHandle);

	#[wasm_bindgen(method, js_name = setDark)]
	fn set_dark(this: &EditorHandle, dark: bool);

	#[wasm_bindgen(method, js_name = setSqlcmd)]
	fn set_sqlcmd(this: &EditorHandle, on: bool);

	#[wasm_bindgen(method, js_name = setServerDiagnostics)]
	fn set_server_diagnostics(this: &EditorHandle, lines: &js_sys::Array);

	#[wasm_bindgen(method)]
	fn destroy(this: &EditorHandle);

	/// The user's snippets for every editor's completion list: `[name, text]` pairs.
	#[wasm_bindgen(js_name = setUserSnippets)]
	fn set_user_snippets(list: &js_sys::Array);
}

/// Hands the user's snippets to the editors (every window shares them).
pub(crate) fn user_snippets(list: &[ssmw_domain::scripts::Template]) {
	let pairs = js_sys::Array::new();
	for t in list {
		pairs.push(&js_sys::Array::of2(&t.name.as_str().into(), &t.text.as_str().into()));
	}
	set_user_snippets(&pairs);
}

/// The texts of the editor itself: its search and go-to-line panels, and what it says to screen readers.
const PHRASES: [&str; 20] = [
	n!("Bookmark"),
	n!("Completions"),
	n!("Diagnostics"),
	n!("Find"),
	n!("Go to line"),
	n!("No diagnostics"),
	n!("Replace"),
	n!("all"),
	n!("by word"),
	n!("close"),
	n!("folded code"),
	n!("go"),
	n!("match case"),
	n!("next"),
	n!("previous"),
	n!("regexp"),
	n!("replace all"),
	n!("replace"),
	n!("unfold"),
	n!("SQL editor"),
];

/// Byte offset of a UTF-16 position in `text` (`CodeMirror` counts UTF-16 code units).
fn utf16_to_byte(text: &str, pos: usize) -> usize {
	let mut units = 0;
	for (byte, c) in text.char_indices() {
		if units >= pos {
			return byte;
		}
		units += c.len_utf16();
	}
	text.len()
}

fn byte_to_utf16(text: &str, byte: usize) -> usize {
	text.get(..byte).map_or(0, |prefix| prefix.encode_utf16().count())
}

/// `CodeMirror` completion type for an item (its icon).
const fn completion_type(kind: ItemKind) -> &'static str {
	match kind {
		ItemKind::Keyword => "keyword",
		ItemKind::Function | ItemKind::ScalarFunction | ItemKind::TableFunction => "function",
		ItemKind::Schema | ItemKind::Database => "namespace",
		ItemKind::Table | ItemKind::View | ItemKind::Synonym => "class",
		ItemKind::Procedure => "method",
		ItemKind::Column => "property",
		ItemKind::Parameter => "variable",
	}
}

/// A `CompletionResult` for `CodeMirror`.
fn completion_result(text: &str, completion: &Completion) -> JsValue {
	let set = |o: &js_sys::Object, k: &str, v: &JsValue| {
		let _ = js_sys::Reflect::set(o, &k.into(), v);
	};
	let options = js_sys::Array::new();
	for item in &completion.items {
		let o = js_sys::Object::new();
		set(&o, "label", &item.label.as_str().into());
		set(&o, "apply", &item.insert.as_str().into());
		set(&o, "type", &completion_type(item.kind).into());
		if !item.detail.is_empty() {
			set(&o, "detail", &item.detail.as_str().into());
		}
		options.push(&o);
	}
	let result = js_sys::Object::new();
	#[allow(clippy::cast_precision_loss, reason = "document offsets are far below 2^52")]
	set(
		&result,
		"from",
		&JsValue::from_f64(byte_to_utf16(text, completion.from) as f64),
	);
	set(&result, "options", &options);
	set(&result, "more", &completion.more.into());
	result.into()
}

type Slot = StoredValue<Option<(EditorHandle, Closure<dyn FnMut()>)>, LocalStorage>;

/// Lets the owner of a [`QueryEditor`] read and replace its text (open/save files).
#[derive(Clone, Copy)]
pub(crate) struct EditorApi(Slot, RwSignal<bool>);

impl EditorApi {
	pub(crate) fn new() -> Self {
		Self(StoredValue::new_local(None), RwSignal::new(false))
	}

	/// Whether the editor is there and takes text.
	pub(crate) fn mounted(self) -> Signal<bool> {
		self.1.into()
	}

	pub(crate) fn text(self) -> String {
		self
			.0
			.with_value(|h| h.as_ref().map(|(e, _)| e.text()).unwrap_or_default())
	}

	/// Runs a named editor command (undo, find, comment, …) and focuses the editor.
	pub(crate) fn command(self, name: &str) {
		self.0.with_value(|e| {
			if let Some((handle, _)) = e {
				handle.command(name);
			}
		});
	}

	/// Splits the editor into two panes on the same text (SSMS's Window › Split), or joins them again.
	pub(crate) fn set_split(self, on: bool) {
		self.0.with_value(|h| {
			if let Some((editor, _)) = h {
				editor.set_split(on);
			}
		});
	}

	/// SQLCMD mode's look: directive lines shaded, `$(variables)` marked.
	pub(crate) fn set_sqlcmd(self, on: bool) {
		self.0.with_value(|h| {
			if let Some((editor, _)) = h {
				editor.set_sqlcmd(on);
			}
		});
	}

	/// The selected text (empty when nothing is selected).
	pub(crate) fn selected_text(self) -> String {
		self
			.0
			.with_value(|h| h.as_ref().map(|(e, _)| e.selected_text()).unwrap_or_default())
	}

	/// Underlines the lines SQL Server reported errors on: (one-based editor line, message).
	pub(crate) fn set_server_errors(self, errors: &[(u32, String)]) {
		let list = js_sys::Array::new();
		for (line, message) in errors {
			let o = js_sys::Object::new();
			let _ = js_sys::Reflect::set(&o, &"line".into(), &JsValue::from(*line));
			let _ = js_sys::Reflect::set(&o, &"message".into(), &message.as_str().into());
			list.push(&o);
		}
		self.0.with_value(|h| {
			if let Some((editor, _)) = h {
				editor.set_server_diagnostics(&list);
			}
		});
	}

	/// Opens the completion list at the cursor if the editor has focus (the database's objects arrived after the
	/// user asked for them).
	pub(crate) fn suggest(self) {
		let _ = self.0.try_with_value(|h| {
			if let Some((editor, _)) = h {
				editor.suggest();
			}
		});
	}

	pub(crate) fn set_text(self, text: &str) {
		self.0.with_value(|h| {
			if let Some((editor, _)) = h {
				editor.set_text(text);
				editor.focus();
			}
		});
	}
}

/// A T-SQL editor. `on_execute` fires on F5 / Ctrl+E / Cmd+Enter with the selection (or whole text) and the
/// zero-based line it starts on. `execute` lets the owner trigger the same from a toolbar button.
#[component]
pub(crate) fn QueryEditor(
	#[prop(into)] initial: String,
	on_execute: Callback<(String, u32)>,
	#[prop(optional)] execute: Option<Trigger>,
	/// Set to a one-based line to select it in the editor.
	#[prop(optional)]
	go_to: Option<RwSignal<Option<u32>>>,
	#[prop(optional)] api: Option<EditorApi>,
	/// Called with the whole text after each change.
	#[prop(optional)]
	on_change: Option<Callback<String>>,
	/// Lexical problems of the text (byte ranges) for squiggles.
	#[prop(optional)]
	lint: Option<Callback<String, Vec<Diagnostic>>>,
	/// Completion at a byte offset of the text (Rust engine); without it CodeMirror's word completion is used.
	#[prop(optional)]
	complete: Option<Callback<(String, usize), Completion>>,
	/// What the word at a byte offset is (tables, views and columns need the database's metadata).
	#[prop(optional)]
	hover: Option<Callback<(String, usize), Option<String>>>,
	/// The call around a byte offset (built-in functions without metadata; user functions and procedures with it).
	#[prop(optional)]
	signature: Option<Callback<(String, usize), Option<ssmw_tsql::complete::SignatureHelp>>>,
) -> impl IntoView {
	let complete_listener = StoredValue::new_local(None::<Closure<dyn FnMut(String, u32) -> JsValue>>);
	let signature_listener = StoredValue::new_local(None::<Closure<dyn FnMut(String, u32) -> JsValue>>);
	let hover_listener = StoredValue::new_local(None::<Closure<dyn FnMut(String, u32) -> JsValue>>);
	let lint_listener = StoredValue::new_local(None::<Closure<dyn FnMut(String) -> JsValue>>);
	let change_listener = StoredValue::new_local(None::<Closure<dyn FnMut(String)>>);
	let host = NodeRef::<html::Div>::new();
	let EditorApi(handle, mounted) = api.unwrap_or_else(EditorApi::new);
	// The page's theme (the user's choice or the system's), followed while the editor lives.
	let dark = use_context::<crate::settings::Settings>().map(|s| s.dark);
	if let Some(dark) = dark {
		Effect::new(move |_| {
			let on = dark.get();
			handle.with_value(|h| {
				if let Some((editor, _)) = h {
					editor.set_dark(on);
				}
			});
		});
	}

	host.on_load(move |el| {
		let execute = Closure::<dyn FnMut()>::new(move || {
			handle.with_value(|h| {
				if let Some((editor, _)) = h {
					on_execute.run((editor.executable_text(), editor.executable_line()));
				}
			});
		});
		let options = js_sys::Object::new();
		let dark = dark.map_or_else(system_dark, |d| d.get_untracked());
		let _ = js_sys::Reflect::set(&options, &"doc".into(), &initial.into());
		let _ = js_sys::Reflect::set(&options, &"dark".into(), &dark.into());
		let _ = js_sys::Reflect::set(&options, &"onExecute".into(), execute.as_ref());
		if let Some(lint) = lint {
			let listener = Closure::<dyn FnMut(String) -> JsValue>::new(move |text: String| {
				let list = js_sys::Array::new();
				for d in lint.run(text.clone()) {
					let o = js_sys::Object::new();
					#[allow(clippy::cast_precision_loss, reason = "document offsets are far below 2^52")]
					let at = |byte: usize| JsValue::from_f64(byte_to_utf16(&text, byte) as f64);
					let _ = js_sys::Reflect::set(&o, &"from".into(), &at(d.from));
					let _ = js_sys::Reflect::set(&o, &"to".into(), &at(d.to));
					let _ = js_sys::Reflect::set(&o, &"severity".into(), &"error".into());
					let _ = js_sys::Reflect::set(&o, &"message".into(), &d.message.as_str().into());
					list.push(&o);
				}
				list.into()
			});
			let _ = js_sys::Reflect::set(&options, &"lint".into(), listener.as_ref());
			lint_listener.set_value(Some(listener));
		}
		if let Some(complete) = complete {
			let listener = Closure::<dyn FnMut(String, u32) -> JsValue>::new(move |text: String, pos: u32| {
				let cursor = utf16_to_byte(&text, pos as usize);
				let completion = complete.run((text.clone(), cursor));
				completion_result(&text, &completion)
			});
			let _ = js_sys::Reflect::set(&options, &"complete".into(), listener.as_ref());
			complete_listener.set_value(Some(listener));
		}
		let signature = signature.unwrap_or_else(|| {
			Callback::new(|(text, cursor): (String, usize)| {
				ssmw_tsql::complete::signature_help(&text, cursor, &ssmw_domain::metadata::DatabaseMetadata::default())
			})
		});
		let signature = Closure::<dyn FnMut(String, u32) -> JsValue>::new(move |text: String, pos: u32| {
			let cursor = utf16_to_byte(&text, pos as usize);
			signature.run((text.clone(), cursor)).map_or(JsValue::NULL, |help| {
				let o = js_sys::Object::new();
				let params: js_sys::Array = help.params.iter().map(|p| JsValue::from_str(p)).collect();
				let _ = js_sys::Reflect::set(&o, &"name".into(), &help.name.as_str().into());
				let _ = js_sys::Reflect::set(&o, &"params".into(), &params);
				#[allow(clippy::cast_precision_loss, reason = "a parameter index")]
				let _ = js_sys::Reflect::set(&o, &"active".into(), &JsValue::from_f64(help.active as f64));
				let _ = js_sys::Reflect::set(&o, &"suffix".into(), &help.suffix.as_str().into());
				let _ = js_sys::Reflect::set(&o, &"call".into(), &help.call.into());
				o.into()
			})
		});
		let _ = js_sys::Reflect::set(&options, &"signature".into(), signature.as_ref());
		signature_listener.set_value(Some(signature));
		if let Some(hover) = hover {
			let listener = Closure::<dyn FnMut(String, u32) -> JsValue>::new(move |text: String, pos: u32| {
				let at = utf16_to_byte(&text, pos as usize);
				hover.run((text, at)).map_or(JsValue::NULL, |h| JsValue::from_str(&h))
			});
			let _ = js_sys::Reflect::set(&options, &"hover".into(), listener.as_ref());
			hover_listener.set_value(Some(listener));
		}
		if let Some(on_change) = on_change {
			let listener = Closure::<dyn FnMut(String)>::new(move |text: String| on_change.run(text));
			let _ = js_sys::Reflect::set(&options, &"onChange".into(), listener.as_ref());
			change_listener.set_value(Some(listener));
		}
		let phrases = js_sys::Object::new();
		for phrase in PHRASES {
			let _ = js_sys::Reflect::set(&phrases, &phrase.into(), &tr(phrase).into());
		}
		let _ = js_sys::Reflect::set(&options, &"phrases".into(), &phrases);
		let editor = create_editor(&el, &options);
		handle.set_value(Some((editor, execute)));
		mounted.set(true);
	});
	if let Some(execute) = execute {
		Effect::new(move |first: Option<()>| {
			execute.track();
			if first.is_some() {
				handle.with_value(|h| {
					if let Some((editor, _)) = h {
						on_execute.run((editor.executable_text(), editor.executable_line()));
					}
				});
			}
		});
	}
	if let Some(go_to) = go_to {
		Effect::new(move |_| {
			if let Some(line) = go_to.get() {
				handle.with_value(|h| {
					if let Some((editor, _)) = h {
						editor.go_to_line(line);
					}
				});
				go_to.set(None);
			}
		});
	}
	on_cleanup(move || {
		handle.update_value(|h| {
			if let Some((editor, _)) = h.take() {
				editor.destroy();
			}
		});
	});

	view! { <div class="editor" node_ref=host /> }
}

/// The system's scheme, for an editor outside the shell.
fn system_dark() -> bool {
	window()
		.match_media("(prefers-color-scheme: dark)")
		.ok()
		.flatten()
		.is_some_and(|m| m.matches())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn offsets_convert_between_utf16_and_bytes() {
		let text = "a😀é b";
		// "a" 1 unit, 😀 2 units (4 bytes), é 1 unit (2 bytes).
		assert_eq!(utf16_to_byte(text, 0), 0);
		assert_eq!(utf16_to_byte(text, 1), 1);
		assert_eq!(utf16_to_byte(text, 3), 5);
		assert_eq!(utf16_to_byte(text, 4), 7);
		assert_eq!(utf16_to_byte(text, 99), text.len());
		assert_eq!(byte_to_utf16(text, 5), 3);
		assert_eq!(byte_to_utf16(text, 7), 4);
		assert_eq!(byte_to_utf16(text, 6), 0, "not a char boundary");
	}
}
