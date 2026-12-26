//! The window: SSMW's page from the server in this process, with a few native commands.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use tauri::ipc::CapabilityBuilder;
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{App, AppHandle, Manager as _, PhysicalPosition, PhysicalSize, Url, WebviewUrl, WebviewWindow};
use tauri::{WebviewWindowBuilder, WindowEvent};

use crate::commands::open_outside;
use crate::files::Files;
use crate::kept::{Kept, replace};

pub(crate) const MAIN: &str = "main";

/// Opens the window at `address`, which lets it in once.
pub(crate) fn open(app: &App, address: &str, data_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
	let address: Url = address.parse()?;
	let origin = address.origin().ascii_serialization();
	let commands = env!("SSMW_COMMANDS").split(',');
	// To Tauri this is a page from elsewhere, which gets no command unless it is allowed here.
	app.add_capability(
		commands.fold(
			CapabilityBuilder::new("page")
				.remote(format!("{origin}/*"))
				.local(false)
				.window(MAIN),
			|page, command| page.permission(format!("allow-{}", command.replace('_', "-"))),
		),
	)?;

	let script = include_str!("page.js")
		.replace("ORIGIN", &serde_json::to_string(&origin)?)
		.replace("KEPT", &app.state::<Kept>().json());
	#[cfg(feature = "smoke")]
	let script = script + &app.state::<crate::smoke::Smoke>().script();
	let own = address.origin();
	let builder = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::External(address))
		.title("SSMW")
		.inner_size(1280.0, 820.0)
		.min_inner_size(800.0, 560.0)
		.visible(false)
		// Nothing of the page stays on the disk but what `kept` writes.
		.incognito(true)
		.data_directory(data_dir.join("webview"))
		// The page zooms by itself, and keeps the size with the user's settings.
		.zoom_hotkeys_enabled(false)
		// A page put to sleep behind other windows would lose its socket, and with it transactions that are open.
		.background_throttling(BackgroundThrottlingPolicy::Disabled)
		.initialization_script(script)
		.on_navigation(move |to| {
			let stays = to.origin() == own;
			if !stays && let Err(err) = open_outside(to.as_str()) {
				tracing::warn!(%err, "a link was not opened");
			}
			stays
		})
		.on_new_window(|to, _| {
			if let Err(err) = open_outside(to.as_str()) {
				tracing::warn!(%err, "a link was not opened");
			}
			NewWindowResponse::Deny
		})
		.on_download(|page, event| download(page.app_handle(), event));
	let window = builder.build()?;
	let place = Place::load(data_dir);
	place.apply(&window);
	window.show()?;
	app.manage(Remembered(Mutex::new(place)));
	Ok(())
}

/// Lets a download through when the page asked the user where it goes.
fn download(app: &AppHandle, event: DownloadEvent<'_>) -> bool {
	match event {
		DownloadEvent::Requested { destination, .. } => match app.state::<Files>().take_download() {
			Some(path) => {
				*destination = path;
				true
			}
			None => false,
		},
		DownloadEvent::Finished { success, .. } => {
			tell(app, "downloaded", &success);
			true
		}
		_ => true,
	}
}

/// Tells the page something (`listen` in `page.js`).
pub(crate) fn tell(app: &AppHandle, name: &str, detail: &impl serde::Serialize) {
	let (Some(window), Ok(name), Ok(detail)) = (
		app.get_webview_window(MAIN),
		serde_json::to_string(name),
		serde_json::to_string(detail),
	) else {
		return;
	};
	if let Err(err) = window.eval(format!("window.ssmwApp?.tell({name}, {detail})")) {
		tracing::warn!(%err, "the page can't be told");
	}
}

/// A second start of the app: this window is the one.
pub(crate) fn to_front(app: &AppHandle) {
	if let Some(window) = app.get_webview_window(MAIN) {
		let _ = window.unminimize();
		let _ = window.show();
		let _ = window.set_focus();
	}
}

/// Where the window was and how large, in pixels of the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Place {
	at: Option<(i32, i32)>,
	size: Option<(u32, u32)>,
	#[serde(default)]
	maximized: bool,
}

#[derive(Debug)]
struct Remembered(Mutex<Place>);

impl Place {
	fn load(data_dir: &Path) -> Self {
		let text = std::fs::read(data_dir.join("window.json")).unwrap_or_default();
		serde_json::from_slice(&text).unwrap_or_default()
	}

	/// The place, unless its title bar would be on no screen: one may have been unplugged.
	fn on_a_screen(self, screens: &[(PhysicalPosition<i32>, PhysicalSize<u32>)]) -> Option<(i32, i32)> {
		const GRIP: i32 = 80;
		let (x, y) = self.at?;
		let right = x.saturating_add_unsigned(self.size?.0);
		screens
			.iter()
			.any(|(at, size)| {
				let (end, bottom) = (
					at.x.saturating_add_unsigned(size.width),
					at.y.saturating_add_unsigned(size.height),
				);
				right.min(end) - x.max(at.x) >= GRIP && y >= at.y && y < bottom - GRIP
			})
			.then_some((x, y))
	}

	fn apply(self, window: &WebviewWindow) {
		let screens: Vec<_> = window
			.available_monitors()
			.unwrap_or_default()
			.iter()
			.map(|m| (*m.position(), *m.size()))
			.collect();
		if let (Some((x, y)), Some((width, height))) = (self.on_a_screen(&screens), self.size) {
			let _ = window.set_size(PhysicalSize::new(width, height));
			let _ = window.set_position(PhysicalPosition::new(x, y));
		}
		if self.maximized {
			let _ = window.maximize();
		}
	}
}

/// Remembers the place as the window changes; a maximized one keeps the place it goes back to.
pub(crate) fn moved(window: &tauri::Window, event: &WindowEvent) {
	if !matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_)) {
		return;
	}
	let Some(remembered) = window.try_state::<Remembered>() else {
		return;
	};
	let maximized = window.is_maximized().unwrap_or(false);
	let hidden = window.is_minimized().unwrap_or(false) || window.is_fullscreen().unwrap_or(false);
	if hidden {
		return;
	}
	let mut place = remembered.0.lock().unwrap_or_else(PoisonError::into_inner);
	place.maximized = maximized;
	if !maximized && let (Ok(at), Ok(size)) = (window.outer_position(), window.inner_size()) {
		place.at = Some((at.x, at.y));
		place.size = Some((size.width, size.height));
	}
}

pub(crate) fn remember(app: &AppHandle, data_dir: &Path) {
	let Some(remembered) = app.try_state::<Remembered>() else {
		return;
	};
	let place = *remembered.0.lock().unwrap_or_else(PoisonError::into_inner);
	let written = serde_json::to_vec(&place)
		.map_err(std::io::Error::other)
		.and_then(|text| replace(&data_dir.join("window.json"), &text));
	if let Err(err) = written {
		tracing::warn!(%err, "the window's place can't be written");
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_window_comes_back_only_where_a_screen_is() {
		let screen = |x, y, width, height| (PhysicalPosition::new(x, y), PhysicalSize::new(width, height));
		let place = |x, y| Place {
			at: Some((x, y)),
			size: Some((1000, 700)),
			maximized: false,
		};
		let one = [screen(0, 0, 1920, 1080)];
		let two = [screen(0, 0, 1920, 1080), screen(-1280, 0, 1280, 1024)];
		assert_eq!(place(100, 50).on_a_screen(&one), Some((100, 50)));
		assert_eq!(place(-1200, 50).on_a_screen(&two), Some((-1200, 50)));
		assert_eq!(place(-1200, 50).on_a_screen(&one), None, "the left screen is gone");
		assert_eq!(place(1900, 50).on_a_screen(&one), None, "too little to take hold of");
		assert_eq!(place(100, -30).on_a_screen(&one), None, "no title bar");
		assert_eq!(place(100, 1070).on_a_screen(&one), None);
		assert_eq!(Place::default().on_a_screen(&one), None);
	}
}
