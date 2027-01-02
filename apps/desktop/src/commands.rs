//! What the page may ask the app for. Only native things: everything else goes over the page's own socket.

use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Manager as _, State, WebviewWindow};

use crate::closing::Closing;
use crate::files::{Chosen, Files};
use crate::kept::Kept;

type Answer<T> = Result<T, String>;

/// A kind of file in a dialog: what it is called and its extensions.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct Kind {
	name: String,
	extensions: Vec<String>,
}

/// Asks where to save `name`. `None`: the user changed their mind.
#[tauri::command]
pub(crate) async fn choose_file(
	window: WebviewWindow,
	files: State<'_, Files>,
	name: String,
	kind: Option<Kind>,
) -> Answer<Option<Chosen>> {
	let path = crate::dialogs::save(&window, &name, kind.map(|k| (k.name, k.extensions))).await;
	Ok(path.map(|p| files.choose(p)))
}

/// Asks which files to open.
#[tauri::command]
pub(crate) async fn choose_files(
	window: WebviewWindow,
	files: State<'_, Files>,
	kinds: Vec<Kind>,
	many: bool,
) -> Answer<Vec<Chosen>> {
	let kinds = kinds.into_iter().map(|k| (k.name, k.extensions)).collect();
	let paths = crate::dialogs::open(&window, kinds, many).await;
	Ok(paths.into_iter().map(|p| files.choose(p)).collect())
}

/// The scripts and plans used last, newest first.
#[tauri::command]
pub(crate) async fn recent_files(files: State<'_, Files>) -> Answer<Vec<Chosen>> {
	Ok(files.recent())
}

#[tauri::command]
pub(crate) async fn forget_recent_files(files: State<'_, Files>) -> Answer<()> {
	files.forget_recent();
	Ok(())
}

/// The files the system wants opened. The page asks at its start, and each time it is told `files`.
#[tauri::command]
pub(crate) async fn files_to_open(files: State<'_, Files>) -> Answer<Vec<Chosen>> {
	Ok(files.to_open())
}

#[tauri::command]
pub(crate) async fn read_file(files: State<'_, Files>, file: u32) -> Answer<Response> {
	files.read(file).map(Response::new)
}

#[tauri::command]
pub(crate) async fn file_changed(files: State<'_, Files>, file: u32) -> Answer<Option<String>> {
	files.changed(file)
}

#[tauri::command]
pub(crate) async fn start_file(files: State<'_, Files>, file: u32) -> Answer<()> {
	files.begin(file)
}

/// The next bytes of a file: the body as it is, and the file's number in a header.
#[tauri::command]
pub(crate) async fn piece_of_file(app: AppHandle, request: Request<'_>) -> Answer<()> {
	let file = request
		.headers()
		.get("ssmw-file")
		.and_then(|v| v.to_str().ok())
		.and_then(|v| v.parse().ok())
		.ok_or("which file?")?;
	let files = app.state::<Files>();
	match request.body() {
		InvokeBody::Raw(bytes) => files.piece(file, bytes),
		// Where the web view can't send bytes, Tauri sends their numbers.
		InvokeBody::Json(numbers) => {
			let bytes: Vec<u8> = serde_json::from_value(numbers.clone()).map_err(|e| e.to_string())?;
			files.piece(file, &bytes)
		}
	}
}

#[tauri::command]
pub(crate) async fn end_file(files: State<'_, Files>, file: u32) -> Answer<()> {
	files.end(file)
}

#[tauri::command]
pub(crate) async fn cancel_file(files: State<'_, Files>, file: u32) -> Answer<()> {
	files.cancel(file)
}

#[tauri::command]
pub(crate) async fn keep(kept: State<'_, Kept>, key: String, value: Option<String>) -> Answer<()> {
	kept.set(key, value)
}

/// Opens a page in the user's browser.
#[tauri::command]
pub(crate) async fn open_link(url: String) -> Answer<()> {
	open_outside(&url)
}

/// Only web pages: other addresses could start programs or open files.
pub(crate) fn open_outside(url: &str) -> Answer<()> {
	let page: tauri::Url = url.parse().map_err(|_| "not an address")?;
	if !matches!(page.scheme(), "https" | "http") {
		return Err("only web pages are opened".to_owned());
	}
	#[cfg(feature = "smoke")]
	{
		crate::smoke::opened(page.as_str());
		Ok(())
	}
	#[cfg(not(feature = "smoke"))]
	open::that_detached(page.as_str()).map_err(|e| e.to_string())
}

/// Says something finished, when the window isn't in front.
#[tauri::command]
pub(crate) async fn notify(window: WebviewWindow, title: String, body: String) -> Answer<()> {
	if window.is_focused().unwrap_or(true) {
		return Ok(());
	}
	let identifier = window.app_handle().config().identifier.clone();
	let shown = tauri::async_runtime::spawn_blocking(move || show(&identifier, &title, &body)).await;
	shown.map_err(|e| e.to_string())?
}

/// `identifier`: whose notification it is, to macOS and Windows. They know it only once SSMW is installed.
fn show(identifier: &str, title: &str, body: &str) -> Answer<()> {
	let mut note = notify_rust::Notification::new();
	note.summary(title).body(body);
	#[cfg(target_os = "macos")]
	let _ = notify_rust::set_application(identifier);
	#[cfg(windows)]
	note.app_id(identifier);
	#[cfg(target_os = "linux")]
	{
		let _ = identifier;
		note.appname("SSMW").icon("ssmw-desktop");
	}
	note.show().map(drop).map_err(|e| e.to_string())
}

/// Whether closing would lose something: open servers, transactions, running scripts.
#[tauri::command]
pub(crate) async fn unsaved(closing: State<'_, Closing>, something: bool) -> Answer<()> {
	closing.unsaved(something);
	Ok(())
}

/// The page got the question whether to close (`None`), or the user answered it.
#[tauri::command]
pub(crate) async fn close_answer(app: AppHandle, closing: State<'_, Closing>, close: Option<bool>) -> Answer<()> {
	if closing.answered(close) {
		closing.finish(&app);
	}
	Ok(())
}
