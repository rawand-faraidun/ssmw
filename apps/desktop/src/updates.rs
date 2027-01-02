//! Newer versions of the app. It looks for one where the releases are, says so, and installs it when the user says so:
//! nothing is fetched or replaced by itself. A build without the public key (`docs/release.md`) can't tell a real
//! update from another file, so it doesn't look at all.

use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Manager as _, State};
use tauri_plugin_updater::{Update, UpdaterExt as _};

use crate::closing::Then;

/// The update the user was told of, and its file once it is here and its signature was right.
#[derive(Default)]
pub(crate) struct Updates(Mutex<(Option<Update>, Option<Vec<u8>>)>);

impl Updates {
	fn state<T>(&self, act: impl FnOnce(&mut (Option<Update>, Option<Vec<u8>>)) -> T) -> T {
		act(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
	}
}

fn has_key(app: &AppHandle) -> bool {
	let settings = app.config().plugins.0.get("updater");
	settings
		.and_then(|s| s.get("pubkey")?.as_str())
		.is_some_and(|key| !key.is_empty())
}

/// Whether this SSMW can update itself.
#[tauri::command]
pub(crate) async fn can_update(app: AppHandle) -> Result<bool, String> {
	Ok(has_key(&app))
}

/// The version that is newer than this one, if any. Asking tells nobody anything about this computer.
#[tauri::command]
pub(crate) async fn look_for_update(app: AppHandle, updates: State<'_, Updates>) -> Result<Option<String>, String> {
	if !has_key(&app) {
		return Ok(None);
	}
	let ending = app.clone();
	let failed = |e: tauri_plugin_updater::Error| {
		tracing::warn!(%e, "looking for a newer version");
		e.to_string()
	};
	let updater = app
		.updater_builder()
		.timeout(std::time::Duration::from_secs(30))
		// Windows: the installer replaces a program that runs no longer, so everything is kept and closed first.
		.on_before_exit(move || {
			crate::close(&ending);
			ending.cleanup_before_exit();
		})
		.build()
		.map_err(failed)?;
	let found = updater.check().await.map_err(failed)?;
	let newer = found.as_ref().map(|u| u.version.clone());
	updates.state(|s| *s = (found, None));
	Ok(newer)
}

/// Fetches the update and checks its signature, then ends SSMW as closing does, puts the new one in its place and
/// starts it. The page hears how far it is (`update`, percent).
#[tauri::command]
pub(crate) async fn install_update(app: AppHandle, updates: State<'_, Updates>) -> Result<(), String> {
	let (update, ready) = updates.state(|s| (s.0.clone(), s.1.is_some()));
	let mut update = update.ok_or("look for an update first")?;
	if !ready {
		// The time to look is short, the one to fetch isn't.
		update.timeout = None;
		let (mut here, mut told) = (0_u64, 0);
		let file = update
			.download(
				|piece, all| {
					here += piece as u64;
					let percent = all.filter(|all| *all > 0).map_or(0, |all| (here * 100 / all).min(100));
					if percent != told {
						told = percent;
						crate::window::tell(&app, "update", &percent);
					}
				},
				|| (),
			)
			.await
			.map_err(|e| {
				tracing::error!(%e, "the update was not fetched");
				e.to_string()
			})?;
		tracing::info!(version = update.version, "an update is ready");
		updates.state(|s| s.1 = Some(file));
	}
	if crate::closing::request(&app, Then::Update) {
		replace(&app);
	}
	Ok(())
}

/// The user agreed and nothing is open any more: the new SSMW takes the place of this one.
pub(crate) fn replace(app: &AppHandle) {
	let (Some(update), Some(file)) = app.state::<Updates>().state(|s| (s.0.clone(), s.1.take())) else {
		return;
	};
	let app = app.clone();
	// It may ask for a password (`.deb`), and takes a while.
	tauri::async_runtime::spawn_blocking(move || match update.install(file) {
		Ok(()) => app.request_restart(),
		Err(err) => {
			tracing::error!(%err, "the update was not installed");
			crate::window::tell(&app, "update", &err.to_string());
		}
	});
}
