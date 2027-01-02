//! Newer versions of SSMW. Only the app updates itself (`platform.rs`): it looks for one at its start, unless that is
//! switched off, and installs it from Settings › About when the user says so. The web product is a new image or program.

use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsValue;

use crate::platform;

const AT_START: &str = "ssmw.updates";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum State {
	/// This SSMW doesn't update itself.
	Off,
	Quiet,
	Looking,
	/// There is no newer one.
	Newest,
	Newer(String),
	/// Percent.
	Fetching(u32),
	/// Installed once SSMW may close.
	Ready,
	Failed(String),
}

/// Provided by the shell.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Updates {
	pub(crate) state: RwSignal<State>,
	/// Somebody asked for it in the menu: Settings opens at About.
	pub(crate) asked: RwSignal<bool>,
}

impl Updates {
	pub(crate) fn start() -> Self {
		let updates = Self {
			state: RwSignal::new(State::Off),
			asked: RwSignal::new(false),
		};
		spawn_local(async move {
			if !platform::can_update().await {
				return;
			}
			updates.show(State::Quiet);
			platform::on_update(move |told: JsValue| {
				updates.show(match told.as_f64() {
					#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "0 to 100")]
					Some(percent) => State::Fetching(percent as u32),
					None => State::Failed(told.as_string().unwrap_or_default()),
				});
			});
			if at_start() {
				updates.look_now(true).await;
			}
		});
		updates
	}

	fn show(self, state: State) {
		let _ = self.state.try_set(state);
	}

	pub(crate) fn look(self) {
		spawn_local(self.look_now(false));
	}

	/// `quiet`: nobody asked, so only good news is told.
	async fn look_now(self, quiet: bool) {
		self.show(State::Looking);
		self.show(match platform::look_for_update().await {
			Ok(Some(version)) => {
				if quiet {
					crate::notices::tell(
						crate::notices::Kind::Ok,
						&t!("SSMW {0} is out", 0 = version),
						t!("Settings › About installs it."),
					);
				}
				State::Newer(version)
			}
			Ok(None) => State::Newest,
			Err(_) if quiet => State::Quiet,
			Err(why) => State::Failed(why),
		});
	}

	/// Fetches it when it isn't here yet; then SSMW ends, after the same question as closing, and the new one starts.
	pub(crate) fn install(self) {
		self.show(State::Fetching(0));
		spawn_local(async move {
			self.show(match platform::install_update().await {
				Ok(()) => State::Ready,
				Err(why) => State::Failed(why),
			});
		});
	}
}

/// Whether the app looks for one when it starts.
pub(crate) fn at_start() -> bool {
	platform::recall(AT_START).as_deref() != Some("off")
}

pub(crate) fn set_at_start(on: bool) {
	platform::keep(AT_START, if on { "on" } else { "off" });
}
