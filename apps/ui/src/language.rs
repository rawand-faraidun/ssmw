//! The language of the app: which there are, which one this browser uses, and loading its texts before anything is
//! drawn. How texts are written and translated: `ssmw_ui_kit::i18n`, and `docs/languages.md` for adding a language.

use std::cell::Cell;
use std::collections::BTreeMap;

use js_sys::{Array, Object, Reflect};
use leptos::prelude::*;
use ssmw_ui_kit::i18n::{Text, Words, speak};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::settings::{forget, remember, remembered};

/// A language the app speaks. Every one but English has a file `www/locales/<tag>.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Language {
	/// BCP 47 tag.
	pub(crate) tag: &'static str,
	/// Its name in itself.
	pub(crate) name: &'static str,
	/// Written from right to left.
	pub(crate) rtl: bool,
}

/// `cargo xtask locales` checks that each has its file, and each file is here.
pub(crate) const LANGUAGES: [Language; 2] = [
	Language {
		tag: "en",
		name: "English",
		rtl: false,
	},
	Language {
		tag: "ckb",
		name: "کوردی",
		rtl: true,
	},
];

/// This browser's copy of the choice (a tag), for the next start.
const KEY: &str = "ssmw.language";
/// Set while the choice isn't in the user's settings yet: made before they signed in, or not saved.
const UNSAVED_KEY: &str = "ssmw.language.unsaved";

thread_local! {
	/// The page starts again for another language: nothing to ask about leaving it.
	static LEAVING: Cell<bool> = const { Cell::new(false) };
	/// The language whose file didn't load: the page is in English instead.
	static MISSING: Cell<Option<Language>> = const { Cell::new(None) };
}

/// The choice this browser remembers; empty when there is none: the browser's own language then.
pub(crate) fn chosen() -> String {
	remembered(KEY).or_else(in_address).unwrap_or_default()
}

/// Where the choice is when the browser keeps nothing for the page: `?lang=`.
fn in_address() -> Option<String> {
	let search = window().location().search().ok()?;
	pairs(&search).find_map(|pair| pair.strip_prefix("lang=").map(str::to_owned))
}

fn pairs(search: &str) -> impl Iterator<Item = &str> {
	search
		.trim_start_matches('?')
		.split('&')
		.filter(|pair| !pair.is_empty())
}

/// A choice that isn't in the user's settings yet.
pub(crate) fn unsaved() -> Option<String> {
	remembered(UNSAVED_KEY)
}

pub(crate) fn saved() {
	forget(UNSAVED_KEY);
}

/// Whether the page is starting again for another language.
pub(crate) fn leaving() -> bool {
	LEAVING.get()
}

/// The language this page should speak, when its file didn't load.
pub(crate) fn missing() -> Option<Language> {
	MISSING.get()
}

/// The language the page speaks with the choice `tag`, where the browser prefers `preferred` (best first).
fn language_for<'a>(tag: &'a str, preferred: impl IntoIterator<Item = &'a str>) -> Language {
	std::iter::once(tag)
		.chain(preferred)
		.find_map(|t| LANGUAGES.into_iter().find(|l| l.tag == language_code(t)))
		.unwrap_or(LANGUAGES[0])
}

/// The first part of a tag. Browsers also say `ku` for Central Kurdish, with its script or a country it is written in.
fn language_code(tag: &str) -> String {
	let tag = tag.to_ascii_lowercase();
	let mut parts = tag.split('-');
	let code = parts.next().unwrap_or_default();
	if code == "ku" && parts.any(|part| matches!(part, "arab" | "iq" | "ir")) {
		return "ckb".to_owned();
	}
	code.to_owned()
}

fn language_of(tag: &str) -> Language {
	let preferred: Vec<String> = window()
		.navigator()
		.languages()
		.iter()
		.filter_map(|l| l.as_string())
		.collect();
	language_for(tag, preferred.iter().map(String::as_str))
}

/// The language the page speaks now.
pub(crate) fn current() -> Language {
	let tag = document().document_element().and_then(|r| r.get_attribute("lang"));
	LANGUAGES
		.into_iter()
		.find(|l| Some(l.tag) == tag.as_deref())
		.unwrap_or(LANGUAGES[0])
}

/// The user chose `tag`, here and for the next start. A page that speaks another language starts again.
pub(crate) fn choose(tag: &str) {
	remember(UNSAVED_KEY, tag);
	start_in(tag);
}

/// The user's settings say `tag`. A page whose language didn't load stays as it is: it would start again forever.
pub(crate) fn follow(tag: &str) {
	if missing().is_none() {
		start_in(tag);
	}
}

/// Starts the page again in the language of `tag`, unless it speaks it.
pub(crate) fn start_in(tag: &str) {
	remember(KEY, tag);
	if language_of(tag) == current() {
		return;
	}
	LEAVING.set(true);
	let location = window().location();
	if remembered(KEY).as_deref() == Some(tag) {
		let _ = location.reload();
	} else {
		let search = location.search().unwrap_or_default();
		let lang = format!("lang={tag}");
		let search: Vec<&str> = pairs(&search)
			.filter(|pair| !pair.starts_with("lang="))
			.chain([lang.as_str()])
			.collect();
		let _ = location.set_search(&search.join("&"));
	}
}

/// Loads the chosen language, then runs `start`: at once for English, and in English when the file can't be loaded.
pub(crate) fn begin(start: impl FnOnce() + 'static) {
	let language = language_of(&chosen());
	if language == LANGUAGES[0] {
		return start();
	}
	// Leptos starts its own executor when it mounts: this runs before.
	spawn_local(async move {
		match load(language).await {
			Ok(words) => {
				speak(words);
				if let Some(root) = document().document_element() {
					let _ = root.set_attribute("lang", language.tag);
					let _ = root.set_attribute("dir", if language.rtl { "rtl" } else { "ltr" });
				}
			}
			Err(e) => {
				leptos::logging::error!("{}: {e:?}", language.tag);
				MISSING.set(Some(language));
			}
		}
		start();
	});
}

async fn load(language: Language) -> Result<Words, JsValue> {
	let response: web_sys::Response = JsFuture::from(window().fetch_with_str(&format!("/locales/{}.json", language.tag)))
		.await?
		.dyn_into()?;
	if !response.ok() {
		return Err(JsValue::from(response.status()));
	}
	let file = JsFuture::from(response.json()?).await?;
	let texts = entries(&Reflect::get(&file, &"texts".into())?)
		.filter_map(|(english, translated)| {
			let text = match translated.as_string() {
				// Not translated yet.
				Some(t) if t.is_empty() => return None,
				Some(t) => Text::One(kept(t)),
				None => Text::Plural(
					entries(&translated)
						.filter_map(|(category, form)| Some((category, kept(form.as_string()?))))
						.collect(),
				),
			};
			Some((kept(english), text))
		})
		.collect::<BTreeMap<_, _>>();
	PLURALS.with(|p| {
		*p.borrow_mut() = Some(js_sys::Intl::PluralRules::new(
			&Array::of1(&language.tag.into()),
			&Object::new(),
		));
	});
	Ok(Words {
		texts,
		category,
		rtl: language.rtl,
	})
}

thread_local! {
	static PLURALS: std::cell::RefCell<Option<js_sys::Intl::PluralRules>> = const { std::cell::RefCell::new(None) };
}

fn category(n: f64) -> String {
	PLURALS.with(|p| {
		p.borrow()
			.as_ref()
			.map_or_else(|| "other".to_owned(), |rules| rules.select(n).into())
	})
}

/// The texts live as long as the page.
fn kept(text: String) -> &'static str {
	Box::leak(text.into_boxed_str())
}

fn entries(object: &JsValue) -> impl Iterator<Item = (String, JsValue)> + use<> {
	object
		.dyn_ref::<Object>()
		.map_or_else(Array::new, Object::entries)
		.to_vec()
		.into_iter()
		.filter_map(|entry| {
			let entry: Array = entry.dyn_into().ok()?;
			Some((entry.get(0).as_string()?, entry.get(1)))
		})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_choice_wins_over_the_browser_and_english_is_last() {
		let tag = |choice, browser: &[&'static str]| language_for(choice, browser.iter().copied()).tag;
		assert_eq!(tag("en", &["ckb-IQ"]), "en");
		assert_eq!(tag("", &["de-DE", "ckb-IQ", "en"]), "ckb");
		assert_eq!(tag("", &["de"]), "en");
		// A language of a later build.
		assert_eq!(tag("fr", &["ckb"]), "ckb");
		// Kurmanji is another language, in another script.
		assert_eq!(tag("", &["ku-TR", "ku"]), "en");
		assert_eq!(tag("", &["ku-Arab-IQ"]), "ckb");
	}
}
