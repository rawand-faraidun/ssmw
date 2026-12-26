//! The Job page's pure parts: steps renumbered when one moves or goes (their go-to steps follow), a schedule told as a
//! sentence, and msdb's `yyyymmdd` / `hhmmss` numbers as the browser's date and time fields have them.

use ssmw_domain::metadata::{JobSchedule, JobStep};

/// Puts the steps in this order (`order[i]`: the old id of the step at place `i`), numbers them 1, 2, … and moves
/// every go-to and the start step with them; a go-to whose step is gone quits instead (with success on success, with
/// failure on failure). Returns the new start step.
pub(crate) fn renumber(steps: &mut Vec<JobStep>, order: &[i32], start: i32) -> i32 {
	let old: Vec<JobStep> = std::mem::take(steps);
	let new_id = |old_id: i32| {
		order
			.iter()
			.position(|o| *o == old_id)
			.map(|p| i32::try_from(p).unwrap_or(0) + 1)
	};
	for (i, id) in order.iter().enumerate() {
		let Some(mut step) = old.iter().find(|s| s.id == *id).cloned() else {
			continue;
		};
		step.id = i32::try_from(i).unwrap_or(0) + 1;
		for (action, target, quit) in [
			(&mut step.on_success_action, &mut step.on_success_step, 1),
			(&mut step.on_fail_action, &mut step.on_fail_step, 2),
		] {
			if *action == 4 {
				if let Some(n) = new_id(*target) {
					*target = n;
				} else {
					*action = quit;
					*target = 0;
				}
			}
		}
		steps.push(step);
	}
	// The last step can't go on to a next one.
	if let Some(last) = steps.last_mut() {
		if last.on_success_action == 3 {
			last.on_success_action = 1;
		}
		if last.on_fail_action == 3 {
			last.on_fail_action = 2;
		}
	}
	new_id(start).unwrap_or(1)
}

/// `20261225` → `2026-12-25` (empty for none or "no end").
pub(crate) fn date_field(n: i32) -> String {
	if n <= 0 || n >= 99_991_231 {
		return String::new();
	}
	format!("{:04}-{:02}-{:02}", n / 10_000, n / 100 % 100, n % 100)
}

/// `2026-12-25` → `20261225`; empty: `none`.
pub(crate) fn date_number(text: &str, none: i32) -> i32 {
	let digits: String = text.chars().filter(char::is_ascii_digit).collect();
	if digits.len() == 8 {
		digits.parse().unwrap_or(none)
	} else {
		none
	}
}

/// `93000` → `09:30:00`.
pub(crate) fn time_field(n: i32) -> String {
	format!("{:02}:{:02}:{:02}", n / 10_000, n / 100 % 100, n % 100)
}

/// `09:30` or `09:30:15` → `93000` / `93015` (`None`: not a time).
pub(crate) fn time_number(text: &str) -> Option<i32> {
	let parts: Vec<i32> = text.split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
	let (h, m, s) = match parts.as_slice() {
		[h, m] => (*h, *m, 0),
		[h, m, s] => (*h, *m, *s),
		_ => return None,
	};
	((0..24).contains(&h) && (0..60).contains(&m) && (0..60).contains(&s)).then_some(h * 10_000 + m * 100 + s)
}

const DAYS: [&str; 7] = [
	"Sunday",
	"Monday",
	"Tuesday",
	"Wednesday",
	"Thursday",
	"Friday",
	"Saturday",
];

/// A weekly schedule's days (`freq_interval`'s mask, Sunday 1 … Saturday 64), translated.
pub(crate) fn day_names(mask: i32) -> Vec<String> {
	DAYS
		.iter()
		.enumerate()
		.filter(|(i, _)| mask & (1 << i) != 0)
		.map(|(_, d)| t_day(d))
		.collect()
}

fn t_day(day: &str) -> String {
	match day {
		"Sunday" => t!("Sunday"),
		"Monday" => t!("Monday"),
		"Tuesday" => t!("Tuesday"),
		"Wednesday" => t!("Wednesday"),
		"Thursday" => t!("Thursday"),
		"Friday" => t!("Friday"),
		_ => t!("Saturday"),
	}
	.to_owned()
}

/// A monthly-relative schedule's week (`freq_relative_interval`: 1, 2, 4, 8, 16), and its choices.
pub(crate) const ORDINALS: [i32; 5] = [1, 2, 4, 8, 16];

pub(crate) fn ordinal(n: i32) -> &'static str {
	match n {
		1 => t!("first"),
		2 => t!("second"),
		4 => t!("third"),
		8 => t!("fourth"),
		_ => t!("last"),
	}
}

/// A monthly-relative schedule's day (`freq_interval`: 1 Sunday … 7 Saturday, 8 day, 9 weekday, 10 weekend day).
pub(crate) fn relative_day(n: i32) -> String {
	match n {
		1..=7 => t_day(DAYS[usize::try_from(n - 1).unwrap_or(0)]),
		8 => t!("day").to_owned(),
		9 => t!("weekday").to_owned(),
		_ => t!("weekend day").to_owned(),
	}
}

/// The steps nothing leads to from the start step (SSMS warns about them too): their names.
pub(crate) fn unreachable(steps: &[JobStep], start: i32) -> Vec<String> {
	let mut seen = vec![false; steps.len()];
	let mut next = vec![start];
	while let Some(id) = next.pop() {
		let Some(i) = usize::try_from(id - 1).ok().filter(|i| *i < steps.len()) else {
			continue;
		};
		if std::mem::replace(&mut seen[i], true) {
			continue;
		}
		for (action, target) in [
			(steps[i].on_success_action, steps[i].on_success_step),
			(steps[i].on_fail_action, steps[i].on_fail_step),
		] {
			match action {
				3 => next.push(id + 1),
				4 => next.push(target),
				_ => {}
			}
		}
	}
	steps
		.iter()
		.zip(seen)
		.filter(|(_, seen)| !seen)
		.map(|(s, _)| s.name.clone())
		.collect()
}

/// A schedule as a sentence (SSMS shows one under its fields).
pub(crate) fn describe(s: &JobSchedule) -> String {
	let at = match s.freq_subday_type {
		2 | 4 | 8 => {
			let unit = match s.freq_subday_type {
				2 => t!("seconds"),
				4 => t!("minutes"),
				_ => t!("hours"),
			};
			t!(
				"every {0} {1} between {2} and {3}",
				0 = s.freq_subday_interval,
				1 = unit,
				2 = time_field(s.active_start_time),
				3 = time_field(s.active_end_time)
			)
		}
		_ => t!("at {0}", 0 = time_field(s.active_start_time)),
	};
	let months = s.freq_recurrence_factor.max(1);
	let when = match s.freq_type {
		1 => t!(
			"Once on {0} at {1}",
			0 = date_field(s.active_start_date),
			1 = time_field(s.active_start_time)
		),
		4 if s.freq_interval <= 1 => t!("Every day, {0}", 0 = at),
		4 => t!("Every {0} days, {1}", 0 = s.freq_interval, 1 = at),
		8 if s.freq_recurrence_factor <= 1 => {
			t!(
				"Every week on {0}, {1}",
				0 = day_names(s.freq_interval).join(", "),
				1 = at
			)
		}
		8 => t!(
			"Every {0} weeks on {1}, {2}",
			0 = s.freq_recurrence_factor,
			1 = day_names(s.freq_interval).join(", "),
			2 = at
		),
		16 if months == 1 => t!("Day {0} of every month, {1}", 0 = s.freq_interval, 1 = at),
		16 => t!(
			"Day {0} of every {1} months, {2}",
			0 = s.freq_interval,
			1 = months,
			2 = at
		),
		32 if months == 1 => t!(
			"The {0} {1} of every month, {2}",
			0 = ordinal(s.freq_relative_interval),
			1 = relative_day(s.freq_interval),
			2 = at
		),
		32 => t!(
			"The {0} {1} of every {2} months, {3}",
			0 = ordinal(s.freq_relative_interval),
			1 = relative_day(s.freq_interval),
			2 = months,
			3 = at
		),
		64 => t!("When SQL Server Agent starts").to_owned(),
		128 => t!("When the CPUs become idle").to_owned(),
		_ => t!("Unknown schedule").to_owned(),
	};
	if s.enabled {
		when
	} else {
		t!("{0} (disabled)", 0 = when)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn step(id: i32, success: (i32, i32)) -> JobStep {
		JobStep {
			id,
			name: format!("s{id}"),
			on_success_action: success.0,
			on_success_step: success.1,
			on_fail_action: 2,
			..JobStep::default()
		}
	}

	#[test]
	fn steps_keep_their_go_tos_when_they_move_or_go() {
		let mut steps = vec![step(1, (4, 3)), step(2, (3, 0)), step(3, (1, 0))];
		// Step 3 to the front.
		let start = renumber(&mut steps, &[3, 1, 2], 1);
		assert_eq!(start, 2, "the start step moved with its step");
		assert_eq!(
			steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
			["s3", "s1", "s2"]
		);
		assert_eq!((steps[1].on_success_action, steps[1].on_success_step), (4, 1));
		assert_eq!(steps[2].on_success_action, 1, "the last step quits");
		// The go-to target is removed: it quits with success.
		let start = renumber(&mut steps, &[2, 3], start);
		assert_eq!(start, 1);
		assert_eq!((steps[0].on_success_action, steps[0].on_success_step), (1, 0));
	}

	#[test]
	fn steps_nothing_leads_to_are_named() {
		let steps = vec![step(1, (4, 3)), step(2, (1, 0)), step(3, (1, 0))];
		assert_eq!(unreachable(&steps, 1), ["s2"]);
		assert_eq!(unreachable(&steps, 2), ["s1", "s3"]);
		let chained = vec![step(1, (3, 0)), step(2, (3, 0)), step(3, (1, 0))];
		assert_eq!(unreachable(&chained, 1), Vec::<String>::new());
	}

	#[test]
	fn dates_and_times_go_both_ways() {
		assert_eq!(date_field(20_261_225), "2026-12-25");
		assert_eq!(date_field(99_991_231), "");
		assert_eq!(date_number("2026-12-25", 0), 20_261_225);
		assert_eq!(date_number("", 99_991_231), 99_991_231);
		assert_eq!(time_field(93_000), "09:30:00");
		assert_eq!(time_number("09:30"), Some(93_000));
		assert_eq!(time_number("25:00"), None);
	}
}
