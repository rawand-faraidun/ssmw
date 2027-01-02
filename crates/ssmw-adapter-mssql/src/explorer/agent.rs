//! Agent job results (msdb procedures) into domain types.

use ssmw_application::ports::{Rows, Value};
use ssmw_domain::agent::{Job, JobRun};

/// History rows kept per job.
pub(super) const HISTORY_ROWS: usize = 500;

fn text(rows: &Rows, row: &[Value], name: &str) -> String {
	rows
		.column(name)
		.and_then(|i| row[i].as_str())
		.unwrap_or_default()
		.to_owned()
}

fn int(rows: &Rows, row: &[Value], name: &str) -> i64 {
	rows.column(name).and_then(|i| row[i].as_i64()).unwrap_or(0)
}

fn small(rows: &Rows, row: &[Value], name: &str) -> i32 {
	i32::try_from(int(rows, row, name)).unwrap_or(0)
}

/// Agent's `yyyymmdd` + `hhmmss` integers; `None` for 0 (never / not scheduled).
fn agent_time(date: i64, time: i64) -> Option<String> {
	(date > 0).then(|| {
		format!(
			"{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
			date / 10_000,
			date / 100 % 100,
			date % 100,
			time / 10_000,
			time / 100 % 100,
			time % 100
		)
	})
}

/// Agent's `hhmmss` duration integer in seconds.
const fn agent_duration(hhmmss: i64) -> i64 {
	hhmmss / 10_000 * 3600 + hhmmss / 100 % 100 * 60 + hhmmss % 100
}

const fn status(code: i64) -> &'static str {
	match code {
		1 => "Executing",
		2 => "Waiting for thread",
		3 => "Between retries",
		5 => "Suspended",
		7 => "Performing completion actions",
		_ => "Idle",
	}
}

/// `'2 (name)'` → `(2, "name")`; `'0 (unknown)'` → `None`.
fn step(text: &str) -> Option<(i32, String)> {
	let (id, rest) = text.split_once(' ').unwrap_or((text, ""));
	let id: i32 = id.parse().ok().filter(|n| *n > 0)?;
	let name = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')).unwrap_or(rest);
	Some((id, name.to_owned()))
}

pub(super) fn jobs(sets: &[Rows]) -> Vec<Job> {
	let Some(rows) = sets.first() else { return Vec::new() };
	let durations: Vec<(String, i64)> = sets.get(1).map_or_else(Vec::new, |d| {
		d.rows
			.iter()
			.map(|r| (text(d, r, "job_id").to_ascii_lowercase(), int(d, r, "duration_s")))
			.collect()
	});
	let mut jobs: Vec<Job> = rows
		.rows
		.iter()
		.map(|r| {
			let id = text(rows, r, "job_id").to_ascii_lowercase();
			let enabled = int(rows, r, "enabled") != 0;
			let code = int(rows, r, "current_execution_status");
			let running = matches!(code, 1 | 2 | 3 | 7);
			let last_run = agent_time(int(rows, r, "last_run_date"), int(rows, r, "last_run_time"));
			let last_outcome = last_run.as_ref().map(|_| {
				match int(rows, r, "last_run_outcome") {
					0 => "Failed",
					1 => "Succeeded",
					3 => "Canceled",
					_ => "Unknown",
				}
				.to_owned()
			});
			Job {
				last_duration_s: durations.iter().find(|(j, _)| *j == id).map(|(_, d)| *d),
				id,
				name: text(rows, r, "name"),
				enabled,
				category: text(rows, r, "category"),
				owner: text(rows, r, "owner"),
				description: text(rows, r, "description"),
				running,
				status: status(code).to_owned(),
				current_step: running
					.then(|| step(&text(rows, r, "current_execution_step")))
					.flatten(),
				last_outcome,
				last_run,
				next_run: agent_time(int(rows, r, "next_run_date"), int(rows, r, "next_run_time")).filter(|_| enabled),
			}
		})
		.collect();
	jobs.sort_by(|a, b| a.name.cmp(&b.name));
	jobs
}

pub(super) fn history(sets: &[Rows]) -> Vec<JobRun> {
	sets.first().map_or_else(Vec::new, |rows| {
		rows
			.rows
			.iter()
			.take(HISTORY_ROWS)
			.map(|r| JobRun {
				instance_id: int(rows, r, "instance_id"),
				step_id: small(rows, r, "step_id"),
				step_name: text(rows, r, "step_name"),
				outcome: match int(rows, r, "run_status") {
					0 => "Failed",
					1 => "Succeeded",
					2 => "Retry",
					3 => "Canceled",
					4 => "In progress",
					_ => "Unknown",
				}
				.to_owned(),
				run: agent_time(int(rows, r, "run_date"), int(rows, r, "run_time")).unwrap_or_default(),
				duration_s: agent_duration(int(rows, r, "run_duration")),
				message: text(rows, r, "message"),
				retries: small(rows, r, "retries_attempted"),
				sql_severity: small(rows, r, "sql_severity"),
				sql_message_id: small(rows, r, "sql_message_id"),
			})
			.collect()
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn agent_integers() {
		assert_eq!(agent_time(20_261_108, 74_454).as_deref(), Some("2026-11-08 07:44:54"));
		assert_eq!(agent_time(0, 0), None);
		assert_eq!(agent_duration(13_005), 3600 + 30 * 60 + 5);
		assert_eq!(step("2 (done)"), Some((2, "done".into())));
		assert_eq!(step("0 (unknown)"), None);
		assert_eq!(step("3 (a (b))"), Some((3, "a (b)".into())));
	}
}
