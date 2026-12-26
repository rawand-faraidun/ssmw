//! A script run a step at a time: the window runs the first part, then a bar asks before each next one. Used by
//! restores ("ask before restoring each backup set"), so the restore can be checked or stopped in between.

use leptos::prelude::*;
use ssmw_ui_kit::icon;

use crate::documents::RunStep;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
	/// The next step waits for an answer.
	Waiting,
	Running,
	/// The step ended with errors, was cancelled, or its result never arrived.
	Unfinished,
	/// The user stopped here, or ran something in the window in between.
	Stopped,
}

/// How far a stepped script got.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stepping {
	steps: StoredValue<Vec<RunStep>>,
	/// The step that runs, or runs next.
	next: RwSignal<usize>,
	state: RwSignal<State>,
	closed: RwSignal<bool>,
}

/// The text of step `at` and the number of lines before it in the whole script.
fn part(steps: &[RunStep], at: usize) -> Option<(String, u32)> {
	let step = steps.get(at)?;
	let before = steps[..at].iter().map(|s| s.text.matches('\n').count()).sum::<usize>();
	Some((step.text.clone(), u32::try_from(before).unwrap_or(0)))
}

impl Stepping {
	pub(crate) fn new(steps: Vec<RunStep>) -> Self {
		Self {
			steps: StoredValue::new(steps),
			next: RwSignal::new(0),
			state: RwSignal::new(State::Waiting),
			closed: RwSignal::new(false),
		}
	}

	/// The window runs its script in steps.
	pub(crate) fn is_on(self) -> bool {
		self.steps.with_value(|s| !s.is_empty())
	}

	/// There are steps left, so the bar shows.
	pub(crate) fn shows(self) -> bool {
		self.is_on() && !self.closed.get() && self.next.get() < self.steps.with_value(Vec::len)
	}

	/// The next step begins: its text and first line.
	pub(crate) fn start(self) -> Option<(String, u32)> {
		let part = self.steps.with_value(|s| part(s, self.next.get_untracked()))?;
		self.state.set(State::Running);
		Some(part)
	}

	/// The window starts a run. One that isn't a step (F5 runs the whole script) holds the steps until the user goes
	/// on with them: they may have just done the next one by hand.
	pub(crate) fn run_starts(self) {
		if self.is_on() && self.state.get_untracked() != State::Running {
			self.state.set(State::Stopped);
		}
	}

	/// A run ended, or its result is lost (`ok`: without errors). Only counts if it was a step.
	pub(crate) fn finished(self, ok: bool) {
		if self.state.try_get_untracked() != Some(State::Running) {
			return;
		}
		if ok {
			self.next.update(|n| *n += 1);
		}
		self.state.set(if ok { State::Waiting } else { State::Unfinished });
	}
}

#[component]
pub(crate) fn StepsBar(stepping: Stepping, ready: Signal<bool>, on_run: Callback<()>) -> impl IntoView {
	let Stepping {
		steps,
		next,
		state,
		closed,
	} = stepping;
	let total = steps.with_value(Vec::len);
	let headline = move || {
		let n = next.get() + 1;
		let title = steps.with_value(|s| s.get(next.get()).map(|s| s.title.clone()).unwrap_or_default());
		match state.get() {
			State::Waiting => t!(
				"Step {n} of {total} is next: {title}",
				n = n,
				total = total,
				title = title
			),
			State::Running => t!(
				"Step {n} of {total} is running: {title}",
				n = n,
				total = total,
				title = title
			),
			State::Unfinished => t!(
				"Step {n} of {total} didn't finish: {title}",
				n = n,
				total = total,
				title = title
			),
			State::Stopped => t!(
				"Stopped before step {n} of {total}: {title}",
				n = n,
				total = total,
				title = title
			),
		}
	};
	let detail = move || match state.get() {
		State::Waiting | State::Running => t!("The database can't be used until the restore is finished."),
		State::Unfinished => t!("The messages say why. Run the step again, or stop here."),
		State::Stopped => {
			t!(
				"The database stays in the restoring state. Go on with the steps, or bring it back as it is now with RESTORE DATABASE … WITH RECOVERY."
			)
		}
	};
	view! {
		<div class="tran-bar" role="group" aria-label=t!("Restore step by step")>
			{icon("list-ordered")}
			<div class="grow" aria-live="polite">
				<strong>{headline}</strong>
				<span class="muted">{detail}</span>
			</div>
			<Show
				when=move || state.get() == State::Stopped
				fallback=move || {
					view! {
						<button disabled=move || state.get() == State::Running on:click=move |_| state.set(State::Stopped)>
							{t!("Stop here")}
						</button>
					}
				}
			>
				<button on:click=move |_| closed.set(true)>{t!("Close")}</button>
			</Show>
			// Not disabled while a step runs: that would take the keyboard focus away each time.
			<button
				class="primary"
				aria-disabled=move || (!ready.get() || state.get() == State::Running).to_string()
				on:click=move |_| {
					if ready.get_untracked() && state.get_untracked() != State::Running {
						on_run.run(());
					}
				}
			>
				{icon("play")}
				{move || if state.get() == State::Unfinished { t!("Run again") } else { t!("Continue") }}
			</button>
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn steps() -> Vec<RunStep> {
		["USE master;\nGO\n", "A;\nGO\n", "B;\nGO\n"]
			.into_iter()
			.map(|text| RunStep {
				title: String::new(),
				text: text.into(),
			})
			.collect()
	}

	#[test]
	fn steps_know_their_first_line() {
		let steps = steps();
		assert_eq!(part(&steps, 0), Some(("USE master;\nGO\n".into(), 0)));
		assert_eq!(part(&steps, 2), Some(("B;\nGO\n".into(), 4)));
		assert_eq!(part(&steps, 3), None);
	}

	#[test]
	fn only_steps_that_finished_count() {
		let owner = Owner::new();
		owner.with(|| {
			let s = Stepping::new(steps());
			let at = || (s.next.get_untracked(), s.state.get_untracked());
			assert!(s.start().is_some());
			s.run_starts();
			s.finished(true);
			assert_eq!(at(), (1, State::Waiting));
			// The user runs something of their own.
			s.run_starts();
			s.finished(true);
			assert_eq!(at(), (1, State::Stopped));
			s.start();
			s.finished(false);
			assert_eq!(at(), (1, State::Unfinished));
			s.start();
			s.finished(true);
			s.start();
			s.finished(true);
			assert_eq!(at().0, 3);
			assert!(s.start().is_none());
		});
	}
}
