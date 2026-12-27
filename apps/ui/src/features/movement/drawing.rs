//! Where a diagram's tables go, how the lines between them run, and the picture that is saved.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ssmw_domain::diagram::{Diagram, DiagramTable, Relation};

pub(super) const HEAD: f64 = 26.0;
pub(super) const ROW: f64 = 19.0;
/// Where a column's name begins: the mark of its keys is before it.
pub(super) const NAME_AT: f64 = 30.0;
const PAD: f64 = 8.0;
const NARROW: f64 = 110.0;
const WIDE: f64 = 360.0;
/// Between two layers: room for the lines.
const BETWEEN: f64 = 80.0;
const BELOW: f64 = 24.0;
/// How far a line runs straight out of a table, with the mark of its end.
const OUT: f64 = 14.0;
/// Around the whole.
const MARGIN: f64 = 24.0;

/// Which columns show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Columns {
	#[default]
	All,
	Keys,
	None,
}

/// A column as it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Line {
	pub(super) column: u32,
	/// `PK`, `FK`.
	pub(super) mark: &'static str,
	pub(super) name: String,
	pub(super) kind: String,
}

/// A table on the sheet.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Table {
	pub(super) x: f64,
	pub(super) y: f64,
	pub(super) w: f64,
	pub(super) h: f64,
	pub(super) title: String,
	pub(super) lines: Vec<Line>,
}

/// How wide a text of 12 pixels gets, about.
fn width(text: &str) -> f64 {
	let one = |c: char| match c {
		'i' | 'l' | 'j' | '.' | ',' | '(' | ')' | '\'' | '|' => 3.6,
		'm' | 'w' | 'M' | 'W' | '@' => 10.4,
		c if c >= '\u{1100}' => 12.5,
		c if c.is_uppercase() => 8.4,
		_ => 6.9,
	};
	text.chars().map(one).sum()
}

/// The text, or as much of it as fits.
fn fit(text: &str, most: f64) -> String {
	if width(text) <= most {
		return text.to_owned();
	}
	let mut out = String::new();
	for c in text.chars() {
		if width(&out) + width("…") + width(&c.to_string()) > most {
			break;
		}
		out.push(c);
	}
	out.push('…');
	out
}

/// A table as large as what it shows, at no place yet. `pointing`: its columns in foreign keys.
fn table(of: &DiagramTable, pointing: &BTreeSet<u32>, columns: Columns) -> Table {
	let shown = of.columns.iter().zip(0_u32..).filter(|(c, i)| match columns {
		Columns::All => true,
		Columns::Keys => c.primary || pointing.contains(i),
		Columns::None => false,
	});
	let lines: Vec<Line> = shown
		.map(|(c, column)| Line {
			column,
			mark: match (c.primary, pointing.contains(&column)) {
				(true, _) => "PK",
				(false, true) => "FK",
				(false, false) => "",
			},
			name: c.name.clone(),
			kind: format!("{}{}", c.type_name, if c.nullable { "?" } else { "" }),
		})
		.collect();
	let title = of.label();
	let widest = lines
		.iter()
		.map(|l| NAME_AT + width(&l.name) + 14.0 + width(&l.kind) + PAD)
		.fold(width(&title) * 1.08 + 2.0 * PAD, f64::max);
	let w = widest.clamp(NARROW, WIDE).ceil();
	let inside = w - NAME_AT - 14.0 - PAD;
	let count = u32::try_from(lines.len()).unwrap_or(u32::MAX);
	Table {
		x: 0.0,
		y: 0.0,
		w,
		h: HEAD + f64::from(count) * ROW + if lines.is_empty() { 0.0 } else { 4.0 },
		title: fit(&title, w - 2.0 * PAD),
		lines: lines
			.into_iter()
			.map(|l| {
				// The name needs its room first, the type gets what is left.
				let name = fit(&l.name, inside.max(20.0));
				let kind = fit(&l.kind, (inside - width(&name)).max(0.0));
				Line {
					name,
					kind: if kind == "…" { String::new() } else { kind },
					..l
				}
			})
			.collect(),
	}
}

/// The chosen tables, as large as what they show.
pub(super) fn tables(d: &Diagram, chosen: &BTreeSet<usize>, columns: Columns) -> BTreeMap<usize, Table> {
	let mut pointing: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
	for r in &d.relations {
		pointing
			.entry(r.from)
			.or_default()
			.extend(r.columns.iter().map(|(c, _)| *c));
	}
	let none = BTreeSet::new();
	chosen
		.iter()
		.filter_map(|&i| {
			let mine = u32::try_from(i).ok().and_then(|i| pointing.get(&i)).unwrap_or(&none);
			Some((i, table(d.tables.get(i)?, mine, columns)))
		})
		.collect()
}

/// Tables that hang together, as places in a list of nodes.
fn groups(count: usize, edges: &[(usize, usize)]) -> Vec<Vec<usize>> {
	fn root(of: &mut [usize], mut i: usize) -> usize {
		while of[i] != i {
			of[i] = of[of[i]];
			i = of[i];
		}
		i
	}
	let mut of: Vec<usize> = (0..count).collect();
	for &(a, b) in edges {
		let (a, b) = (root(&mut of, a), root(&mut of, b));
		of[a.max(b)] = a.min(b);
	}
	let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
	for i in 0..count {
		out.entry(root(&mut of, i)).or_default().push(i);
	}
	out.into_values().collect()
}

/// How far right each node goes: right of all it points at. Keys that go around in a circle are left out where the
/// circle closes.
fn depths(nodes: &[usize], points_at: &[Vec<usize>]) -> BTreeMap<usize, usize> {
	#[derive(Clone, Copy, PartialEq)]
	enum Seen {
		Open,
		Done,
	}
	let mut seen: BTreeMap<usize, Seen> = BTreeMap::new();
	let mut depth: BTreeMap<usize, usize> = BTreeMap::new();
	for &start in nodes {
		if seen.contains_key(&start) {
			continue;
		}
		let mut stack = vec![(start, 0)];
		seen.insert(start, Seen::Open);
		while let Some((node, next)) = stack.pop() {
			if let Some(&to) = points_at[node].get(next) {
				stack.push((node, next + 1));
				if let std::collections::btree_map::Entry::Vacant(e) = seen.entry(to) {
					e.insert(Seen::Open);
					stack.push((to, 0));
				}
				continue;
			}
			let most = points_at[node]
				.iter()
				.filter(|to| seen.get(to) == Some(&Seen::Done))
				.filter_map(|to| depth.get(to))
				.map(|d| d + 1)
				.max();
			depth.insert(node, most.unwrap_or(0));
			seen.insert(node, Seen::Done);
		}
	}
	// What points at nothing goes right beside the first that points at it.
	for &node in nodes {
		if points_at[node].is_empty() {
			let nearest = nodes
				.iter()
				.filter(|n| points_at[**n].contains(&node))
				.map(|n| depth[n])
				.min();
			if let Some(d) = nearest.filter(|d| *d > 0) {
				depth.insert(node, d - 1);
			}
		}
	}
	depth
}

/// Tables of one group in layers from left to right; returns the size it takes. Places start at 0, 0.
fn layers(nodes: &[usize], points_at: &[Vec<usize>], boxes: &mut [Table]) -> (f64, f64) {
	let depth = depths(nodes, points_at);
	let mut by_depth: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
	for &n in nodes {
		by_depth.entry(depth[&n]).or_default().push(n);
	}
	let area: f64 = nodes
		.iter()
		.map(|&n| (boxes[n].w + BETWEEN) * (boxes[n].h + BELOW))
		.sum();
	let tall = (area.sqrt() * 1.1).max(900.0);
	// A layer that is too tall becomes several.
	let mut columns: Vec<Vec<usize>> = Vec::new();
	for layer in by_depth.into_values() {
		let mut column = Vec::new();
		let mut height = 0.0;
		for n in layer {
			if height > 0.0 && height + boxes[n].h > tall {
				columns.push(std::mem::take(&mut column));
				height = 0.0;
			}
			height += boxes[n].h + BELOW;
			column.push(n);
		}
		columns.push(column);
	}
	let mut beside: Vec<Vec<usize>> = points_at.to_vec();
	for &n in nodes {
		for &to in &points_at[n] {
			beside[to].push(n);
		}
	}
	let mut x = 0.0;
	for column in &columns {
		let mut y = 0.0;
		let mut widest = 0.0_f64;
		for &n in column {
			(boxes[n].x, boxes[n].y) = (x, y);
			y += boxes[n].h + BELOW;
			widest = widest.max(boxes[n].w);
		}
		x += widest + BETWEEN;
	}
	// Each table goes where its neighbours are, first in one direction, then in the other, a few times.
	for round in 0..10 {
		let order: Vec<usize> = if round % 2 == 0 {
			(0..columns.len()).collect()
		} else {
			(0..columns.len()).rev().collect()
		};
		for c in order {
			let mut wanted: Vec<(f64, usize)> = columns[c]
				.iter()
				.map(|&n| {
					let middle = |b: &Table| b.y + b.h / 2.0;
					let mut sum = 0.0;
					let mut count = 0.0;
					for &o in beside[n].iter().filter(|o| boxes[**o].x.total_cmp(&boxes[n].x).is_ne()) {
						sum += middle(&boxes[o]);
						count += 1.0;
					}
					let at = if count > 0.0 { sum / count } else { middle(&boxes[n]) };
					(at - boxes[n].h / 2.0, n)
				})
				.collect();
			wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
			let mut free = f64::NEG_INFINITY;
			let mut off = 0.0;
			for (y, n) in &wanted {
				boxes[*n].y = y.max(free);
				off += boxes[*n].y - y;
				free = boxes[*n].y + boxes[*n].h + BELOW;
			}
			// Pushed down only: the whole goes back up by what that was on average.
			let count = u32::try_from(wanted.len().max(1)).unwrap_or(u32::MAX);
			for (_, n) in &wanted {
				boxes[*n].y -= off / f64::from(count);
			}
			columns[c] = wanted.into_iter().map(|(_, n)| n).collect();
		}
	}
	let top = nodes.iter().map(|&n| boxes[n].y).fold(f64::INFINITY, f64::min);
	for &n in nodes {
		boxes[n].y = (boxes[n].y - top).round();
	}
	let bottom = nodes.iter().map(|&n| boxes[n].y + boxes[n].h).fold(0.0, f64::max);
	(x - BETWEEN, bottom)
}

/// Finds a place for every table: those that hang together in layers along their keys, one group after the other.
pub(super) fn arrange(d: &Diagram, on: &mut BTreeMap<usize, Table>) {
	let ids: Vec<usize> = on.keys().copied().collect();
	let place = |table: u32| ids.binary_search(&(table as usize)).ok();
	let mut points_at: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
	let mut edges = Vec::new();
	for r in &d.relations {
		if let (Some(from), Some(to)) = (place(r.from), place(r.to))
			&& from != to
			&& !points_at[from].contains(&to)
		{
			points_at[from].push(to);
			edges.push((from, to));
		}
	}
	let mut boxes: Vec<Table> = on.values().cloned().collect();
	let mut sized: Vec<(Vec<usize>, f64, f64)> = groups(ids.len(), &edges)
		.into_iter()
		.map(|nodes| {
			let (w, h) = layers(&nodes, &points_at, &mut boxes);
			(nodes, w, h)
		})
		.collect();
	// The largest first, tables on their own last; in rows about as wide as the whole is tall.
	sized.sort_by(|a, b| (b.0.len() > 1).cmp(&(a.0.len() > 1)).then(b.2.total_cmp(&a.2)));
	let area: f64 = sized.iter().map(|(_, w, h)| (w + BETWEEN) * (h + BELOW)).sum();
	let most = sized.iter().map(|(_, w, _)| *w).fold(area.sqrt() * 1.3, f64::max);
	let (mut x, mut y, mut tallest) = (0.0, 0.0, 0.0_f64);
	for (nodes, w, h) in &sized {
		if x > 0.0 && x + w > most {
			(x, y, tallest) = (0.0, y + tallest + 2.0 * BELOW, 0.0);
		}
		for &n in nodes {
			boxes[n].x += x;
			boxes[n].y += y;
		}
		x += w + if nodes.len() > 1 { BETWEEN } else { 2.0 * BELOW };
		tallest = tallest.max(*h);
	}
	for (table, to) in on.values_mut().zip(boxes) {
		(table.x, table.y) = (to.x + MARGIN, to.y + MARGIN);
	}
}

/// How much room all of it takes from 0, 0: lines between tables above each other go around their right side.
pub(super) fn extent(on: &BTreeMap<usize, Table>) -> (f64, f64) {
	on.values().fold((200.0, 100.0), |(w, h), t| {
		(w.max(t.x + t.w + 2.0 * MARGIN + t.h / 10.0), h.max(t.y + t.h + MARGIN))
	})
}

/// Where a line leaves a table, up and down: at its column, or at the head when that doesn't show.
fn height(t: &Table, column: Option<u32>) -> f64 {
	let row = t.lines.iter().zip(0_u32..).find(|(l, _)| Some(l.column) == column);
	t.y + row.map_or(HEAD / 2.0, |(_, i)| HEAD + (f64::from(i) + 0.5) * ROW)
}

/// The line of a key, with a crow's foot where many rows can be and a bar where there is one.
pub(super) fn path(d: &Diagram, r: &Relation, from: &Table, to: &Table) -> String {
	let first = r.columns.first();
	let (y1, y2) = (height(from, first.map(|c| c.0)), height(to, first.map(|c| c.1)));
	// The sides that face each other; both right ones when the tables are above each other.
	let (side1, side2) = if to.x + to.w + 2.0 * OUT <= from.x {
		(-1.0, 1.0)
	} else if from.x + from.w + 2.0 * OUT <= to.x {
		(1.0, -1.0)
	} else {
		(1.0, 1.0)
	};
	let edge = |t: &Table, side: f64| if side > 0.0 { t.x + t.w } else { t.x };
	let (x1, x2) = (edge(from, side1), edge(to, side2));
	let (a, b) = (x1 + side1 * OUT, x2 + side2 * OUT);
	let bend = if (side1 - side2).abs() < f64::EPSILON {
		24.0 + (y1 - y2).abs() * 0.12
	} else {
		((a - b).abs() / 2.0).max(16.0)
	};
	let mut out = format!(
		"M{x1:.1} {y1:.1}H{a:.1}C{:.1} {y1:.1} {:.1} {y2:.1} {b:.1} {y2:.1}H{x2:.1}",
		a + side1 * bend,
		b + side2 * bend,
	);
	let bar = |x: f64, y: f64| format!("M{x:.1} {:.1}v9", y - 4.5);
	if r.one {
		out.push_str(&bar(x1 + side1 * 6.0, y1));
	} else {
		let tip = x1 + side1 * 10.0;
		let _ = write!(out, "M{x1:.1} {:.1}L{tip:.1} {y1:.1}L{x1:.1} {:.1}", y1 - 5.0, y1 + 5.0);
	}
	if d.is_optional(r) {
		let _ = write!(
			out,
			"M{:.1} {y2:.1}a3.5 3.5 0 1 0 {:.1} 0a3.5 3.5 0 1 0 {:.1} 0",
			x2 + side2 * 4.0,
			side2 * 7.0,
			side2 * -7.0
		);
	} else {
		out.push_str(&bar(x2 + side2 * 6.0, y2));
	}
	out
}

fn escape(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	for c in text.chars() {
		match c {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' => out.push_str("&quot;"),
			c if c.is_control() => out.push(' '),
			c => out.push(c),
		}
	}
	out
}

/// The picture as a file: always on white, whatever colours the page has.
pub(super) fn svg(d: &Diagram, on: &BTreeMap<usize, Table>) -> String {
	let (w, h) = extent(on);
	let mut out = format!(
		"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\" \
		 font-family=\"system-ui, 'Segoe UI', 'Helvetica Neue', Arial, sans-serif\" font-size=\"12\">\n<rect width=\"100%\" \
		 height=\"100%\" fill=\"#ffffff\"/>\n"
	);
	for r in &d.relations {
		if let (Some(from), Some(to)) = (on.get(&(r.from as usize)), on.get(&(r.to as usize))) {
			let _ = writeln!(
				out,
				"<path d=\"{}\" fill=\"none\" stroke=\"#6b6780\"{}><title>{}</title></path>",
				path(d, r, from, to),
				if r.disabled { " stroke-dasharray=\"4 3\"" } else { "" },
				escape(&r.name)
			);
		}
	}
	for t in on.values() {
		let _ = writeln!(
			out,
			"<g transform=\"translate({:.1} {:.1})\"><rect width=\"{w:.0}\" height=\"{h:.0}\" fill=\"#ffffff\" \
			 stroke=\"#8a86a0\"/><rect width=\"{w:.0}\" height=\"{HEAD}\" fill=\"#ece9f6\" stroke=\"#8a86a0\"/><text x=\"{PAD}\" \
			 y=\"17\" font-weight=\"600\" fill=\"#1d1a2b\">{}</text>",
			t.x,
			t.y,
			escape(&t.title),
			w = t.w,
			h = t.h,
		);
		for (line, i) in t.lines.iter().zip(0_u32..) {
			let y = HEAD + f64::from(i) * ROW + 14.0;
			if !line.mark.is_empty() {
				let _ = write!(
					out,
					"<text x=\"{PAD}\" y=\"{y:.0}\" font-size=\"9\" font-weight=\"600\" fill=\"#5b4bb0\">{}</text>",
					line.mark
				);
			}
			let _ = writeln!(
				out,
				"<text x=\"{NAME_AT}\" y=\"{y:.0}\" fill=\"#1d1a2b\">{}</text><text x=\"{:.0}\" y=\"{y:.0}\" text-anchor=\"end\" \
				 fill=\"#6b6780\">{}</text>",
				escape(&line.name),
				t.w - PAD,
				escape(&line.kind)
			);
		}
		out.push_str("</g>\n");
	}
	out.push_str("</svg>\n");
	out
}

#[cfg(test)]
mod tests {
	use ssmw_domain::diagram::DiagramColumn;

	use super::*;

	fn diagram(names: &[&str], keys: &[(u32, u32)]) -> Diagram {
		let column = |name: &str, primary| DiagramColumn {
			name: name.into(),
			type_name: "int".into(),
			nullable: false,
			primary,
		};
		Diagram {
			tables: names
				.iter()
				.map(|name| DiagramTable {
					schema: "dbo".into(),
					name: (*name).into(),
					columns: vec![column("Id", true), column("Other", false), column("Note", false)],
				})
				.collect(),
			relations: keys
				.iter()
				.map(|&(from, to)| Relation {
					name: format!("FK_{from}<{to}"),
					from,
					to,
					columns: vec![(1, 0)],
					one: false,
					disabled: false,
					on_delete: "NO_ACTION".into(),
				})
				.collect(),
			truncated: false,
		}
	}

	fn laid_out(d: &Diagram, columns: Columns) -> BTreeMap<usize, Table> {
		let mut on = tables(d, &(0..d.tables.len()).collect(), columns);
		arrange(d, &mut on);
		on
	}

	fn apart(on: &BTreeMap<usize, Table>) {
		let all: Vec<&Table> = on.values().collect();
		for (i, a) in all.iter().enumerate() {
			assert!(a.x >= 0.0 && a.y >= 0.0, "{a:?}");
			for b in &all[i + 1..] {
				let over = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
				assert!(!over, "{} lies over {}", a.title, b.title);
			}
		}
	}

	#[test]
	fn what_is_pointed_at_is_left_and_nothing_overlaps() {
		let d = diagram(
			&["Customer", "Order", "Line", "Product", "Log", "Notes"],
			&[(1, 0), (2, 1), (2, 3)],
		);
		let on = laid_out(&d, Columns::All);
		apart(&on);
		assert!(on[&0].x + on[&0].w < on[&1].x);
		assert!(on[&1].x + on[&1].w < on[&2].x);
		// Beside what points at it, not at the far left.
		assert!((on[&3].x - on[&1].x).abs() < f64::EPSILON);
	}

	#[test]
	fn circles_selves_and_crowds_end() {
		let d = diagram(&["A", "B", "C"], &[(0, 1), (1, 2), (2, 0), (0, 0)]);
		apart(&laid_out(&d, Columns::Keys));
		let names: Vec<String> = (0..200).map(|i| format!("Table{i}")).collect();
		let names: Vec<&str> = names.iter().map(String::as_str).collect();
		let keys: Vec<(u32, u32)> = (1..150)
			.map(|i| (i, i / 7))
			.chain((1..50).map(|i| (i, 150 - i)))
			.collect();
		let on = laid_out(&diagram(&names, &keys), Columns::All);
		apart(&on);
		let (w, h) = extent(&on);
		assert!(w / h < 6.0 && h / w < 6.0, "{w} × {h}");
	}

	#[test]
	fn lines_start_at_their_columns() {
		let d = diagram(&["Customer", "Order"], &[(1, 0)]);
		let on = laid_out(&d, Columns::Keys);
		// Only key columns show: Id and Other.
		assert_eq!(on[&1].lines.len(), 2);
		let line = path(&d, &d.relations[0], &on[&1], &on[&0]);
		let start = format!("M{:.1} {:.1}H", on[&1].x, on[&1].y + HEAD + 1.5 * ROW);
		assert!(line.starts_with(&start), "{line}");
	}

	#[test]
	fn the_picture_is_safe_with_any_name() {
		let mut d = diagram(&["<script>&\"", "Order"], &[(1, 0)]);
		d.tables[0].columns[0].name = "a very long name that no table of any reasonable width could show in full".into();
		let picture = svg(&d, &laid_out(&d, Columns::All));
		assert!(!picture.contains("<script"), "{picture}");
		assert!(picture.contains("dbo.&lt;script&gt;&amp;&quot;"));
		assert!(picture.contains("FK_1&lt;0"));
		assert!(picture.contains('…'));
	}
}
