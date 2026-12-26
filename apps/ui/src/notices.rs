//! Messages that don't belong to one window: shown in the corner for a moment, then kept behind the bell.

use std::cell::Cell;
use std::time::Duration;

use leptos::prelude::*;
use ssmw_ui_kit::{icon, takes_focus};

/// How long a message stays in the corner; bad news longer.
const SHOWN: Duration = Duration::from_secs(8);
const BAD_SHOWN: Duration = Duration::from_secs(20);
/// Messages kept behind the bell.
const KEPT: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
	Ok,
	Bad,
}

impl Kind {
	const fn look(self) -> (&'static str, &'static str) {
		match self {
			Self::Ok => ("ok", "circle-check"),
			Self::Bad => ("bad", "circle-x"),
		}
	}
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Notice {
	id: u32,
	kind: Kind,
	title: String,
	detail: String,
	/// Clock time, `18:32`.
	at: String,
	in_corner: bool,
	read: bool,
}

/// The list, newest first (provided by the shell).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Notices(RwSignal<Vec<Notice>>);

impl Notices {
	/// The list [`tell`] adds to from now on.
	pub(crate) fn start() -> Self {
		let notices = Self(RwSignal::new(Vec::new()));
		CURRENT.set(Some(notices));
		on_cleanup(|| CURRENT.set(None));
		notices
	}

	fn add(self, kind: Kind, title: String, detail: String) {
		let now = js_sys::Date::new_0();
		let id = self.0.with_untracked(|l| l.first().map_or(1, |n| n.id + 1));
		self.0.update(|l| {
			l.insert(
				0,
				Notice {
					id,
					kind,
					title,
					detail,
					at: format!("{:02}:{:02}", now.get_hours(), now.get_minutes()),
					in_corner: true,
					read: false,
				},
			);
			l.truncate(KEPT);
		});
		set_timeout(move || self.hide(id), if kind == Kind::Bad { BAD_SHOWN } else { SHOWN });
	}

	fn hide(self, id: u32) {
		let _ = self.0.try_update(|l| {
			if let Some(n) = l.iter_mut().find(|n| n.id == id) {
				n.in_corner = false;
			}
		});
	}

	fn unread(self) -> usize {
		self.0.with(|l| l.iter().filter(|n| !n.read).count())
	}

	fn read_all(self) {
		self.0.update(|l| l.iter_mut().for_each(|n| n.read = true));
	}
}

thread_local! {
	/// The list of the shell on screen: what finishes does so in tasks, which have no context.
	static CURRENT: Cell<Option<Notices>> = const { Cell::new(None) };
}

/// Tells the user something in the corner and behind the bell.
pub(crate) fn tell(kind: Kind, title: &str, detail: &str) {
	if let Some(notices) = CURRENT.get() {
		notices.add(kind, title.to_owned(), detail.to_owned());
	}
}

/// The messages in the corner right now.
#[component]
pub(crate) fn Toasts() -> impl IntoView {
	let notices = expect_context::<Notices>();
	view! {
		<div class="toasts" role="status" aria-live="polite">
			<For
				each=move || { notices.0.get().into_iter().filter(|n| n.in_corner).take(3).collect::<Vec<_>>() }
				key=|n| n.id
				let:n
			>
				{
					let (class, name) = n.kind.look();
					let id = n.id;
					view! {
						<div class=format!(
							"toast {class}",
						)>
							{icon(name)} <strong>{n.title}</strong>
							<button class="tab-close" aria-label=t!("Dismiss") on:click=move |_| notices.hide(id)>
								{icon("x")}
							</button> <p>{n.detail}</p>
						</div>
					}
				}
			</For>
		</div>
	}
}

/// The bell and, while open, the messages so far.
#[component]
pub(crate) fn Bell() -> impl IntoView {
	let notices = expect_context::<Notices>();
	let open = RwSignal::new(false);
	let bell = NodeRef::<leptos::html::Button>::new();
	let close = move || {
		open.set(false);
		notices.read_all();
		if let Some(bell) = bell.get_untracked() {
			let _ = bell.focus();
		}
	};
	view! {
		<button
			node_ref=bell
			class="icon-only bell"
			class:unread=move || notices.unread() != 0
			title=t!("Notifications")
			aria-label=move || {
				match notices.unread() {
					0 => t!("Notifications").to_owned(),
					n => t!("Notifications, {n} new", n = n),
				}
			}
			aria-expanded=move || open.get().to_string()
			on:click=move |_| if open.get_untracked() { close() } else { open.set(true) }
		>
			{icon("bell")}
		</button>
		<Show when=move || open.get()>
			<div class="menu-backdrop" on:click=move |_| close() />
			<section
				class="bell-panel"
				aria-label=t!("Notifications")
				tabindex="-1"
				use:takes_focus
				on:keydown=move |ev| {
					if ev.key() == "Escape" {
						ev.stop_propagation();
						close();
					}
				}
			>
				<h2>{t!("Notifications")}</h2>
				{move || {
					let list = notices.0.get();
					if list.is_empty() {
						return view! { <p class="empty">{t!("Backups, restores and long queries say here when they finish.")}</p> }
							.into_any();
					}
					list
						.into_iter()
						.map(|n| {
							let (class, name) = n.kind.look();
							view! {
								<div class=format!("bell-item {class}") class:unread=!n.read>
									{icon(name)}
									<div class="grow">
										<strong>{n.title}</strong>
										<p>{n.detail}</p>
									</div>
									<span class="hint">{n.at}</span>
								</div>
							}
						})
						.collect_view()
						.into_any()
				}}
			</section>
		</Show>
	}
}
