//! What differs between a browser and the desktop app. Nothing else in the screens knows which of the two shows them:
//! they call these functions, and the app's own object (`apps/desktop/src/page.js`) is there or it isn't.

use js_sys::{Function, Promise, Reflect};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen]
extern "C" {
	/// `window.ssmwApp`.
	type App;
	#[wasm_bindgen(method)]
	fn keep(this: &App, key: &str, value: Option<&str>);
	#[wasm_bindgen(method)]
	fn save(this: &App, name: &str, kind: &JsValue, blob: &web_sys::Blob) -> Promise;
	#[wasm_bindgen(method)]
	fn download(this: &App, url: &str, name: &str) -> Promise;
	#[wasm_bindgen(method)]
	fn options(this: &App) -> Promise;
	#[wasm_bindgen(method, js_name = setOptions)]
	fn set_options(this: &App, options: &JsValue) -> Promise;
	#[wasm_bindgen(method, js_name = chooseFolder)]
	fn choose_folder(this: &App) -> Promise;
	#[wasm_bindgen(method)]
	fn restart(this: &App) -> Promise;
	#[wasm_bindgen(method, js_name = openLink)]
	fn open_link(this: &App, url: &str);
	#[wasm_bindgen(method)]
	fn notify(this: &App, title: &str, body: &str);
	#[wasm_bindgen(method)]
	fn unsaved(this: &App, something: bool);
	#[wasm_bindgen(method, js_name = closeAnswer)]
	fn close_answer(this: &App, close: Option<bool>);
	/// The menu bar of macOS.
	#[wasm_bindgen(method)]
	fn menu(this: &App, menu: &JsValue);
	/// Whether there is one: `system` is `macos`, `windows` or `linux`.
	#[wasm_bindgen(method, getter)]
	fn system(this: &App) -> String;
	#[wasm_bindgen(method)]
	fn listen(this: &App, name: &str, listener: &Function);
}

fn app() -> Option<App> {
	let app = Reflect::get(&window(), &"ssmwApp".into()).ok()?;
	app.is_object().then(|| app.unchecked_into())
}

/// Every key reaches the page. A browser keeps some of SSMS's for itself (`shortcuts.rs`).
pub(crate) fn every_key() -> bool {
	app().is_some()
}

/// The system shows the menu bar, so the page doesn't.
pub(crate) fn menu_of_the_system() -> bool {
	app().is_some_and(|app| app.system() == "macos")
}

/// Puts these lists into the system's menu bar (`system_menu.rs`).
pub(crate) fn show_menu(menu: &JsValue) {
	if let Some(app) = app() {
		app.menu(menu);
	}
}

/// Runs `choose` with the number of a chosen entry.
pub(crate) fn on_menu(choose: impl Fn(u32) + 'static) {
	if let Some(app) = app() {
		let choose = Closure::<dyn Fn(u32)>::new(choose);
		app.listen("menu", choose.as_ref().unchecked_ref());
		choose.forget();
	}
}

fn storage() -> Option<web_sys::Storage> {
	window().local_storage().ok().flatten()
}

/// A value kept in this browser (or by the app) under `key`.
pub(crate) fn recall(key: &str) -> Option<String> {
	storage()?.get_item(key).ok()?
}

/// Keeps a value; `false` when there is no room or no storage.
pub(crate) fn keep(key: &str, value: &str) -> bool {
	let kept = storage().is_some_and(|s| s.set_item(key, value).is_ok());
	if kept && let Some(app) = app() {
		app.keep(key, Some(value));
	}
	kept
}

pub(crate) fn forget(key: &str) {
	if let Some(s) = storage() {
		let _ = s.remove_item(key);
	}
	if let Some(app) = app() {
		app.keep(key, None);
	}
}

/// Where a file went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Saved {
	/// The browser put it with the downloads.
	Downloads,
	/// The user chose this place.
	At(String),
	/// The user changed their mind.
	Not,
}

/// The name of the file a dialog of the app was answered with.
fn chosen(answer: &JsValue) -> Saved {
	let part = |name: &str| Reflect::get(answer, &name.into()).ok().and_then(|v| v.as_string());
	match (part("folder"), part("name")) {
		(Some(folder), Some(name)) => {
			let slash = if folder.contains('\\') { '\\' } else { '/' };
			Saved::At(format!("{}{slash}{name}", folder.trim_end_matches(slash)))
		}
		_ => Saved::Not,
	}
}

/// What went wrong in a call of the app: its commands fail with a text.
fn reason(error: &JsValue) -> String {
	error.as_string().unwrap_or_else(|| format!("{error:?}"))
}

/// Saves a file made of parts (strings or byte arrays): the browser downloads it, the app asks where to put it.
pub(crate) async fn save(name: &str, parts: &js_sys::Array) -> Result<Saved, String> {
	let options = web_sys::BlobPropertyBag::new();
	options.set_type("application/octet-stream");
	let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(parts, &options).map_err(|e| format!("{e:?}"))?;
	if let Some(app) = app() {
		let answer = JsFuture::from(app.save(name, &kind_of(name), &blob)).await;
		return answer.map(|a| chosen(&a)).map_err(|e| reason(&e));
	}
	let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|e| format!("{e:?}"))?;
	follow(&url, name);
	let _ = web_sys::Url::revoke_object_url(&url);
	Ok(Saved::Downloads)
}

/// `{ name: "SQL", extensions: ["sql"] }`, for the dialog.
fn kind_of(name: &str) -> JsValue {
	let Some((_, extension)) = name.rsplit_once('.') else {
		return JsValue::NULL;
	};
	let kind = js_sys::Object::new();
	let _ = Reflect::set(&kind, &"name".into(), &extension.to_uppercase().into());
	let extensions = js_sys::Array::of1(&extension.into());
	let _ = Reflect::set(&kind, &"extensions".into(), &extensions);
	kind.into()
}

/// Downloads what `url` answers with, however large: it goes to the disk as it arrives. An empty `name` leaves the
/// name to the answer.
pub(crate) fn download(url: String, name: String) {
	let Some(app) = app() else {
		follow(&url, &name);
		return;
	};
	spawn_local(async move {
		match JsFuture::from(app.download(&url, &name))
			.await
			.map(|answer| chosen(&answer))
		{
			Ok(Saved::At(place)) => {
				crate::notices::tell(crate::notices::Kind::Ok, &t!("{name} was saved", name = name), &place);
			}
			Ok(_) => {}
			Err(error) => not_saved(
				&name,
				error.as_string().as_deref().unwrap_or(t!("The download stopped.")),
			),
		}
	});
}

/// Says that a file couldn't be saved.
pub(crate) fn not_saved(name: &str, why: &str) {
	crate::notices::tell(crate::notices::Kind::Bad, &t!("{name} was not saved", name = name), why);
}

/// Clicks a download link.
fn follow(url: &str, name: &str) {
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

/// Whether SSMW's own limits are set here. In a browser they are the server's (docs/configuration.md).
pub(crate) fn has_options() -> bool {
	app().is_some()
}

/// `{ options, restart, dataFolder }` (`apps/desktop/src/options.rs`).
pub(crate) async fn options() -> Result<JsValue, String> {
	let app = app().ok_or_else(String::new)?;
	JsFuture::from(app.options()).await.map_err(|e| reason(&e))
}

/// Keeps them for the next start. Returns whether they differ from what SSMW runs with now.
pub(crate) async fn set_options(options: &JsValue) -> Result<bool, String> {
	let app = app().ok_or_else(String::new)?;
	let answer = JsFuture::from(app.set_options(options)).await;
	answer.map(|changed| changed.is_truthy()).map_err(|e| reason(&e))
}

/// Asks for a folder on this computer; `None`: the user changed their mind.
pub(crate) async fn choose_folder() -> Result<Option<String>, String> {
	let app = app().ok_or_else(String::new)?;
	let answer = JsFuture::from(app.choose_folder()).await;
	answer.map(|folder| folder.as_string()).map_err(|e| reason(&e))
}

/// Ends SSMW and starts it again.
pub(crate) fn restart() {
	if let Some(app) = app() {
		let _ = app.restart();
	}
}

/// Opens a web page: in a new tab that can't reach back into this one, or from the app in the user's browser.
pub(crate) fn open_link(url: &str) {
	if let Some(app) = app() {
		app.open_link(url);
	} else {
		let _ = window().open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer");
	}
}

/// Asks for permission to notify, once; browsers only ask from a click.
pub(crate) fn may_notify() {
	use web_sys::{Notification, NotificationPermission};
	if app().is_none() && Notification::permission() == NotificationPermission::Default {
		let _ = Notification::request_permission();
	}
}

/// A notification of the system, while the user looks at something else.
pub(crate) fn notify(title: &str, body: &str) {
	use web_sys::{Notification, NotificationOptions, NotificationPermission};
	if let Some(app) = app() {
		app.notify(title, body);
		return;
	}
	let away = document().hidden();
	if !away || Notification::permission() != NotificationPermission::Granted {
		return;
	}
	let options = NotificationOptions::new();
	options.set_body(body);
	options.set_tag("ssmw-finished");
	let _ = Notification::new_with_options(title, &options);
}

/// Asks before the page goes. A browser has one question of its own, whenever a server is `connected`. The app keeps
/// scripts for the next start, so it asks only when more would be lost (`busy`), with the page's own question: `ask`
/// gets what to run when the user wants to close anyway.
pub(crate) fn guard_leaving(connected: Signal<bool>, busy: Signal<bool>, ask: impl Fn(Box<dyn FnOnce()>) + 'static) {
	let Some(app) = app() else {
		let leaving = window_event_listener_untyped("beforeunload", move |ev| {
			if connected.get_untracked() && !crate::language::leaving() {
				ev.prevent_default();
			}
		});
		on_cleanup(move || leaving.remove());
		return;
	};
	let close = Closure::<dyn Fn()>::new(move || {
		if let Some(app) = self::app() {
			app.close_answer(None);
			ask(Box::new(move || app.close_answer(Some(true))));
		}
	});
	app.listen("close", close.as_ref().unchecked_ref());
	close.forget();
	Effect::new(move |_| app.unsaved(busy.get()));
	on_cleanup(|| {
		if let Some(app) = self::app() {
			app.unsaved(false);
		}
	});
}
