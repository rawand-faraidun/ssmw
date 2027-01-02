//! SSMW browser application (Leptos, client-side rendered).

#![allow(unreachable_pub, reason = "Leptos #[component] expands to `pub` items")]
#![allow(clippy::needless_pass_by_value, reason = "Leptos component props are taken by value")]
#![allow(clippy::too_many_lines, reason = "view! markup makes components long")]

#[macro_use]
extern crate ssmw_ui_kit;

mod api;
mod connection;
mod documents;
mod features;
mod files;
mod language;
mod layout;
mod lazy;
mod notices;
mod notify;
mod open_files;
mod ordering;
mod own_keys;
mod platform;
mod settings;
mod updates;
mod window_handle;
mod workspace;
mod zip;

use wasm_bindgen::prelude::wasm_bindgen;

/// Build identifier, injected by CI (`SSMW_BUILD`), `dev` locally.
pub(crate) const BUILD: &str = match option_env!("SSMW_BUILD") {
	Some(b) => b,
	None => "dev",
};

/// Entry point called by the generated JS glue.
#[wasm_bindgen(start)]
pub fn start() {
	console_error_panic_hook::set_once();
	settings::first_paint();
	features::shell::shortcuts::begin();
	language::begin(|| leptos::mount::mount_to_body(features::settings::auth::Gate));
}
