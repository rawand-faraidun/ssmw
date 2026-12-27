//! Sortable tables: a header row whose columns sort on click, and the ordering itself. Screens keep rendering their
//! own rows (selection, buttons, row classes); they hand their header to [`SortHead`] and pass their rows through
//! [`sort_rows`].

use std::cmp::Ordering;

use leptos::prelude::*;

use crate::tr;

/// Which column a table is ordered by. No sort = the order the server gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
	pub column: usize,
	pub descending: bool,
}

/// What a cell sorts as.
#[derive(Debug, Clone, PartialEq)]
pub enum SortKey {
	Number(f64),
	/// Compared without regard to case.
	Text(String),
	/// Nothing there (`NULL`, not applicable): always after the cells that have a value.
	Missing,
}

impl SortKey {
	pub fn text(value: &str) -> Self {
		if value.is_empty() {
			Self::Missing
		} else {
			Self::Text(value.to_lowercase())
		}
	}

	pub fn optional<N: Into<f64>>(value: Option<N>) -> Self {
		value.map_or(Self::Missing, |n| Self::Number(n.into()))
	}

	/// Numbers too wide for `f64::from` (`i64`, `u64`): exact enough to order rows on a screen.
	#[allow(clippy::cast_precision_loss, reason = "ordering rows, not arithmetic")]
	pub const fn wide(value: i64) -> Self {
		Self::Number(value as f64)
	}

	fn compare(&self, other: &Self, descending: bool) -> Ordering {
		let directed = |o: Ordering| if descending { o.reverse() } else { o };
		match (self, other) {
			(Self::Missing, Self::Missing) => Ordering::Equal,
			(Self::Number(a), Self::Number(b)) => directed(a.total_cmp(b)),
			(Self::Text(a), Self::Text(b)) => directed(a.cmp(b)),
			// Whatever the direction, rows without a value stay at the end. (A column is one kind; if it isn't,
			// numbers come before text.)
			(Self::Missing, _) | (Self::Text(_), Self::Number(_)) => Ordering::Greater,
			(_, Self::Missing) | (Self::Number(_), Self::Text(_)) => Ordering::Less,
		}
	}
}

/// Orders `rows` by `sort`; `key` gives a row's cell in a column. Stable: equal rows keep the server's order.
pub fn sort_rows<T>(rows: &mut [T], sort: Option<Sort>, key: impl Fn(&T, usize) -> SortKey) {
	if let Some(sort) = sort {
		rows.sort_by(|a, b| key(a, sort.column).compare(&key(b, sort.column), sort.descending));
	}
}

/// One header cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadColumn {
	/// English (`n!("…")`); the header shows its translation.
	pub label: &'static str,
	pub sortable: bool,
	/// Numbers start with the largest (what one looks for in a metric); text starts at A.
	pub numeric: bool,
	/// Its label is only read aloud (a column of buttons or bars).
	pub hidden: bool,
}

impl HeadColumn {
	pub const fn text(label: &'static str) -> Self {
		Self {
			label,
			sortable: true,
			numeric: false,
			hidden: false,
		}
	}

	pub const fn number(label: &'static str) -> Self {
		Self {
			label,
			sortable: true,
			numeric: true,
			hidden: false,
		}
	}

	/// A column that can't be sorted (actions, free text).
	pub const fn plain(label: &'static str) -> Self {
		Self {
			label,
			sortable: false,
			numeric: false,
			hidden: false,
		}
	}

	/// A column that can't be sorted and explains itself on the screen.
	pub const fn hidden(label: &'static str) -> Self {
		Self {
			hidden: true,
			..Self::plain(label)
		}
	}
}

/// The next state when a header is clicked: its first direction, the other one, then back to the server's order.
pub fn next_sort(current: Option<Sort>, column: usize, numeric: bool) -> Option<Sort> {
	match current {
		Some(s) if s.column == column && s.descending == numeric => Some(Sort {
			column,
			descending: !numeric,
		}),
		Some(s) if s.column == column => None,
		_ => Some(Sort {
			column,
			descending: numeric,
		}),
	}
}

/// A table's header row (`<tr>` for a `<thead>`): sortable columns are buttons and say how they are sorted.
#[component]
pub fn SortHead(columns: Vec<HeadColumn>, sort: RwSignal<Option<Sort>>) -> impl IntoView {
	let cells = columns
		.into_iter()
		.enumerate()
		.map(|(i, column)| {
			if !column.sortable {
				return view! {
					<th scope="col">
						<span class:visually-hidden=column.hidden>{tr(column.label)}</span>
					</th>
				}
				.into_any();
			}
			let state = move || sort.get().filter(|s| s.column == i);
			view! {
				<th
					scope="col"
					class:numeric=column.numeric
					aria-sort=move || match state() {
						Some(s) if s.descending => "descending",
						Some(_) => "ascending",
						None => "none",
					}
				>
					<button
						class="sort"
						class:sorted-up=move || state().is_some_and(|s| !s.descending)
						class:sorted-down=move || state().is_some_and(|s| s.descending)
						on:click=move |_| sort.update(|s| *s = next_sort(*s, i, column.numeric))
					>
						{tr(column.label)}
					</button>
				</th>
			}
			.into_any()
		})
		.collect_view();
	view! { <tr>{cells}</tr> }
}

#[cfg(test)]
mod tests {
	use super::*;

	fn order(rows: &[(&str, Option<i32>)], sort: Sort) -> Vec<String> {
		let mut rows: Vec<_> = rows.to_vec();
		sort_rows(&mut rows, Some(sort), |r, column| match column {
			0 => SortKey::text(r.0),
			_ => SortKey::optional(r.1),
		});
		rows.into_iter().map(|r| r.0.to_owned()).collect()
	}

	#[test]
	fn rows_sort_by_text_or_number_and_empty_cells_stay_last() {
		let rows = [
			("delta", Some(3)),
			("Alpha", None),
			("charlie", Some(40)),
			("", Some(5)),
		];
		let by = |column, descending| order(&rows, Sort { column, descending });
		// Text: without regard to case; the row without a name is last both ways.
		assert_eq!(by(0, false), ["Alpha", "charlie", "delta", ""]);
		assert_eq!(by(0, true), ["delta", "charlie", "Alpha", ""]);
		// Numbers as numbers (40 > 5), and the row without one is last both ways.
		assert_eq!(by(1, true), ["charlie", "", "delta", "Alpha"]);
		assert_eq!(by(1, false), ["delta", "", "charlie", "Alpha"]);
	}

	#[test]
	fn no_sort_keeps_the_servers_order_and_equal_rows_keep_theirs() {
		let mut rows = vec![("b", 1), ("a", 1), ("c", 0)];
		sort_rows(&mut rows, None, |_, _| SortKey::Missing);
		assert_eq!(rows, [("b", 1), ("a", 1), ("c", 0)]);
		let by_number = Sort {
			column: 1,
			descending: true,
		};
		sort_rows(&mut rows, Some(by_number), |r, _| SortKey::Number(f64::from(r.1)));
		assert_eq!(rows, [("b", 1), ("a", 1), ("c", 0)]);
	}

	#[test]
	fn a_header_click_cycles_first_direction_other_direction_none() {
		let up = Sort {
			column: 2,
			descending: false,
		};
		let down = Sort {
			column: 2,
			descending: true,
		};
		// Text: A first, then Z first, then off.
		assert_eq!(next_sort(None, 2, false), Some(up));
		assert_eq!(next_sort(Some(up), 2, false), Some(down));
		assert_eq!(next_sort(Some(down), 2, false), None);
		// Numbers: largest first, then smallest, then off.
		assert_eq!(next_sort(None, 2, true), Some(down));
		assert_eq!(next_sort(Some(down), 2, true), Some(up));
		assert_eq!(next_sort(Some(up), 2, true), None);
		// Another column starts over.
		assert_eq!(
			next_sort(Some(up), 0, true),
			Some(Sort {
				column: 0,
				descending: true
			})
		);
	}
}
