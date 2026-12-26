//! Client statistics (SSMS: Query → Include Client Statistics, Shift+Alt+S): what each run of the window cost, for
//! the last ten runs side by side with their average. SSMW measures what it sees — result sets, rows, server time,
//! time to the first row in the browser — not TDS packets, which only the server side of SSMW handles.

use leptos::prelude::*;
use ssmw_ui_kit::tr;

/// Runs kept (SSMS keeps ten trials too).
pub(crate) const MAX_TRIALS: usize = 10;

/// One run's numbers.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Trial {
	/// Local time the run ended, `hh:mm:ss`.
	pub(crate) at: String,
	/// Batches sent (a `GO n` batch counts n times).
	pub(crate) roundtrips: u64,
	pub(crate) result_sets: u64,
	pub(crate) rows_returned: u64,
	pub(crate) rows_affected: u64,
	pub(crate) errors: u64,
	/// From sending the script to the first row in the browser.
	pub(crate) first_row_ms: Option<f64>,
	/// Execution time measured by SSMW's server.
	pub(crate) server_ms: f64,
	/// From sending the script to the last reply in the browser.
	pub(crate) total_ms: f64,
}

impl Trial {
	/// Counts one event of the run; `ms` is the time since the script was sent.
	pub(crate) fn see(&mut self, event: &ssmw_domain::query::QueryEvent, ms: f64) {
		use ssmw_domain::query::QueryEvent as E;
		match event {
			E::BatchStarted { .. } => self.roundtrips += 1,
			E::ResultSet { .. } => self.result_sets += 1,
			E::Rows(_) if self.first_row_ms.is_none() => self.first_row_ms = Some(ms),
			E::ResultEnd { rows, .. } => self.rows_returned += rows,
			E::RowsAffected(n) => self.rows_affected += n,
			_ => {}
		}
	}
}

type Stat = (&'static str, fn(&Trial) -> Option<f64>);

#[allow(clippy::cast_precision_loss, reason = "counts far below 2^52")]
const PROFILE: &[Stat] = &[
	(n!("Batches sent (server roundtrips)"), |t| Some(t.roundtrips as f64)),
	(n!("Result sets"), |t| Some(t.result_sets as f64)),
	(n!("Rows returned"), |t| Some(t.rows_returned as f64)),
	(n!("Rows affected (INSERT, UPDATE, DELETE)"), |t| {
		Some(t.rows_affected as f64)
	}),
	(n!("Statements with errors"), |t| Some(t.errors as f64)),
];

const TIME: &[Stat] = &[
	(n!("Time to the first row (ms)"), |t| t.first_row_ms),
	(n!("Execution time on the server (ms)"), |t| Some(t.server_ms)),
	(n!("Total time in the browser (ms)"), |t| Some(t.total_ms)),
	(n!("Network and drawing (ms)"), |t| {
		Some((t.total_ms - t.server_ms).max(0.0))
	}),
];

/// The mean of the values that are there.
pub(crate) fn average(values: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
	let (sum, n) = values
		.into_iter()
		.flatten()
		.fold((0.0, 0_u32), |(s, n), v| (s + v, n + 1));
	(n > 0).then(|| sum / f64::from(n))
}

fn number(v: Option<f64>) -> String {
	match v {
		None => "–".to_owned(),
		Some(v) if (v - v.round()).abs() < 0.05 => format!("{v:.0}"),
		Some(v) => format!("{v:.1}"),
	}
}

/// ▲ / ▼ against the run before (SSMS's arrows), nothing when equal or unknown.
fn trend(now: Option<f64>, before: Option<f64>) -> &'static str {
	match (now, before) {
		(Some(a), Some(b)) if a > b + 0.05 => " ▲",
		(Some(a), Some(b)) if a + 0.05 < b => " ▼",
		_ => "",
	}
}

fn section(title: &'static str, stats: &'static [Stat], trials: &[Trial]) -> impl IntoView + use<> {
	let rows = stats
		.iter()
		.map(|&(label, get)| {
			// Newest first, like SSMS.
			let cells = trials
				.iter()
				.enumerate()
				.rev()
				.map(|(i, t)| {
					let before = i.checked_sub(1).and_then(|p| get(&trials[p]));
					view! { <td class="num">{format!("{}{}", number(get(t)), trend(get(t), before))}</td> }
				})
				.collect_view();
			let avg = number(average(trials.iter().map(get)));
			view! {
				<tr>
					<th scope="row">{tr(label)}</th>
					{cells}
					<td class="num avg">{avg}</td>
				</tr>
			}
		})
		.collect_view();
	view! {
		<tr class="section">
			<th scope="rowgroup" colspan=trials.len() + 2>
				{title}
			</th>
		</tr>
		{rows}
	}
}

#[component]
pub(crate) fn ClientStats(trials: RwSignal<Vec<Trial>>) -> impl IntoView {
	view! {
		<div class="client-stats">
			<div class="client-stats-bar">
				<span class="hint">{t!("The last runs of this window, newest first.")}</span>
				<button on:click=move |_| trials.set(Vec::new())>{t!("Reset")}</button>
			</div>
			{move || {
				trials
					.with(|list| {
						let heads = list
							.iter()
							.enumerate()
							.rev()
							.map(|(i, t)| view! { <th scope="col">{t!("Trial {0} ({1})", 0 = i + 1, 1 = t.at)}</th> })
							.collect_view();
						view! {
							<table class="client-stats-table">
								<thead>
									<tr>
										<th scope="col">{t!("Statistic")}</th>
										{heads}
										<th scope="col">{t!("Average")}</th>
									</tr>
								</thead>
								<tbody>{section(t!("Query profile"), PROFILE, list)} {section(t!("Time"), TIME, list)}</tbody>
							</table>
						}
					})
			}}
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn averages_skip_missing_values_and_numbers_stay_short() {
		assert_eq!(average([Some(2.0), None, Some(4.0)]), Some(3.0));
		assert_eq!(average([None]), None);
		assert_eq!(number(Some(3.0)), "3");
		assert_eq!(number(Some(2.25)), "2.2");
		assert_eq!(number(None), "–");
		assert_eq!(trend(Some(5.0), Some(3.0)), " ▲");
		assert_eq!(trend(Some(3.0), None), "");
	}
}
