//! A script in the page drives the real app and says what it saw (`cargo xtask desktop smoke`). It needs no driver, no
//! Node and no permission of the system, so it is the same on every one. Only with the feature `smoke`.

#![allow(clippy::print_stdout, reason = "the report")]

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Manager as _, State, WebviewWindow};

#[derive(Debug, Default)]
pub(crate) struct Smoke {
	script: String,
	/// What the file dialogs answer, in order; `None`: cancelled.
	answers: Mutex<Vec<Option<PathBuf>>>,
}

impl Smoke {
	/// `SSMW_SMOKE` is the folder with the scripts; they run in the order of their names.
	pub(crate) fn read() -> Self {
		let folder = std::env::var_os("SSMW_SMOKE").expect("SSMW_SMOKE: the folder with the scripts");
		let mut scripts: Vec<_> = std::fs::read_dir(folder)
			.expect("the folder with the scripts")
			.filter_map(|e| e.ok().map(|e| e.path()))
			.filter(|p| p.extension().is_some_and(|e| e == "js"))
			.collect();
		scripts.sort();
		let texts = scripts.iter().map(|p| std::fs::read_to_string(p).expect("a script"));
		Self {
			script: texts.collect::<Vec<_>>().join("\n"),
			answers: Mutex::default(),
		}
	}

	pub(crate) fn script(&self) -> String {
		format!("\n{}", self.script)
	}
}

/// The answer the script gave for the next file dialog.
#[allow(clippy::option_option, reason = "no answer given, or cancelled")]
pub(crate) fn answer(window: &WebviewWindow, name: &str) -> Option<Option<PathBuf>> {
	let smoke = window.state::<Smoke>();
	let mut answers = smoke.answers.lock().unwrap_or_else(PoisonError::into_inner);
	if answers.is_empty() {
		return None;
	}
	println!("DIALOG {name}");
	Some(answers.remove(0))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", tag = "do")]
pub(crate) enum Ask {
	Say {
		text: String,
	},
	End {
		ok: bool,
	},
	/// What the next file dialog answers: a file name in the data folder, or null for cancelled.
	Answer {
		name: Option<String>,
	},
	/// A file in the data folder, as text; null when it isn't there.
	Look {
		name: String,
	},
	/// Writes one, as another program would.
	Write {
		name: String,
		text: String,
	},
	/// As if the window's close button was pressed.
	Close,
	/// Presses these (`Cmd+Shift+U`), as the keyboard would.
	Press {
		keys: String,
	},
	/// The menu bar of macOS, as JSON; null elsewhere.
	Bar,
	/// Chooses its entry with this number.
	Choose {
		number: u32,
	},
	/// Web pages the app opened outside, one a line.
	Opened,
	/// The settings of this run (`SSMW_SMOKE_…`).
	Setting {
		name: String,
	},
}

static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Remembers a page in place of opening it in the browser of whoever runs this.
pub(crate) fn opened(page: &str) {
	OPENED
		.lock()
		.unwrap_or_else(PoisonError::into_inner)
		.push(page.to_owned());
}

#[cfg(target_os = "macos")]
fn bar(app: &AppHandle) -> Result<Option<String>, String> {
	let shown = app.state::<crate::menu::Shown>();
	let bar = shown.0.lock().unwrap_or_else(PoisonError::into_inner);
	serde_json::to_string(&*bar).map(Some).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "macos"))]
#[allow(clippy::unnecessary_wraps, reason = "as on macOS")]
fn bar(_app: &AppHandle) -> Result<Option<String>, String> {
	Ok(None)
}

#[tauri::command]
pub(crate) async fn smoke(
	app: AppHandle,
	window: WebviewWindow,
	smoke: State<'_, Smoke>,
	ask: Ask,
) -> Result<Option<String>, String> {
	let folder = app.state::<crate::Folder>().0.clone();
	match ask {
		Ask::Say { text } => println!("{text}"),
		Ask::End { ok } => app.exit(i32::from(!ok)),
		Ask::Answer { name } => smoke
			.answers
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.push(name.map(|n| folder.join(n))),
		Ask::Look { name } => return Ok(std::fs::read_to_string(folder.join(name)).ok()),
		Ask::Write { name, text } => std::fs::write(folder.join(name), text).map_err(|e| e.to_string())?,
		Ask::Close => window.close().map_err(|e| e.to_string())?,
		Ask::Press { keys } => crate::smoke_keys::press(&window, &keys).await?,
		Ask::Bar => return bar(&app),
		#[cfg(target_os = "macos")]
		Ask::Choose { number } => crate::menu::chosen(&app, &number.to_string()),
		#[cfg(not(target_os = "macos"))]
		Ask::Choose { number } => return Err(format!("no menu bar for {number}")),
		Ask::Opened => {
			let opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
			return Ok(Some(opened.join("\n")));
		}
		Ask::Setting { name } => return Ok(std::env::var(format!("SSMW_SMOKE_{name}")).ok()),
	}
	Ok(None)
}
