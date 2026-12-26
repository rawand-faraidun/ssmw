//! "Are you sure?" as part of the page instead of the browser's `confirm()`: it says where the action happens (the
//! server, loudly when it is production), names the action on its button, keeps focus inside, and gives it back.

use leptos::html;
use leptos::prelude::*;

/// How much the dialog should make the user stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
	#[default]
	Normal,
	/// Something is lost or interrupted: the action button is red.
	Danger,
}

/// Where the action happens.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Place {
	/// The server's name as the user saved it.
	pub name: String,
	/// A short environment label (`PROD`, `TEST`); empty for none. Color alone must not carry it.
	pub badge: String,
	/// A CSS class coloring the label (`env-production`, …).
	pub class: String,
	/// Production: the place is shown as a warning.
	pub loud: bool,
}

/// What the user is asked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Question {
	/// What is about to happen, as a question: `Kill session 57?`
	pub title: String,
	/// What it means, when that isn't obvious; may be empty.
	pub detail: String,
	/// The confirming button: the action itself (`Kill session`), not "OK".
	pub action: String,
	pub tone: Tone,
	pub place: Option<Place>,
}

impl Question {
	/// A question from one text: its first sentence (up to the first `?`) is the title, the rest the detail.
	pub fn new(text: &str, action: &str) -> Self {
		// The Arabic `؟` is two bytes long: cut after the mark, not one byte on.
		let title = text.split_inclusive(['?', '؟']).next().unwrap_or_default();
		let detail = text[title.len()..].trim();
		Self {
			title: title.trim().to_owned(),
			detail: detail.to_owned(),
			action: action.to_owned(),
			..Self::default()
		}
	}

	#[must_use]
	pub fn danger(mut self) -> Self {
		self.tone = Tone::Danger;
		self
	}

	#[must_use]
	pub fn at(mut self, place: Place) -> Self {
		self.place = Some(place);
		self
	}
}

type Then = Box<dyn FnOnce()>;

/// Handle for asking; provided as context by whoever mounts [`ConfirmHost`].
#[derive(Clone, Copy)]
pub struct Confirm {
	question: RwSignal<Option<Question>>,
	then: StoredValue<Option<Then>, LocalStorage>,
	/// What had focus when the question came up; gets it back afterwards.
	asker: StoredValue<Option<web_sys::HtmlElement>, LocalStorage>,
}

impl std::fmt::Debug for Confirm {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Confirm")
			.field("question", &self.question.get_untracked())
			.finish_non_exhaustive()
	}
}

impl Default for Confirm {
	fn default() -> Self {
		Self::new()
	}
}

impl Confirm {
	pub fn new() -> Self {
		Self {
			question: RwSignal::new(None),
			then: StoredValue::new_local(None),
			asker: StoredValue::new_local(None),
		}
	}

	/// Asks, and runs `then` if the user confirms. Nothing runs on Cancel, Escape or a click outside. A question
	/// asked while another is open replaces it; the first counts as cancelled.
	pub fn ask(self, question: Question, then: impl FnOnce() + 'static) {
		self.asker.set_value(crate::focused());
		self.then.set_value(Some(Box::new(then)));
		self.question.set(Some(question));
	}

	/// The question on screen, if any.
	pub fn pending(self) -> Option<Question> {
		self.question.get()
	}

	fn answer(self, yes: bool) {
		let then = self.then.try_update_value(Option::take).flatten();
		let asker = self.asker.try_update_value(Option::take).flatten();
		self.question.set(None);
		crate::refocus(asker);
		if yes && let Some(then) = then {
			then();
		}
	}
}

/// The handle from context.
pub fn use_confirm() -> Confirm {
	use_context::<Confirm>().expect("a ConfirmHost's handle is provided by the shell")
}

/// Renders the question of `confirm` as a modal alert dialog. Mount once, above everything else.
#[component]
pub fn ConfirmHost(confirm: Confirm) -> impl IntoView {
	let cancel = NodeRef::<html::Button>::new();
	let proceed = NodeRef::<html::Button>::new();
	// The safe choice has focus: Enter or Space on a dialog that popped up under the user's hands cancels.
	Effect::new(move |_| {
		if let Some(button) = cancel.get() {
			let _ = button.focus();
		}
	});
	let keys = move |ev: leptos::ev::KeyboardEvent| match ev.key().as_str() {
		"Escape" => {
			ev.prevent_default();
			ev.stop_propagation();
			confirm.answer(false);
		}
		// Two buttons: Tab moves between them and never leaves the dialog.
		"Tab" => {
			ev.prevent_default();
			ev.stop_propagation();
			let on_cancel = cancel
				.get_untracked()
				.is_some_and(|c| document().active_element().is_some_and(|active| active == **c));
			let next = if on_cancel { proceed } else { cancel };
			if let Some(button) = next.get_untracked() {
				let _ = button.focus();
			}
		}
		_ => ev.stop_propagation(),
	};
	view! {
		<Show when=move || {
			confirm.question.with(Option::is_some)
		}>
			{move || {
				let q = confirm.question.get().unwrap_or_default();
				let danger = q.tone == Tone::Danger;
				let place = q
					.place
					.map(|p| {
						view! {
							<p class=format!("confirm-place {}", p.class) class:confirm-loud=p.loud>
								{(!p.badge.is_empty()).then(|| view! { <span class="env-badge">{p.badge.clone()}</span> })}
								<span class="confirm-server">{p.name}</span>
							</p>
						}
					});
				let detail = (!q.detail.is_empty()).then(|| view! { <p id="confirm-detail">{q.detail.clone()}</p> });
				view! {
					<div class="modal-backdrop confirm-backdrop" on:click=move |_| confirm.answer(false)>
						<div
							class="modal confirm"
							role="alertdialog"
							aria-modal="true"
							aria-labelledby="confirm-title"
							aria-describedby="confirm-detail"
							// A press on its text focuses the dialog, not the page behind it.
							tabindex="-1"
							on:click=|ev| ev.stop_propagation()
							on:keydown=keys
						>
							<h2 id="confirm-title">{danger.then(|| crate::icon("triangle-alert"))} {q.title}</h2>
							{place}
							{detail}
							<div class="modal-actions">
								<button node_ref=cancel on:click=move |_| confirm.answer(false)>
									{t!("Cancel")}
								</button>
								<button
									node_ref=proceed
									class:danger=danger
									class:primary=!danger
									on:click=move |_| confirm.answer(true)
								>
									{q.action}
								</button>
							</div>
						</div>
					</div>
				}
			}}
		</Show>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_question_is_its_first_sentence_and_what_it_means() {
		let q = Question::new(
			"Kill session 57 (sa on WS1)? Its open transactions roll back, which can take as long as they ran.",
			"Kill session",
		);
		assert_eq!(q.title, "Kill session 57 (sa on WS1)?");
		assert_eq!(
			q.detail,
			"Its open transactions roll back, which can take as long as they ran."
		);
		assert_eq!(q.action, "Kill session");
		assert_eq!(q.tone, Tone::Normal);
		assert_eq!(q.clone().danger().tone, Tone::Danger);

		let short = Question::new("Delete your whole query history?", "Delete history");
		assert_eq!(
			(short.title.as_str(), short.detail.as_str()),
			("Delete your whole query history?", "")
		);
		let plain = Question::new("Apply the change", "Apply");
		assert_eq!((plain.title.as_str(), plain.detail.as_str()), ("Apply the change", ""));
	}

	#[test]
	fn a_kurdish_question_is_split_after_its_mark() {
		let q = Question::new("زمان بگۆڕدرێت؟ پەڕەکە سەرلەنوێ دەست پێدەکات.", "گۆڕین");
		assert_eq!(
			(q.title.as_str(), q.detail.as_str()),
			("زمان بگۆڕدرێت؟", "پەڕەکە سەرلەنوێ دەست پێدەکات.")
		);
		let short = Question::new("بیسڕمەوە؟", "سڕینەوە");
		assert_eq!((short.title.as_str(), short.detail.as_str()), ("بیسڕمەوە؟", ""));
	}
}
