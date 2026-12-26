//! Writes `plan-icons.css`: SSMW's own execution plan operator icons (drawn for SSMW, in the stroke style of the
//! Lucide icons the rest of the app uses), as `.i-op-*` CSS masks. To change one: edit its drawing below and run
//! `cargo xtask plan-icons`; a test fails while the CSS is out of date.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};

use crate::icons::data_uri;

const CSS: &str = "apps/ui/styles/plan-icons.css";

/// A B-tree: a root page over three leaf pages (filled for a clustered index: the leaves are the data).
const TREE: &str = "<rect x='9' y='2' width='6' height='4' rx='1'/><path d='M12 6v3M5 9h14M5 9v3M12 9v3M19 9v3'/>";
const LEAVES: &str = "<rect x='2' y='12' width='6' height='4' rx='1'/><rect x='9' y='12' width='6' height='4' rx='1'/>\
	<rect x='16' y='12' width='6' height='4' rx='1'/>";
const FILLED: &str = "<rect x='2' y='12' width='6' height='4' rx='1' fill='%'/><rect x='9' y='12' width='6' height='4' \
	rx='1' fill='%'/><rect x='16' y='12' width='6' height='4' rx='1' fill='%'/>";
/// Under the leaves: a sweep along all of them (scan) or an arrow up to one (seek).
const SWEEP: &str = "<path d='M3 21h17M17 19l3 2-3 2'/>";
const POINT: &str = "<path d='M12 23v-4M10 21l2-2 2 2'/>";
/// A table: a frame with its header row.
const TABLE: &str = "<rect x='2' y='3' width='14' height='14' rx='2'/><path d='M2 8h14'/>";

fn tree(filled: bool, under: &str) -> String {
	let leaves = if filled {
		FILLED.replace('%', "#000")
	} else {
		LEAVES.to_owned()
	};
	format!("{TREE}{leaves}{under}")
}

/// Every icon: its name (`.i-op-<name>`) and drawing.
#[allow(clippy::too_many_lines, reason = "a table of drawings")]
fn icons() -> Vec<(&'static str, String)> {
	let own = |d: &str| d.to_owned();
	vec![
		("clustered-scan", tree(true, SWEEP)),
		("clustered-seek", tree(true, POINT)),
		("index-scan", tree(false, SWEEP)),
		("index-seek", tree(false, POINT)),
		(
			"table-scan",
			own(
				"<rect x='2' y='3' width='20' height='14' rx='2'/><path d='M2 8h20M2 12.5h20'/><path d='M3 21h17M17 19l3 2-3 2'/>",
			),
		),
		(
			"columnstore",
			own(
				"<rect x='3' y='3' width='4' height='18' rx='1'/><rect x='10' y='3' width='4' height='18' rx='1'/>\
				 <rect x='17' y='3' width='4' height='18' rx='1'/>",
			),
		),
		(
			"key-lookup",
			own("<circle cx='7' cy='12' r='4'/><path d='M11 12h10M18 12v4M21 12v3'/>"),
		),
		(
			"rid-lookup",
			own("<path d='M5 2h10l4 4v16H5z'/><path d='M8 13h8' stroke-width='3'/><path d='M8 8h4M8 18h8'/>"),
		),
		(
			"nested-loops",
			own(
				"<path d='M4 12a8 8 0 0 1 14-5.3'/><path d='M18 2v5h-5'/><path d='M20 12a8 8 0 0 1-14 5.3'/>\
				 <path d='M6 22v-5h5'/><circle cx='12' cy='12' r='1.5'/>",
			),
		),
		("hash-match", own("<path d='M10 3 8 21M16 3l-2 18M4 9h17M3 15h17'/>")),
		(
			"merge-join",
			own("<path d='M2 5c6 0 6 7 12 7h7M2 19c6 0 6-7 12-7'/><path d='m18 9 3 3-3 3'/>"),
		),
		(
			"adaptive-join",
			own("<path d='M2 12h6l5-7h8M8 12l5 7h8'/><path d='M18 2l3 3-3 3M18 16l3 3-3 3'/>"),
		),
		("aggregate", own("<path d='M18 4H6l6 8-6 8h12'/>")),
		(
			"sort",
			own("<path d='M3 5h12M3 11h9M3 17h6'/><path d='M19 4v16M16 17l3 3 3-3'/>"),
		),
		("top", own("<path d='M4 3h16'/><path d='M12 21V8M8 12l4-4 4 4'/>")),
		("filter", own("<path d='M3 4h18l-7 8.5V19l-4 2v-8.5z'/>")),
		(
			"compute",
			own("<path d='M11 4c-2.5 0-3 1.5-3 3.5V20M5 10h6'/><path d='m14 11 7 9M21 11l-7 9'/>"),
		),
		(
			"constant-scan",
			own("<path d='M7 4H4v16h3M17 4h3v16h-3'/><path d='M9 9h6M9 15h6'/>"),
		),
		(
			"gather",
			own("<path d='M2 5h7l5 7h8M2 12h20M2 19h7l5-7'/><path d='m19 9 3 3-3 3'/>"),
		),
		("distribute", own("<path d='M2 12h7l5-7h8M9 12h13M9 12l5 7h8'/>")),
		("repartition", own("<path d='M2 6h5l10 12h5M2 18h5L17 6h5'/>")),
		(
			"spool",
			own("<circle cx='9' cy='11' r='7'/><circle cx='9' cy='11' r='2'/><path d='M9 18h13'/>"),
		),
		("insert", format!("{TABLE}<path d='M19 14v8M15 18h8'/>")),
		("update", format!("{TABLE}<path d='m14 22 8-8-2.5-2.5-8 8V22z'/>")),
		("delete", format!("{TABLE}<path d='m16 15 6 6M22 15l-6 6'/>")),
		(
			"concatenation",
			own("<path d='M2 5h7M2 12h7M2 19h7'/><path d='M9 5c4 0 4 7 8 7M9 19c4 0 4-7 8-7M9 12h12'/>"),
		),
		(
			"segment",
			own("<path d='M3 4h18M3 8h18M3 16h18M3 20h18'/><path d='M1 12h3M7 12h4M14 12h4M21 12h2'/>"),
		),
		(
			"window",
			own("<path d='M3 3h18M3 21h18'/><rect x='2' y='8' width='20' height='8' rx='1'/><path d='M8 12h8'/>"),
		),
		(
			"assert",
			own("<circle cx='12' cy='12' r='9'/><path d='m8 12 3 3 5-6'/>"),
		),
		(
			"bitmap",
			own(
				"<rect x='3' y='3' width='18' height='18' rx='2'/><path d='M8 8h.01M12 12h.01M16 8h.01M8 16h.01M16 16h.01' \
				 stroke-width='3'/>",
			),
		),
		(
			"remote",
			own(
				"<rect x='2' y='3' width='8' height='6' rx='1'/><rect x='14' y='15' width='8' height='6' rx='1'/>\
				 <path d='M6 9v5a4 4 0 0 0 4 4h4'/>",
			),
		),
		(
			"function",
			own(
				"<path d='M8 3H6a2 2 0 0 0-2 2v4l-2 3 2 3v4a2 2 0 0 0 2 2h2M16 3h2a2 2 0 0 1 2 2v4l2 3-2 3v4a2 2 0 0 1-2 2h-2'/>\
				 <path d='M9 9h6M9 15h6'/>",
			),
		),
		(
			"statement",
			own("<path d='M5 2h10l4 4v16H5z'/><path d='M8 7h4M8 12h8M8 17h8'/>"),
		),
		(
			"operator",
			own("<rect x='4' y='4' width='16' height='16' rx='3'/><path d='M9 12h6'/>"),
		),
	]
}

fn css() -> String {
	let mut css = String::from("/* Generated by `cargo xtask plan-icons`: SSMW's own plan operator icons. */\n");
	for (name, drawing) in icons() {
		let _ = write!(css, "\n.i-op-{name} {{\n\t--i: url(\"{}\");\n}}\n", data_uri(&drawing));
	}
	css
}

pub(crate) fn write(root: &Path) -> Result<()> {
	std::fs::write(root.join(CSS), css()).context(CSS)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn plan_icons_css_is_current() {
		let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(CSS);
		let written = std::fs::read_to_string(&path).unwrap_or_default();
		assert!(written == css(), "{CSS} is out of date: run `cargo xtask plan-icons`");
	}

	#[test]
	fn names_are_unique_and_drawings_quoted() {
		let all = icons();
		let mut names: Vec<_> = all.iter().map(|(n, _)| *n).collect();
		names.sort_unstable();
		names.dedup();
		assert_eq!(names.len(), all.len());
		assert!(all.iter().all(|(_, d)| !d.contains('"') && d.starts_with('<')));
	}
}
