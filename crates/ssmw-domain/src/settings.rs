//! Each user's own settings, kept by SSMW so they follow the user to any browser: theme, the query options new
//! windows start with, the look, the panes.

use serde::{Deserialize, Serialize};

use crate::query::QueryOptions;

/// Light or dark colors; `System` follows the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Theme {
	#[default]
	System,
	Light,
	Dark,
	/// Black, white and yellow, for weak sight or bad screens.
	Contrast,
}

/// The color of buttons and selections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Accent {
	#[default]
	Violet,
	Indigo,
	Blue,
	Teal,
	Green,
	Orange,
	Red,
	Slate,
}

/// Colors of T-SQL in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CodeColors {
	#[default]
	Violet,
	/// Blue keywords, red strings, green comments: what years of T-SQL tools have taught.
	Classic,
}

/// How the app looks, besides its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
	pub accent: Accent,
	pub code_colors: CodeColors,
	/// Size of everything, in percent of the normal size ([`Look::NORMAL_SIZE`] of the design size).
	pub scale: u8,
	/// Text size of the editor in pixels at 100%.
	pub code_size: u8,
	/// Height of a row in results and lists, in pixels at 100%.
	pub row_height: u8,
	/// Object Explorer on the right of the documents.
	pub explorer_right: bool,
}

impl Look {
	pub const CODE_SIZES: std::ops::RangeInclusive<u8> = 11..=18;
	pub const SCALES: [u8; 9] = [70, 80, 90, 100, 110, 125, 150, 175, 200];
	/// Compact, standard, roomy.
	pub const ROW_HEIGHTS: [u8; 3] = [24, 28, 34];
	/// What 100 % draws, as a share of the design size: a compact app at its normal size.
	pub const NORMAL_SIZE: f64 = 0.81;

	/// CSS pixels per design pixel at this zoom (before the browser's own text size).
	pub fn design_share(self) -> f64 {
		f64::from(self.scale) / 100.0 * Self::NORMAL_SIZE
	}

	/// Sizes the app offers (a stored value may come from another build).
	#[must_use]
	pub fn clamped(self) -> Self {
		let row_height = if Self::ROW_HEIGHTS.contains(&self.row_height) {
			self.row_height
		} else {
			Self::default().row_height
		};
		let scale = if Self::SCALES.contains(&self.scale) {
			self.scale
		} else {
			Self::default().scale
		};
		Self {
			scale,
			code_size: self.code_size.clamp(*Self::CODE_SIZES.start(), *Self::CODE_SIZES.end()),
			row_height,
			..self
		}
	}

	/// The next larger (`up`) or smaller size the app offers; the same at either end.
	#[must_use]
	pub fn zoomed(self, up: bool) -> Self {
		let mut sizes = Self::SCALES.into_iter();
		let next = if up {
			sizes.find(|s| *s > self.scale)
		} else {
			sizes.rev().find(|s| *s < self.scale)
		};
		Self {
			scale: next.unwrap_or(self.scale),
			..self
		}
	}
}

impl Default for Look {
	fn default() -> Self {
		Self {
			accent: Accent::Violet,
			code_colors: CodeColors::Violet,
			scale: 100,
			code_size: 14,
			row_height: 28,
			explorer_right: false,
		}
	}
}

/// The panes around the documents: shown or hidden, and their widths in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaneLayout {
	pub explorer: bool,
	pub properties: bool,
	pub explorer_width: i32,
	pub properties_width: i32,
	/// A query window's results beside its script instead of below it.
	pub results_beside: bool,
	/// The script's part of a query window, in percent; the results have the rest.
	pub script_share: u8,
}

impl PaneLayout {
	pub const MIN_WIDTH: i32 = 160;
	pub const MAX_WIDTH: i32 = 720;
	/// What a pane that shares the room with another keeps at least, and gets at most, in percent.
	pub const SHARES: std::ops::RangeInclusive<u8> = 15..=85;

	/// Widths kept in range (a stored value may come from an older build or another screen).
	#[must_use]
	pub fn clamped(self) -> Self {
		Self {
			explorer_width: self.explorer_width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
			properties_width: self.properties_width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
			script_share: self.script_share.clamp(*Self::SHARES.start(), *Self::SHARES.end()),
			..self
		}
	}
}

impl Default for PaneLayout {
	fn default() -> Self {
		Self {
			explorer: true,
			properties: false,
			explorer_width: 300,
			properties_width: 260,
			results_beside: false,
			script_share: 43,
		}
	}
}

/// Keys the user gave a command, besides those it has anyway.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OwnKeys {
	/// The command, by the name the app has for it (`parse`, `own-2`).
	pub command: String,
	/// `Ctrl Alt G`: Ctrl, Alt, Shift in this order, then one key.
	pub keys: String,
}

/// A statement of the user's own, run with a key, from the menu or from the toolbar, with what is selected behind it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnQuery {
	pub name: String,
	pub text: String,
	/// It has a button in the toolbar of query windows.
	pub in_toolbar: bool,
}

impl OwnQuery {
	/// Its name, else the start of its text.
	#[must_use]
	pub fn label(&self, at: usize) -> String {
		if !self.name.is_empty() {
			return self.name.clone();
		}
		match self.text.lines().next().unwrap_or_default() {
			"" => (at + 1).to_string(),
			line => line.chars().take(40).collect(),
		}
	}

	/// What runs: the selected text takes the place of `{selection}`, or goes behind the text.
	#[must_use]
	pub fn with_selection(&self, selected: &str) -> String {
		if self.text.contains("{selection}") {
			self.text.replace("{selection}", selected)
		} else if selected.is_empty() {
			self.text.clone()
		} else {
			format!("{} {selected}", self.text)
		}
	}
}

/// What the user made of keys and toolbar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Commands {
	pub keys: Vec<OwnKeys>,
	pub queries: Vec<OwnQuery>,
	/// The buttons of a query window's toolbar, by command, besides Execute, Stop and the database.
	pub toolbar: Vec<String>,
}

impl Commands {
	pub const MOST_KEYS: usize = 100;
	pub const MOST_QUERIES: usize = 10;
	pub const NAME_CHARS: usize = 60;
	pub const TEXT_CHARS: usize = 4_000;

	/// Without what can't be used: a stored value may come from another build.
	#[must_use]
	pub fn normalized(mut self) -> Self {
		let short = |text: &str, most: usize| -> String { text.trim().chars().take(most).collect() };
		self
			.keys
			.retain(|k| !k.command.is_empty() && !k.keys.is_empty() && k.command.len() <= 40 && k.keys.len() <= 40);
		self.keys.truncate(Self::MOST_KEYS);
		self.queries.truncate(Self::MOST_QUERIES);
		for query in &mut self.queries {
			query.name = short(&query.name, Self::NAME_CHARS);
			query.text = short(&query.text, Self::TEXT_CHARS);
		}
		self.toolbar.retain(|c| !c.is_empty() && c.len() <= 40);
		self.toolbar.truncate(40);
		self
	}

	/// The command these keys belong to.
	#[must_use]
	pub fn of_keys(&self, keys: &str) -> Option<&str> {
		self.keys.iter().find(|k| k.keys == keys).map(|k| k.command.as_str())
	}

	#[must_use]
	pub fn keys_of(&self, command: &str) -> Option<&str> {
		self.keys.iter().find(|k| k.command == command).map(|k| k.keys.as_str())
	}

	/// Gives a command these keys (none: takes them away). Another command that had them loses them.
	pub fn set_keys(&mut self, command: &str, keys: Option<&str>) {
		self
			.keys
			.retain(|k| k.command != command && Some(k.keys.as_str()) != keys);
		if let Some(keys) = keys {
			self.keys.push(OwnKeys {
				command: command.to_owned(),
				keys: keys.to_owned(),
			});
		}
	}
}

impl Default for Commands {
	fn default() -> Self {
		let toolbar = ["parse", "estimated-plan", "actual-plan", "format"];
		Self {
			keys: Vec::new(),
			queries: Vec::new(),
			toolbar: toolbar.map(str::to_owned).to_vec(),
		}
	}
}

/// Rows a query window keeps per result set unless the user chose otherwise.
pub const DEFAULT_MAX_ROWS: u64 = 200_000;
/// Most rows per result set a window may keep (the browser's memory is the limit).
pub const MAX_ROWS_LIMIT: u64 = 10_000_000;

/// One user's settings. Stored as JSON by name (see the SQLite adapter): add fields and variants, never rename them.
/// Fields added later get their default when an older stored copy is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettings {
	pub theme: Theme,
	/// `SET` options new query windows start with.
	pub query_options: QueryOptions,
	/// Rows per result set new query windows keep.
	pub max_rows: u64,
	pub layout: PaneLayout,
	pub look: Look,
	/// New query windows on a production server start with Hold writes on: changes wait for Commit.
	pub hold_writes_on_production: bool,
	/// The language of the app as a BCP 47 tag (`ckb`); empty when never chosen: the browser's.
	pub language: String,
	pub commands: Commands,
}

impl Default for UserSettings {
	fn default() -> Self {
		Self {
			theme: Theme::System,
			query_options: QueryOptions::default(),
			max_rows: DEFAULT_MAX_ROWS,
			layout: PaneLayout::default(),
			look: Look::default(),
			hold_writes_on_production: false,
			language: String::new(),
			commands: Commands::default(),
		}
	}
}

impl UserSettings {
	/// The settings with every number in range, and a language that can be one.
	#[must_use]
	pub fn normalized(mut self) -> Self {
		self.layout = self.layout.clamped();
		self.look = self.look.clamped();
		self.query_options = self.query_options.clamped();
		self.max_rows = self.max_rows.clamp(1, MAX_ROWS_LIMIT);
		self.commands = self.commands.normalized();
		let tag = self.language.as_str();
		if tag.len() > 35 || !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
			self.language.clear();
		}
		self
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn zooming_stops_at_either_end() {
		let look = Look::default();
		assert_eq!((look.zoomed(true).scale, look.zoomed(false).scale), (110, 90));
		let (least, most) = (Look { scale: 70, ..look }, Look { scale: 200, ..look });
		assert_eq!((least.zoomed(false), most.zoomed(true)), (least, most));
		assert_eq!(Look { scale: 3, ..look }.clamped().scale, 100);
	}

	#[test]
	fn a_hundred_percent_is_the_compact_normal_size() {
		assert!((Look::default().design_share() - 0.81).abs() < 1e-9);
	}

	#[test]
	fn keys_belong_to_one_command() {
		let mut commands = Commands::default();
		commands.set_keys("parse", Some("Ctrl Alt G"));
		commands.set_keys("format", Some("F9"));
		assert_eq!(commands.of_keys("Ctrl Alt G"), Some("parse"));
		commands.set_keys("format", Some("Ctrl Alt G"));
		assert_eq!(commands.of_keys("Ctrl Alt G"), Some("format"));
		assert_eq!((commands.keys_of("parse"), commands.of_keys("F9")), (None, None));
		commands.set_keys("format", None);
		assert_eq!(commands.keys.len(), 0);
	}

	#[test]
	fn own_queries_run_with_the_selection() {
		let query = |text: &str| OwnQuery {
			text: text.into(),
			..OwnQuery::default()
		};
		assert_eq!(
			query("EXEC sp_helptext").with_selection("vOrders"),
			"EXEC sp_helptext vOrders"
		);
		assert_eq!(query("EXEC sp_who2").with_selection(""), "EXEC sp_who2");
		assert_eq!(
			query("SELECT COUNT(*) FROM {selection};").with_selection("dbo.Order"),
			"SELECT COUNT(*) FROM dbo.Order;"
		);
		assert_eq!(
			(query("SELECT 1\nGO").label(0), query("").label(4)),
			("SELECT 1".into(), "5".into())
		);
	}

	#[test]
	fn own_queries_have_limits() {
		let wild = Commands {
			keys: vec![OwnKeys::default(); 3],
			queries: vec![
				OwnQuery {
					name: format!(" {} ", "n".repeat(90)),
					text: "x".repeat(9_000),
					in_toolbar: true,
				};
				30
			],
			toolbar: vec![String::new(), "parse".into()],
		}
		.normalized();
		assert_eq!((wild.keys.len(), wild.queries.len(), wild.toolbar.len()), (0, 10, 1));
		assert_eq!((wild.queries[0].name.len(), wild.queries[0].text.len()), (60, 4_000));
	}

	#[test]
	fn numbers_are_kept_in_range() {
		let wild = UserSettings {
			max_rows: 0,
			query_options: QueryOptions {
				textsize: 0,
				rowcount: u32::MAX,
				lock_timeout_ms: -7,
				..QueryOptions::default()
			},
			layout: PaneLayout {
				explorer_width: 5,
				properties_width: 99_999,
				script_share: 99,
				..PaneLayout::default()
			},
			look: Look {
				code_size: 90,
				row_height: 1,
				..Look::default()
			},
			language: "../ckb".into(),
			..UserSettings::default()
		}
		.normalized();
		assert_eq!((wild.max_rows, wild.language.as_str()), (1, ""));
		assert_eq!(
			(
				wild.query_options.textsize,
				wild.query_options.rowcount,
				wild.query_options.lock_timeout_ms
			),
			(1, i32::MAX.unsigned_abs(), -1)
		);
		assert_eq!((wild.look.code_size, wild.look.row_height), (18, 28));
		assert_eq!(
			(wild.layout.explorer_width, wild.layout.script_share),
			(PaneLayout::MIN_WIDTH, 85)
		);
		assert_eq!(wild.layout.properties_width, PaneLayout::MAX_WIDTH);
	}
}
