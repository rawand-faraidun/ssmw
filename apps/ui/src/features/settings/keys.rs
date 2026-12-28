//! Settings › Keyboard: the user's own queries, keys for every command, and the keys SSMW has.

use leptos::prelude::*;
use ssmw_domain::settings::{Commands, OwnQuery};
use ssmw_ui_kit::{Question, icon, key_label, tr, use_confirm};

use crate::features::shell::command_palette::ShellActions;
use crate::features::shell::menubar::{Command, commands};
use crate::own_keys::{Catching, OWN, Why, pressed, refused};
use crate::platform::{every_key, menu_of_the_system};
use crate::settings::use_settings;

/// Shown in an empty query.
const EXAMPLE: &str = "EXEC sp_helptext";

/// The keys a browser keeps for itself.
const APP_KEYS: [(&str, &str); 5] = [
	(n!("Find object, without a query window in front"), "Ctrl T"),
	(n!("Next or previous window"), "Ctrl Tab, Ctrl Shift Tab"),
	(n!("Close the window in front"), "Ctrl F4"),
	(n!("Run sp_who"), "Ctrl 1"),
	(n!("Run sp_lock"), "Ctrl 2"),
];

/// The keys, by place. The browser keeps a few of SSMS's for itself; those have a stand-in.
const KEYS: [(&str, &[(&str, &str)]); 3] = [
	(
		n!("Everywhere"),
		&[
			(n!("Search everything"), n!("F1 or Ctrl Shift P")),
			(n!("New query"), "Ctrl Alt N"),
			(n!("Find object"), "Ctrl Alt F"),
			(n!("Object Explorer"), "F8"),
			(n!("Properties"), "F4"),
			(n!("Object Explorer Details"), "F7"),
			(n!("Refresh"), "F5"),
			(n!("Menus"), n!("F10, or Alt and F, E, V, Q, T, W or H")),
			(n!("Zoom in, out, normal size"), "Ctrl Alt +, Ctrl Alt -, Ctrl Alt 0"),
			(n!("Servers, then each open server"), "Alt 1 … Alt 9"),
			(n!("Next or previous server"), "Ctrl Alt Page Down / Up"),
		],
	),
	(
		n!("Query window"),
		&[
			(n!("Execute"), n!("F5, Ctrl E or Ctrl Enter")),
			(n!("Stop"), "Alt Break"),
			(n!("Parse"), "Ctrl F5"),
			(n!("Estimated plan"), "Ctrl L"),
			(n!("Include actual plan"), "Ctrl M"),
			(n!("Include client statistics"), "Shift Alt S"),
			(n!("Results to grid, text, file"), "Ctrl D, Ctrl Alt T, Ctrl Shift F"),
			(n!("Show or hide results"), "Ctrl R"),
			(n!("Save as a file, open a file"), "Ctrl S, Ctrl O"),
			(n!("Refresh completion"), "Ctrl Shift R"),
			(n!("Change connection"), "Ctrl Alt C"),
			(n!("Fill in template values"), "Ctrl Shift M"),
			(n!("sp_help on the selected name"), "Alt F1"),
		],
	),
	(
		n!("Editor"),
		&[
			(n!("List members"), n!("Ctrl J or Ctrl Space")),
			(n!("Comment, uncomment"), "Ctrl K Ctrl C, Ctrl K Ctrl U"),
			(n!("Upper case, lower case"), "Ctrl Shift U, Ctrl Shift L"),
			(n!("Toggle bookmark, next bookmark"), "Ctrl K Ctrl K, F2"),
			(n!("Go to line"), "Ctrl G"),
			(n!("Next mistake"), "Ctrl Shift F12"),
			(n!("Find and replace"), "Ctrl F"),
		],
	),
];

/// The keys of one command: shown, given and taken away.
#[component]
fn KeysOf(
	id: &'static str,
	#[prop(into)] name: String,
	usual: String,
	all: StoredValue<Vec<Command>>,
) -> impl IntoView {
	let own = use_settings().commands;
	let catching = expect_context::<Catching>().now;
	let confirm = use_confirm();
	let waiting = RwSignal::new(false);
	let why_not = RwSignal::new(None::<Why>);
	let stop = move || {
		if waiting.get_untracked() {
			waiting.set(false);
			catching.set(false);
		}
	};
	on_cleanup(move || catching.set(false));
	let mine = move || own.with(|c| c.keys_of(id).map(str::to_owned));
	let label = StoredValue::new(name);
	// The command that has these keys now, by its text.
	let taken_by = move |keys: &str| {
		let by_user = own.with_untracked(|c| c.of_keys(keys).filter(|c| *c != id).map(str::to_owned));
		let text = |id: &str| all.with_value(|all| all.iter().find(|c| c.id == id).map(|c| c.label.clone()));
		match by_user {
			Some(command) => Some(match OWN.iter().position(|own| *own == command) {
				Some(at) => own
					.with_untracked(|c| c.queries.get(at).map(|q| q.label(at)))
					.unwrap_or_default(),
				None => text(&command).unwrap_or(command),
			}),
			None => all.with_value(|all| {
				all
					.iter()
					.find(|c| c.id != id && c.keys == keys && own.with_untracked(|own| own.keys_of(c.id).is_none()))
					.map(|c| c.label.clone())
			}),
		}
	};
	let on_key = move |ev: leptos::ev::KeyboardEvent| {
		if !waiting.get_untracked() {
			return;
		}
		if matches!(ev.key().as_str(), "Tab") {
			stop();
			return;
		}
		ev.prevent_default();
		ev.stop_propagation();
		if ev.key() == "Escape" {
			stop();
			return;
		}
		let Some(keys) = pressed(&ev) else {
			return;
		};
		if let Some(why) = refused(&keys, every_key()) {
			why_not.set(Some(why));
			return;
		}
		stop();
		let give = {
			let keys = keys.clone();
			move || own.update(|c| c.set_keys(id, Some(&keys)))
		};
		match taken_by(&keys) {
			Some(other) => confirm.ask(
				Question::new(
					&t!(
						"{keys} is {other} now. Use it for {name}?",
						keys = key_label(&keys),
						other = other,
						name = label.get_value()
					),
					t!("Use it"),
				),
				give,
			),
			None => give(),
		}
	};
	let usual = StoredValue::new(usual);
	view! {
		<span class="keys-of">
			{move || {
				why_not
					.get()
					.map(|why| {
						let text = match why {
							Why::Browser => t!("The browser keeps these keys for itself."),
							Why::Typing => t!("Take a function key, or keys with Ctrl or Alt."),
							Why::Editing => t!("These keys are needed for writing and copying."),
							Why::Begins => t!("Other keys begin with these."),
							Why::StandIn => t!("Here these keys do the same as the ones without Alt."),
						};
						view! {
							<span class="warning" role="alert">
								{text}
							</span>
						}
					})
			}}
			{move || {
				let free = |keys: &String| own.with(|c| c.of_keys(keys).is_none());
				let keys = mine().unwrap_or_else(|| usual.with_value(|u| if free(u) { u.clone() } else { String::new() }));
				(!waiting.get() && !keys.is_empty()).then(|| view! { <kbd class:own=mine().is_some()>{key_label(&keys)}</kbd> })
			}} <Show when=move || mine().is_some() && !waiting.get()>
				<button
					class="flat"
					title=move || {
						usual
							.with_value(|u| {
								if u.is_empty() { t!("Without keys").to_owned() } else { t!("Back to {0}", 0 = key_label(u)) }
							})
					}
					aria-label=move || t!("Back to the usual keys: {0}", 0 = label.get_value())
					on:click=move |_| own.update(|c| c.set_keys(id, None))
				>
					{icon("undo-2")}
				</button>
			</Show>
			<button
				class="flat"
				class:catching=move || waiting.get()
				aria-label=move || (!waiting.get()).then(|| t!("Change the keys for {0}", 0 = label.get_value()))
				on:click=move |ev| {
					if waiting.get_untracked() {
						stop();
						return;
					}
					let _ = event_target::<web_sys::HtmlElement>(&ev).focus();
					why_not.set(None);
					waiting.set(true);
					catching.set(true);
				}
				on:keydown=on_key
				on:blur=move |_| stop()
			>
				{move || if waiting.get() { t!("Press the keys…") } else { t!("Change") }}
			</button>
		</span>
	}
}

/// The user's own queries: a name, a text, keys, and whether they are in the toolbar.
#[component]
fn OwnQueries(all: StoredValue<Vec<Command>>) -> impl IntoView {
	let own = use_settings().commands;
	let count = Memo::new(move |_| own.with(|c| c.queries.len()));
	let set = move |at: usize, change: &dyn Fn(&mut OwnQuery)| {
		own.update(|c| {
			if let Some(query) = c.queries.get_mut(at) {
				change(query);
			}
		});
	};
	// The keys of those behind it go with them.
	let remove = move |at: usize| {
		own.update(|c| {
			if at < c.queries.len() {
				c.queries.remove(at);
				c.set_keys(OWN[at], None);
				for (from, to) in OWN.iter().skip(at + 1).zip(OWN.iter().skip(at)) {
					for keys in &mut c.keys {
						if keys.command == *from {
							(*to).clone_into(&mut keys.command);
						}
					}
				}
			}
		});
	};
	let line = move |at: usize| {
		let query = own.with_untracked(|c| c.queries.get(at).cloned()).unwrap_or_default();
		let name = query.label(at);
		view! {
			<div class="own-query" role="group" aria-label=t!("Query {0}", 0 = at + 1)>
				<input
					type="text"
					aria-label=t!("Name")
					placeholder=t!("Name")
					maxlength=Commands::NAME_CHARS
					value=query.name
					on:change=move |ev| set(at, &|q| q.name = event_target_value(&ev))
				/>
				<textarea
					class="mono"
					rows="2"
					spellcheck="false"
					aria-label=t!("Statement")
					placeholder=EXAMPLE
					maxlength=Commands::TEXT_CHARS
					prop:value=query.text
					on:change=move |ev| set(at, &|q| q.text = event_target_value(&ev))
				/>
				<div class="own-query-foot">
					<label class="inline">
						<input
							type="checkbox"
							prop:checked=move || own.with(|c| c.queries.get(at).is_some_and(|q| q.in_toolbar))
							on:change=move |ev| set(at, &|q| q.in_toolbar = event_target_checked(&ev))
						/>
						{t!("In the toolbar")}
					</label>
					<KeysOf id=OWN[at] name=name usual=String::new() all=all />
					<button class="flat" aria-label=t!("Delete query {0}", 0 = at + 1) on:click=move |_| remove(at)>
						{icon("trash-2")}
					</button>
				</div>
			</div>
		}
	};
	view! {
		<h2>{t!("Your own queries")}</h2>
		<p class="hint">
			{t!(
				"Run with keys, from Query › Own queries or from the toolbar. What is selected in the script goes behind the statement, or in the place of {selection}."
			)}
		</p>
		{move || (0..count.get()).map(line).collect_view()}
		<button
			disabled=move || { count.get() >= Commands::MOST_QUERIES }
			on:click=move |_| own.update(|c| c.queries.push(OwnQuery::default()))
		>
			{icon("plus")}
			{t!("Add a query")}
		</button>
	}
}

/// Every command with its keys.
#[component]
fn CommandKeys(menus: Vec<(&'static str, Vec<Command>)>, all: StoredValue<Vec<Command>>) -> impl IntoView {
	let search = RwSignal::new(String::new());
	let own = use_settings().commands;
	view! {
		<h2>{t!("Keys for commands")}</h2>
		<p class="hint">{t!("The usual keys go on working, unless another command gets them.")}</p>
		<div class="keys-search">
			<input type="search" aria-label=t!("Find a command") placeholder=t!("Find a command") bind:value=search />
			<button disabled=move || own.with(|c| c.keys.is_empty()) on:click=move |_| own.update(|c| c.keys.clear())>
				{icon("rotate-ccw")}
				{t!("All back to the usual")}
			</button>
		</div>
		<table class="details-table keys commands">
			{menus
				.into_iter()
				.map(|(menu, commands)| {
					let lines = commands
						.into_iter()
						.filter(|c| !OWN.contains(&c.id))
						.map(|c| {
							let text = format!("{} {}", tr(menu), c.label).to_lowercase();
							let shown = move || {
								search.with(|s| s.to_lowercase().split_whitespace().all(|word| text.contains(word)))
							};
							view! {
								<tr hidden=move || !shown()>
									<td>
										<span class="muted">{tr(menu)} " › "</span>
										{c.label.clone()}
									</td>
									<td>
										<KeysOf id=c.id name=c.label usual=c.keys all=all />
									</td>
								</tr>
							}
						})
						.collect_view();
					view! { <tbody>{lines}</tbody> }
				})
				.collect_view()}
		</table>
	}
}

#[component]
pub(crate) fn KeysPage(actions: ShellActions) -> impl IntoView {
	let menus = commands(actions);
	let all = StoredValue::new(menus.iter().flat_map(|(_, c)| c.iter().cloned()).collect::<Vec<_>>());
	view! {
		<div class="keys-page">
			<OwnQueries all=all />
			<CommandKeys menus=menus all=all />
			{keyboard()}
		</div>
	}
}

fn keyboard() -> impl IntoView {
	KEYS
		.into_iter()
		.map(|(place, keys)| {
			view! {
				<h2>{tr(place)}</h2>
				<table class="details-table keys">
					<tbody>
						{keys
							.iter()
							.chain(if place == "Everywhere" && every_key() { &APP_KEYS[..] } else { &[] })
							.filter(|(what, _)| *what != "Menus" || !menu_of_the_system())
							.map(|(what, key)| {
								view! {
									<tr>
										<td>{tr(what)}</td>
										<td>
											<kbd>{key_label(tr(key))}</kbd>
										</td>
									</tr>
								}
							})
							.collect_view()}
					</tbody>
				</table>
			}
		})
		.collect_view()
}
