//! The user's settings, kept by SSMW so they follow the user to any browser: theme, the options new query windows
//! start with, the look and the panes. Loaded once the link is up; every change is saved a moment later.
//! This browser keeps a copy too, so the first paint already has the theme and panes.

use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::UserId;
use ssmw_domain::settings::{Accent, CodeColors, Look, Theme, UserSettings};
use ssmw_protocol::{CatalogCall, Reply};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use crate::connection::{Api, LinkState};
use crate::layout::Layout;
use crate::query_options::WindowOptions;

const THEME_KEY: &str = "ssmw.theme";
/// `accent,code colors,code size,row height,explorer on the right,scale`.
const LOOK_KEY: &str = "ssmw.look.v1";
/// The user whose change hasn't reached the server yet (several people may use one browser).
const PENDING_KEY: &str = "ssmw.settings.pending";
/// Changes within this time are saved together (dragging a splitter changes the width many times a second).
const SAVE_AFTER: Duration = Duration::from_millis(800);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
	pub(crate) theme: RwSignal<Theme>,
	/// Options and rows kept that new query windows start with.
	pub(crate) query: RwSignal<WindowOptions>,
	pub(crate) look: RwSignal<Look>,
	/// CSS pixels per design pixel (the UI scale): for what the pointer moved, and what is measured.
	pub(crate) unit: RwSignal<f64>,
	/// Query windows on production servers start with Hold writes on.
	pub(crate) hold_writes: RwSignal<bool>,
	/// The chosen language (a tag; empty when never chosen: the browser's). Set with [`Settings::speak`].
	pub(crate) language: RwSignal<String>,
	pub(crate) layout: Layout,
	/// Whether the page is dark now: the chosen theme, or the system's.
	pub(crate) dark: Memo<bool>,
}

fn storage() -> Option<web_sys::Storage> {
	window().local_storage().ok().flatten()
}

pub(crate) fn remembered(key: &str) -> Option<String> {
	storage().and_then(|s| s.get_item(key).ok().flatten())
}

pub(crate) fn remember(key: &str, value: &str) {
	if let Some(s) = storage() {
		let _ = s.set_item(key, value);
	}
}

pub(crate) fn forget(key: &str) {
	if let Some(s) = storage() {
		let _ = s.remove_item(key);
	}
}

const fn theme_name(theme: Theme) -> &'static str {
	match theme {
		Theme::System => "system",
		Theme::Light => "light",
		Theme::Dark => "dark",
		Theme::Contrast => "contrast",
	}
}

fn theme_named(name: &str) -> Theme {
	match name {
		"light" => Theme::Light,
		"dark" => Theme::Dark,
		"contrast" => Theme::Contrast,
		_ => Theme::System,
	}
}

/// The theme choices, for menus.
pub(crate) const THEMES: [(Theme, &str); 4] = [
	(Theme::Light, n!("Light")),
	(Theme::Dark, n!("Dark")),
	(Theme::System, n!("Match system")),
	(Theme::Contrast, n!("High contrast")),
];

pub(crate) type ChangeLook = fn(Look) -> Look;

/// What changes the size of everything: name, keys, change.
pub(crate) const ZOOMS: [(&str, &str, ChangeLook); 3] = [
	(n!("Zoom in"), "Ctrl Alt +", |l| l.zoomed(true)),
	(n!("Zoom out"), "Ctrl Alt -", |l| l.zoomed(false)),
	(n!("Normal size"), "Ctrl Alt 0", |l| Look {
		scale: Look::default().scale,
		..l
	}),
];

/// The zoom of a key pressed with Ctrl+Alt (macOS writes other characters with Option).
pub(crate) fn zoom_key(key: &str) -> Option<ChangeLook> {
	let which = match key {
		"+" | "=" | "≠" | "±" => 0,
		"-" | "–" => 1,
		"0" | "º" => 2,
		_ => return None,
	};
	Some(ZOOMS[which].2)
}

/// The accents, named as `data-accent` in `main.css`.
pub(crate) const ACCENTS: [(Accent, &str); 8] = [
	(Accent::Violet, n!("Violet")),
	(Accent::Indigo, n!("Indigo")),
	(Accent::Blue, n!("Blue")),
	(Accent::Teal, n!("Teal")),
	(Accent::Green, n!("Green")),
	(Accent::Orange, n!("Orange")),
	(Accent::Red, n!("Red")),
	(Accent::Slate, n!("Slate")),
];

fn accent_name(accent: Accent) -> String {
	ACCENTS
		.iter()
		.find(|(a, _)| *a == accent)
		.map_or_else(String::new, |(_, n)| n.to_lowercase())
}

fn look_text(look: Look) -> String {
	format!(
		"{},{},{},{},{},{}",
		accent_name(look.accent),
		u8::from(look.code_colors == CodeColors::Classic),
		look.code_size,
		look.row_height,
		u8::from(look.explorer_right),
		look.scale
	)
}

fn look_from(text: &str) -> Look {
	let default = Look::default();
	let mut parts = text.split(',');
	let name = parts.next().unwrap_or_default();
	let mut number = || parts.next().and_then(|p| p.parse::<u8>().ok());
	Look {
		accent: ACCENTS
			.iter()
			.find(|(_, n)| n.eq_ignore_ascii_case(name))
			.map_or(default.accent, |(a, _)| *a),
		code_colors: if number() == Some(1) {
			CodeColors::Classic
		} else {
			CodeColors::Violet
		},
		code_size: number().unwrap_or(default.code_size),
		row_height: number().unwrap_or(default.row_height),
		explorer_right: number() == Some(1),
		scale: number().unwrap_or(default.scale),
	}
	.clamped()
}

/// A row's height on the screen: whole pixels, so the lines between rows stay sharp.
fn row_pixels(look: Look, unit: f64) -> f64 {
	(f64::from(look.row_height) * unit).round()
}

fn apply_theme(theme: Theme) {
	if let Some(root) = document().document_element() {
		let _ = match theme {
			Theme::System => root.remove_attribute("data-theme"),
			other => root.set_attribute("data-theme", theme_name(other)),
		};
	}
}

/// Puts the look on the page: the tokens in `main.css` follow these attributes and properties. Returns how many CSS
/// pixels a design pixel is now: the user's scale, and the browser's own text size.
fn apply_look(look: Look) -> f64 {
	let scale = look.design_share();
	let Some(root) = document()
		.document_element()
		.and_then(|r| r.dyn_into::<web_sys::HtmlElement>().ok())
	else {
		return scale;
	};
	let _ = root.set_attribute("data-accent", &accent_name(look.accent));
	let _ = match look.code_colors {
		CodeColors::Violet => root.remove_attribute("data-code"),
		CodeColors::Classic => root.set_attribute("data-code", "classic"),
	};
	let style = root.style();
	let _ = style.set_property("--scale", &scale.to_string());
	let unit = window()
		.get_computed_style(&root)
		.ok()
		.flatten()
		.and_then(|s| s.get_property_value("font-size").ok())
		.and_then(|s| s.trim_end_matches("px").parse::<f64>().ok())
		.map_or(scale, |rem| rem / 100.0);
	let _ = style.set_property("--code-size", &rem(f64::from(look.code_size)));
	let _ = style.set_property("--row-h", &format!("{}px", row_pixels(look, unit)));
	unit
}

/// A length in design pixels as CSS that follows the UI scale (1rem is 100 of them, see `main.css`).
pub(crate) fn rem(design_px: f64) -> String {
	format!("{}rem", design_px / 100.0)
}

/// Before anyone is signed in: the theme and look this browser last had.
pub(crate) fn first_paint() {
	apply_theme(remembered(THEME_KEY).map_or(Theme::System, |t| theme_named(&t)));
	apply_look(look_from(&remembered(LOOK_KEY).unwrap_or_default()));
}

/// Changes the language (a tag), asking first while servers are open.
#[derive(Clone, Copy)]
pub(crate) struct Speak(pub(crate) Callback<&'static str>);

impl Settings {
	pub(crate) fn start(api: Api, user: UserId) -> Self {
		let theme = RwSignal::new(remembered(THEME_KEY).map_or(Theme::System, |t| theme_named(&t)));
		let look = RwSignal::new(look_from(&remembered(LOOK_KEY).unwrap_or_default()));
		let unit = RwSignal::new(apply_look(look.get_untracked()));
		let hold_writes = RwSignal::new(false);
		let language = RwSignal::new(crate::language::unsaved().unwrap_or_default());
		let query = RwSignal::new(WindowOptions::default());
		let layout = Layout::load();

		// The system's scheme, followed while the shell lives.
		let scheme = window().match_media("(prefers-color-scheme: dark)").ok().flatten();
		let system_dark = RwSignal::new(scheme.as_ref().is_some_and(web_sys::MediaQueryList::matches));
		if let Some(scheme) = scheme {
			let on_change =
				Closure::<dyn FnMut(web_sys::MediaQueryListEvent)>::new(move |ev: web_sys::MediaQueryListEvent| {
					let _ = system_dark.try_set(ev.matches());
				});
			let _ = scheme.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
			let listener = StoredValue::new_local(Some((scheme, on_change)));
			on_cleanup(move || {
				listener.update_value(|l| {
					if let Some((scheme, f)) = l.take() {
						let _ = scheme.remove_event_listener_with_callback("change", f.as_ref().unchecked_ref());
					}
				});
			});
		}
		let dark = Memo::new(move |_| match theme.get() {
			Theme::System => system_dark.get(),
			Theme::Light => false,
			Theme::Dark | Theme::Contrast => true,
		});
		let settings = Self {
			theme,
			query,
			look,
			unit,
			hold_writes,
			language,
			layout,
			dark,
		};

		// The page's colors (see the tokens in main.css); remembered here for the next first paint.
		Effect::new(move |_| {
			let chosen = theme.get();
			apply_theme(chosen);
			remember(THEME_KEY, theme_name(chosen));
		});
		Effect::new(move |_| {
			let look = look.get();
			unit.set(apply_look(look));
			remember(LOOK_KEY, &look_text(look));
		});

		// The stored copy once the link is up (again after a reconnect if the first try failed). Nothing is saved
		// before it arrived. Changes this browser hadn't saved yet (the page closed within a moment of them) win over
		// it, for what this browser keeps too: theme, look and panes; and so does a language chosen here.
		let saved = StoredValue::new(None::<UserSettings>);
		let state = api.state();
		Effect::new(move |_| {
			if !matches!(state.get(), LinkState::Connected(_)) || saved.with_value(Option::is_some) {
				return;
			}
			spawn_local(async move {
				if let Ok(Reply::Settings(stored)) = api.call(CatalogCall::Settings).await {
					let mut merged = stored.clone();
					if remembered(PENDING_KEY).is_some_and(|who| who == user.to_string()) {
						let here = untrack(|| settings.snapshot());
						merged.theme = here.theme;
						merged.layout = here.layout;
						merged.look = here.look;
					}
					if let Some(chosen) = crate::language::unsaved() {
						if stored.language == chosen {
							crate::language::saved();
						}
						merged.language = chosen;
					}
					saved.set_value(Some(stored));
					settings.restore(merged);
				}
			});
		});

		// Save a moment after the last change.
		let round = StoredValue::new(0_u32);
		Effect::new(move |before: Option<UserSettings>| {
			let now = settings.snapshot();
			let changed = saved.with_value(|s| match s {
				Some(s) => *s != now,
				None => before.as_ref().is_some_and(|b| *b != now),
			});
			if !changed {
				return now;
			}
			remember(PENDING_KEY, &user.to_string());
			round.update_value(|r| *r = r.wrapping_add(1));
			let mine = round.get_value();
			set_timeout(
				move || {
					if round.try_get_value() != Some(mine) || saved.with_value(Option::is_none) {
						return;
					}
					let now = untrack(|| settings.snapshot());
					saved.set_value(Some(now.clone()));
					spawn_local(async move {
						let done = api.call(CatalogCall::SaveSettings { settings: now }).await.is_ok();
						if done && round.try_get_value() == Some(mine) {
							forget(PENDING_KEY);
							crate::language::saved();
						}
					});
				},
				SAVE_AFTER,
			);
			now
		});
		settings
	}

	/// The settings as stored (tracked).
	fn snapshot(self) -> UserSettings {
		let query = self.query.get();
		UserSettings {
			theme: self.theme.get(),
			query_options: query.set,
			max_rows: query.max_rows,
			layout: self.layout.get(),
			look: self.look.get(),
			hold_writes_on_production: self.hold_writes.get(),
			language: self.language.get(),
		}
	}

	fn restore(self, stored: UserSettings) {
		self.theme.set(stored.theme);
		self.query.set(WindowOptions {
			set: stored.query_options,
			max_rows: stored.max_rows,
		});
		self.layout.set(stored.layout);
		self.look.set(stored.look.clamped());
		self.hold_writes.set(stored.hold_writes_on_production);
		// Never chosen: what this browser speaks stays.
		if !stored.language.is_empty() {
			self.language.set(stored.language.clone());
			// Chosen in another browser: this one starts again in it.
			crate::language::follow(&stored.language);
		}
	}

	/// Changes the language: saved first, as the page starts again for it.
	pub(crate) fn speak(self, api: Api, tag: &str) {
		self.language.set(tag.to_owned());
		let tag = tag.to_owned();
		let settings = untrack(|| self.snapshot());
		spawn_local(async move {
			let done = api.call(CatalogCall::SaveSettings { settings }).await.is_ok();
			crate::language::choose(&tag);
			if done {
				crate::language::saved();
			}
		});
	}
}

/// The height of a row of results on the screen, in CSS pixels (`--row-h`).
pub(crate) fn row_height() -> f64 {
	use_context::<Settings>().map_or(28.0, |s| row_pixels(s.look.get(), s.unit.get()))
}

/// CSS pixels per design pixel (tracked); 1 outside the shell.
pub(crate) fn use_unit() -> Signal<f64> {
	use_context::<Settings>().map_or_else(|| Signal::stored(1.0), |s| s.unit.into())
}

pub(crate) fn use_settings() -> Settings {
	expect_context::<Settings>()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_look_survives_the_browser_copy() {
		let look = Look {
			accent: Accent::Teal,
			code_colors: CodeColors::Classic,
			code_size: 16,
			row_height: 24,
			explorer_right: true,
			scale: 125,
		};
		assert_eq!(look_from(&look_text(look)), look);
		assert_eq!(look_from(""), Look::default());
		assert_eq!(
			look_from("pink,9,200,3"),
			Look {
				code_size: 18,
				..Look::default()
			}
		);
	}
}
