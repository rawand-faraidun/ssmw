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
}

impl PaneLayout {
	pub const MIN_WIDTH: i32 = 160;
	pub const MAX_WIDTH: i32 = 720;

	/// Widths kept in range (a stored value may come from an older build or another screen).
	#[must_use]
	pub fn clamped(self) -> Self {
		Self {
			explorer_width: self.explorer_width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
			properties_width: self.properties_width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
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
		assert_eq!(wild.layout.explorer_width, PaneLayout::MIN_WIDTH);
		assert_eq!(wild.layout.properties_width, PaneLayout::MAX_WIDTH);
	}
}
