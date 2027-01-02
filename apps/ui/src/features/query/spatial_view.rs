//! Spatial results (SSMS: the *Spatial results* tab): the `geometry` / `geography` values of a result set drawn
//! together, each labelled by another column on hover. Like SSMS, at most 5,000 values are drawn; `geography` uses
//! a plain longitude / latitude projection.

use leptos::prelude::*;
use ssmw_domain::query::Cell;

use crate::features::query::results::{Grid, cell_text};
use crate::features::query::spatial::{self, Part, Shape, is_spatial};

/// Values drawn at most (SSMS's limit too).
const MAX_SHAPES: usize = 5_000;

/// A spatial column: `(result set, column, "Result 2 · geom")`.
type Choice = (usize, usize, String);

fn choices(grids: &[Grid]) -> Vec<Choice> {
	grids
		.iter()
		.enumerate()
		.flat_map(|(g, grid)| {
			let many = grids.len() > 1;
			grid
				.columns
				.iter()
				.enumerate()
				.filter(|(_, c)| is_spatial(&c.type_name))
				.map(move |(c, col)| {
					let name = if col.name.is_empty() {
						t!("(No column name)")
					} else {
						&col.name
					};
					(
						g,
						c,
						if many {
							t!("Result {0} · {name}", 0 = g + 1, name = name)
						} else {
							name.to_owned()
						},
					)
				})
		})
		.collect()
}

/// The shapes of one column with their hover labels, and how many values couldn't be read.
fn shapes(grid: &Grid, column: usize) -> (Vec<(Shape, String)>, usize) {
	let geography = grid.columns[column].type_name.eq_ignore_ascii_case("geography");
	// The label: the first other column that isn't spatial (SSMS lets you pick; the first is usually the name).
	let label = (0..grid.columns.len()).find(|&c| c != column && !is_spatial(&grid.columns[c].type_name));
	let mut unread = 0;
	let mut list = Vec::new();
	for row in 0..grid.loaded.min(MAX_SHAPES) {
		let Cell::Binary(bytes) = grid.cell(row, column) else {
			continue;
		};
		match spatial::parse(bytes, geography) {
			Some(shape) => list.push((shape, label.map(|l| cell_text(grid.cell(row, l))).unwrap_or_default())),
			None => unread += 1,
		}
	}
	(list, unread)
}

/// SVG path data for one value's lines or rings (y flipped by the caller).
fn path(shape: &Shape, part: Part) -> String {
	use std::fmt::Write as _;
	let mut d = String::new();
	for f in shape.figures.iter().filter(|f| f.part == part) {
		for (i, (x, y)) in f.points.iter().enumerate() {
			let _ = write!(d, "{}{x} {y} ", if i == 0 { 'M' } else { 'L' });
		}
		if f.part == Part::Ring {
			d.push_str("Z ");
		}
	}
	d
}

#[component]
pub(crate) fn SpatialView(grids: RwSignal<Vec<Grid>>) -> impl IntoView {
	let list = Memo::new(move |_| grids.with(|g| choices(g)));
	let chosen = RwSignal::new(0_usize);
	let drawn = Memo::new(move |_| {
		let (g, c) = list.with(|l| l.get(chosen.get()).map(|(g, c, _)| (*g, *c)))?;
		grids.with(|grids| grids.get(g).map(|grid| (shapes(grid, c), grid.loaded > MAX_SHAPES)))
	});
	let picture = move || {
		let ((shapes, unread), capped) = drawn.get()?;
		let (x0, y0, x1, y1) = spatial::bounds(shapes.iter().map(|(s, _)| s))?;
		let span = (x1 - x0).max(y1 - y0).max(1e-9);
		let pad = span * 0.05;
		let dot = span / 150.0;
		// y grows down in SVG: draw with -y so north is up.
		let view_box = format!(
			"{} {} {} {}",
			x0 - pad,
			-y1 - pad,
			(x1 - x0) + 2.0 * pad,
			(y1 - y0) + 2.0 * pad
		);
		let items = shapes
			.into_iter()
			.enumerate()
			.map(|(i, (shape, label))| {
				let class = format!("spatial-shape c{}", i % 4);
				let rings = path(&shape, Part::Ring);
				let lines = path(&shape, Part::Line);
				let dots = shape
					.figures
					.iter()
					.filter(|f| f.part == Part::Point)
					.flat_map(|f| f.points.iter().copied())
					.map(|(x, y)| view! { <circle cx=x cy=y r=dot /> })
					.collect_view();
				view! {
					<g class=class>
						<title>{label}</title>
						{(!rings.is_empty())
							.then(|| view! { <path d=rings fill-rule="evenodd" vector-effect="non-scaling-stroke" /> })}
						{(!lines.is_empty())
							.then(|| view! { <path class="line" d=lines fill="none" vector-effect="non-scaling-stroke" /> })}
						{dots}
					</g>
				}
			})
			.collect_view();
		let note = [
			capped.then(|| t!("Showing the first {MAX_SHAPES} values.", MAX_SHAPES = MAX_SHAPES)),
			(unread > 0).then(|| t!("{unread} values couldn't be read.", unread = unread)),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(" ");
		Some(view! {
			<svg
				class="spatial-canvas"
				viewBox=view_box
				preserveAspectRatio="xMidYMid meet"
				role="img"
				aria-label=t!("Spatial results")
			>
				<g transform="scale(1,-1)">{items}</g>
			</svg>
			{(!note.is_empty()).then(|| view! { <p class="grid-note">{note}</p> })}
		})
	};
	view! {
		<div class="spatial">
			<Show when=move || list.with(|l| l.len() > 1)>
				<label class="spatial-column">
					{t!("Column")} " "
					<select on:change=move |ev| {
						if let Ok(i) = event_target_value(&ev).parse() {
							chosen.set(i);
						}
					}>
						{move || {
							list
								.get()
								.into_iter()
								.enumerate()
								.map(|(i, (_, _, name))| {
									view! {
										<option value=i selected=move || chosen.get() == i>
											{name}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</label>
			</Show>
			{move || {
				picture()
					.map_or_else(
						|| view! { <p class="hint">{t!("No spatial values to show.")}</p> }.into_any(),
						IntoAny::into_any,
					)
			}}
		</div>
	}
}
