//! Dialogs of the system.

use std::path::PathBuf;

use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::{DialogExt as _, FileDialogBuilder, FilePath, MessageDialogButtons, MessageDialogKind};
use tokio::sync::oneshot;

/// What a kind of file is called, and its extensions.
type Kind = (String, Vec<String>);

fn dialog(window: &WebviewWindow, kinds: &[Kind]) -> FileDialogBuilder<tauri::Wry> {
	let mut dialog = window.dialog().file().set_parent(window);
	for (name, extensions) in kinds {
		let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
		dialog = dialog.add_filter(name, &extensions);
	}
	dialog
}

fn path(chosen: FilePath) -> Option<PathBuf> {
	chosen.into_path().ok()
}

pub(crate) async fn save(window: &WebviewWindow, name: &str, kind: Option<Kind>) -> Option<PathBuf> {
	#[cfg(feature = "smoke")]
	if let Some(answer) = crate::smoke::answer(window, name) {
		return answer.into_iter().next();
	}
	let (tx, rx) = oneshot::channel();
	dialog(window, kind.as_slice())
		.set_file_name(name)
		.save_file(move |chosen| {
			let _ = tx.send(chosen);
		});
	rx.await.ok().flatten().and_then(path)
}

pub(crate) async fn open(window: &WebviewWindow, kinds: Vec<Kind>, many: bool) -> Vec<PathBuf> {
	#[cfg(feature = "smoke")]
	if let Some(answer) = crate::smoke::answer(window, "") {
		return answer;
	}
	let (tx, rx) = oneshot::channel();
	let dialog = dialog(window, &kinds);
	if many {
		dialog.pick_files(move |chosen| {
			let _ = tx.send(chosen.unwrap_or_default());
		});
	} else {
		dialog.pick_file(move |chosen| {
			let _ = tx.send(chosen.into_iter().collect());
		});
	}
	rx.await.unwrap_or_default().into_iter().filter_map(path).collect()
}

pub(crate) async fn folder(window: &WebviewWindow) -> Option<PathBuf> {
	#[cfg(feature = "smoke")]
	if let Some(answer) = crate::smoke::answer(window, "folder") {
		return answer.into_iter().next();
	}
	let (tx, rx) = oneshot::channel();
	dialog(window, &[]).pick_folder(move |chosen| {
		let _ = tx.send(chosen);
	});
	rx.await.ok().flatten().and_then(path)
}

/// The page hangs and the user wants to close.
pub(crate) async fn close_anyway(app: &AppHandle) -> bool {
	let (tx, rx) = oneshot::channel();
	app
		.dialog()
		.message("SSMW isn't answering. If you close it now, open transactions are rolled back. Unsaved scripts are kept.")
		.title("Close SSMW?")
		.kind(MessageDialogKind::Warning)
		.buttons(MessageDialogButtons::OkCancelCustom("Close".into(), "Wait".into()))
		.show(move |close| {
			let _ = tx.send(close);
		});
	rx.await.unwrap_or(false)
}

/// SSMW can't start: says why, then ends.
pub(crate) fn cannot_start(app: &AppHandle, why: &str) {
	let end = app.clone();
	app
		.dialog()
		.message(why)
		.title("SSMW can't start")
		.kind(MessageDialogKind::Error)
		.show(move |_| end.exit(1));
}
