//! The menu bar of macOS. The page knows what is in the menus and sends the lists (`system_menu.rs` in `apps/ui`);
//! what macOS does itself, like Copy and Hide, is added here.

use std::sync::{Mutex, PoisonError};

use tauri::menu::{
	AboutMetadata, CheckMenuItemBuilder, IsMenuItem, Menu, MenuItemBuilder, PredefinedMenuItem, Submenu, SubmenuBuilder,
};
use tauri::{AppHandle, Manager as _, Wry};

const QUIT: &str = "quit";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Bar {
	words: Words,
	/// The number of Settings; none before the page is there.
	settings: Option<u32>,
	menus: Vec<List>,
}

/// The names of the app's own menu.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Words {
	about: String,
	settings: String,
	services: String,
	hide: String,
	hide_others: String,
	show_all: String,
	quit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct List {
	name: String,
	/// `None`: a line between two groups.
	items: Vec<Option<Line>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Line {
	/// macOS does this one.
	Own {
		own: Own,
		name: String,
	},
	Sub(List),
	Action {
		name: String,
		/// What the page is told when it is chosen.
		number: u32,
		keys: Option<String>,
		enabled: bool,
		checked: Option<bool>,
	},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Own {
	Cut,
	Copy,
	Paste,
	Minimize,
	Fullscreen,
}

impl Bar {
	/// Before the page is there, and when it never comes.
	fn first() -> Self {
		let own = |own, name: &str| {
			Some(Line::Own {
				own,
				name: name.to_owned(),
			})
		};
		Self {
			words: Words {
				about: "About SSMW".to_owned(),
				settings: "Settings…".to_owned(),
				services: "Services".to_owned(),
				hide: "Hide SSMW".to_owned(),
				hide_others: "Hide others".to_owned(),
				show_all: "Show all".to_owned(),
				quit: "Quit SSMW".to_owned(),
			},
			settings: None,
			menus: vec![
				List {
					name: "Edit".to_owned(),
					items: vec![own(Own::Cut, "Cut"), own(Own::Copy, "Copy"), own(Own::Paste, "Paste")],
				},
				List {
					name: "Window".to_owned(),
					items: vec![own(Own::Minimize, "Minimize")],
				},
			],
		}
	}

	/// The same to look at, but no key chooses anything.
	fn without_keys(&self) -> Self {
		let mut bar = self.clone();
		bar.menus = bar.menus.iter().map(List::without_keys).collect();
		bar
	}

	fn build(&self, app: &AppHandle) -> tauri::Result<Menu<Wry>> {
		let menu = Menu::new(app)?;
		menu.append(&self.own_menu(app)?)?;
		for list in &self.menus {
			menu.append(&list.build(app)?)?;
		}
		Ok(menu)
	}

	/// The one named after the app.
	fn own_menu(&self, app: &AppHandle) -> tauri::Result<Submenu<Wry>> {
		let words = &self.words;
		let about = AboutMetadata {
			version: Some(env!("CARGO_PKG_VERSION").to_owned()),
			copyright: app.config().bundle.copyright.clone(),
			website: Some(env!("CARGO_PKG_REPOSITORY").to_owned()),
			..AboutMetadata::default()
		};
		let settings = MenuItemBuilder::new(&words.settings)
			.id(self.settings.unwrap_or_default().to_string())
			.enabled(self.settings.is_some())
			.accelerator("Cmd+,")
			.build(app)?;
		// Not the one macOS has: it ends the app without a question.
		let quit = MenuItemBuilder::new(&words.quit)
			.id(QUIT)
			.accelerator("Cmd+Q")
			.build(app)?;
		SubmenuBuilder::new(app, "SSMW")
			.item(&PredefinedMenuItem::about(app, Some(&words.about), Some(about))?)
			.separator()
			.item(&settings)
			.separator()
			.item(&PredefinedMenuItem::services(app, Some(&words.services))?)
			.separator()
			.item(&PredefinedMenuItem::hide(app, Some(&words.hide))?)
			.item(&PredefinedMenuItem::hide_others(app, Some(&words.hide_others))?)
			.item(&PredefinedMenuItem::show_all(app, Some(&words.show_all))?)
			.separator()
			.item(&quit)
			.build()
	}
}

impl List {
	fn without_keys(&self) -> Self {
		let line = |line: &Line| match line {
			Line::Own { name, .. } => Line::Action {
				name: name.clone(),
				number: 0,
				keys: None,
				enabled: false,
				checked: None,
			},
			Line::Sub(list) => Line::Sub(list.without_keys()),
			Line::Action {
				name,
				number,
				enabled,
				checked,
				..
			} => Line::Action {
				name: name.clone(),
				number: *number,
				keys: None,
				enabled: *enabled,
				checked: *checked,
			},
		};
		Self {
			name: self.name.clone(),
			items: self.items.iter().map(|item| item.as_ref().map(line)).collect(),
		}
	}

	fn build(&self, app: &AppHandle) -> tauri::Result<Submenu<Wry>> {
		let menu = Submenu::new(app, &self.name, true)?;
		for line in &self.items {
			menu.append(&*match line {
				None => Box::new(PredefinedMenuItem::separator(app)?) as Box<dyn IsMenuItem<Wry>>,
				Some(line) => line.build(app)?,
			})?;
		}
		Ok(menu)
	}
}

impl Line {
	fn build(&self, app: &AppHandle) -> tauri::Result<Box<dyn IsMenuItem<Wry>>> {
		Ok(match self {
			Self::Own { own, name } => {
				let name = Some(name.as_str());
				Box::new(match own {
					Own::Cut => PredefinedMenuItem::cut(app, name),
					Own::Copy => PredefinedMenuItem::copy(app, name),
					Own::Paste => PredefinedMenuItem::paste(app, name),
					Own::Minimize => PredefinedMenuItem::minimize(app, name),
					Own::Fullscreen => PredefinedMenuItem::fullscreen(app, name),
				}?)
			}
			Self::Sub(list) => Box::new(list.build(app)?),
			Self::Action {
				name,
				number,
				keys,
				enabled,
				checked: Some(checked),
			} => {
				let item = CheckMenuItemBuilder::new(name)
					.id(number.to_string())
					.enabled(*enabled)
					.checked(*checked);
				Box::new(keys.iter().fold(item, CheckMenuItemBuilder::accelerator).build(app)?)
			}
			Self::Action {
				name,
				number,
				keys,
				enabled,
				checked: None,
			} => {
				let item = MenuItemBuilder::new(name).id(number.to_string()).enabled(*enabled);
				Box::new(keys.iter().fold(item, MenuItemBuilder::accelerator).build(app)?)
			}
		})
	}
}

/// What the menu bar shows now.
#[derive(Debug, Default)]
pub(crate) struct Shown(pub(crate) Mutex<Option<Bar>>);

pub(crate) fn begin(app: &AppHandle) -> tauri::Result<()> {
	show(app, &Bar::first())
}

fn show(app: &AppHandle, bar: &Bar) -> tauri::Result<()> {
	app.set_menu(bar.build(app)?).map(drop)
}

/// The page's lists changed.
#[tauri::command]
pub(crate) async fn set_menu(app: AppHandle, menu: Bar) -> Result<(), String> {
	{
		let shown = app.state::<Shown>();
		let mut shown = shown.0.lock().unwrap_or_else(PoisonError::into_inner);
		if shown.as_ref() == Some(&menu) {
			return Ok(());
		}
		*shown = Some(menu.clone());
	}
	put(&app, menu)
}

/// The page got ⌘K, the first key of two, or it has the second. macOS asks the menu bar about keys with ⌘ before the
/// page, so ⌘K ⌘C would copy in place of turning lines into comments.
#[tauri::command]
pub(crate) async fn second_key(app: AppHandle, waiting: bool) -> Result<(), String> {
	let shown = {
		let shown = app.state::<Shown>();
		let shown = shown.0.lock().unwrap_or_else(PoisonError::into_inner);
		shown.clone().unwrap_or_else(Bar::first)
	};
	put(&app, if waiting { shown.without_keys() } else { shown })
}

fn put(app: &AppHandle, menu: Bar) -> Result<(), String> {
	let handle = app.clone();
	// At once, not one trip to the main thread for each entry.
	app
		.run_on_main_thread(move || {
			if let Err(err) = show(&handle, &menu) {
				tracing::warn!(%err, "the menu bar can't be shown");
			}
		})
		.map_err(|e| e.to_string())
}

pub(crate) fn chosen(app: &AppHandle, id: &str) {
	if id == QUIT {
		if crate::closing::request(app, crate::closing::Then::End) {
			app.exit(0);
		}
	} else if let Ok(number) = id.parse::<u32>() {
		crate::window::tell(app, "menu", &number);
	}
}

#[cfg(test)]
mod tests {
	use super::{Bar, Line, Own};

	#[test]
	fn reads_what_the_page_sends() {
		let sent = r#"{
			"words": { "about": "a", "settings": "s", "services": "v", "hide": "h", "hideOthers": "o", "showAll": "l", "quit": "q" },
			"settings": 10042,
			"menus": [{ "name": "Edit", "items": [
				{ "name": "Undo", "number": 10000, "keys": "Cmd+Z", "enabled": true },
				null,
				{ "own": "copy", "name": "Copy" },
				{ "name": "Theme", "items": [{ "name": "Dark", "number": 10001, "enabled": true, "checked": false }] }
			] }]
		}"#;
		let bar: Bar = serde_json::from_str(sent).expect("a menu bar");
		let items = &bar.menus[0].items;
		assert!(matches!(
			&items[0],
			Some(Line::Action {
				number: 10000,
				keys: Some(_),
				checked: None,
				..
			})
		));
		assert_eq!(items[1], None);
		assert!(matches!(&items[2], Some(Line::Own { own: Own::Copy, .. })));
		assert!(matches!(&items[3], Some(Line::Sub(theme)) if theme.items.len() == 1));
		let quiet = bar.without_keys();
		assert!(quiet.menus[0].items.iter().flatten().all(|line| match line {
			Line::Own { .. } => false,
			Line::Action { keys, .. } => keys.is_none(),
			Line::Sub(_) => true,
		}));
	}
}
