//! Closing the window asks first when something would be lost. The page knows what is open, so the page asks.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Manager as _};

/// A page that doesn't even say it got the question hangs; then the app asks by itself.
const PATIENCE: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
pub(crate) struct Closing(Mutex<State>);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct State {
	unsaved: bool,
	/// The number of the question the page hasn't confirmed yet.
	asked: Option<u32>,
	last: u32,
}

impl Closing {
	fn state<T>(&self, act: impl FnOnce(&mut State) -> T) -> T {
		act(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
	}

	pub(crate) fn unsaved(&self, something: bool) {
		self.state(|s| s.unsaved = something);
	}

	/// Whether to close now; else the number of the question for the page.
	fn ask(&self) -> Option<u32> {
		self.state(|s| {
			s.unsaved.then(|| {
				s.last += 1;
				s.asked = Some(s.last);
				s.last
			})
		})
	}

	fn silent(&self, question: u32) -> bool {
		self.state(|s| s.asked == Some(question))
	}

	/// Whether to close, by the page's word.
	pub(crate) fn answered(&self, close: Option<bool>) -> bool {
		self.state(|s| {
			s.asked = None;
			let close = close.unwrap_or(false);
			if close {
				s.unsaved = false;
			}
			close
		})
	}
}

/// The window's close button, Quit in the menu, Cmd+Q. Returns whether the app may close at once.
pub(crate) fn request(app: &AppHandle) -> bool {
	let Some(question) = app.state::<Closing>().ask() else {
		return true;
	};
	if let Some(window) = app.get_webview_window(crate::window::MAIN) {
		let _ = window.show();
		let _ = window.set_focus();
	}
	crate::window::tell(app, "close", &());
	let app = app.clone();
	tauri::async_runtime::spawn(async move {
		tokio::time::sleep(PATIENCE).await;
		if app.state::<Closing>().silent(question) && crate::dialogs::close_anyway(&app).await {
			app.state::<Closing>().unsaved(false);
			app.exit(0);
		}
	});
	false
}

#[cfg(test)]
mod tests {
	use super::Closing;

	#[test]
	fn asks_only_when_something_would_be_lost() {
		let closing = Closing::default();
		assert_eq!(closing.ask(), None);
		closing.unsaved(true);
		let first = closing.ask().expect("asks");
		assert!(closing.silent(first));
		assert!(!closing.answered(None), "the page only said that it got the question");
		assert!(!closing.silent(first));
		assert!(!closing.answered(Some(false)), "the user stays");
		let second = closing.ask().expect("asks again");
		assert!(!closing.silent(first) && closing.silent(second));
		assert!(closing.answered(Some(true)));
		assert_eq!(closing.ask(), None, "closes without another question");
	}
}
