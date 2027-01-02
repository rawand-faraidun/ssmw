//! Compare: two databases side by side, on one server or on two that are open. What differs in their structure or in
//! the rows of their tables, and a script that makes the target like the source. The page itself changes nothing.

mod rows;
mod structure;

use leptos::prelude::*;
use leptos::task::spawn_local;

use ssmw_domain::objects::{NodeState, ObjectKind, ObjectRef};
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_ui_kit::{icon, known};

use super::form::{Progress, progress_view, radio};
use super::reader::Stop;
use super::scripts::WINDOW;
use crate::connection::{Api, use_link};
use crate::documents::{Documents, use_documents};
use crate::features::query::export::BYTE_ORDER_MARK;
use crate::features::query::table_export::file_name;
use crate::platform::Saved;
use crate::workspace::{OpenServer, OpenServers, environment_badge, use_open_servers};

/// A database on a server.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
	connection: ConnectionId,
	database: String,
	/// With its server, as a heading.
	label: String,
}

/// The two databases.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Places {
	source: Place,
	target: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
	Structure,
	Rows,
}

/// One side of the form.
#[derive(Debug, Clone, Copy)]
struct Side {
	connection: RwSignal<ConnectionId>,
	/// Empty: none is chosen.
	database: RwSignal<String>,
	databases: RwSignal<Vec<String>>,
}

fn server_label(server: &OpenServer) -> String {
	match environment_badge(server.environment) {
		"" => server.name.clone(),
		badge => format!("{} ({badge})", server.name),
	}
}

impl Side {
	fn new(connection: ConnectionId, database: String) -> Self {
		Self {
			connection: RwSignal::new(connection),
			database: RwSignal::new(database),
			databases: RwSignal::new(Vec::new()),
		}
	}

	/// Reads which databases the server has. One named `like` is chosen when none is.
	fn load(self, api: Api, like: Option<String>) {
		let connection = self.connection.get_untracked();
		spawn_local(async move {
			let node = ObjectRef::server().with_kind(ObjectKind::DatabasesFolder);
			let Ok(Reply::Children(nodes)) = api.call(ExplorerCall::Children { connection, node }).await else {
				return;
			};
			if self.connection.try_get_untracked() != Some(connection) {
				return;
			}
			let mut names: Vec<String> = nodes
				.into_iter()
				.filter(|n| n.reference.kind == ObjectKind::Database)
				.filter(|n| !matches!(n.state, NodeState::Offline | NodeState::Restoring))
				.filter_map(|n| n.reference.database)
				.collect();
			let chosen = self.database.get_untracked();
			if chosen.is_empty() {
				let same = like.and_then(|l| names.iter().find(|n| n.eq_ignore_ascii_case(&l)).cloned());
				if let Some(same) = same {
					self.database.set(same);
				}
			} else if !names.contains(&chosen) {
				names.insert(0, chosen);
			}
			self.databases.set(names);
		});
	}

	fn place(self, open: OpenServers) -> Option<Place> {
		let connection = self.connection.get();
		let database = self.database.get();
		if database.is_empty() {
			return None;
		}
		open.with(|o| {
			let server = o.iter().find(|s| s.connection == connection)?;
			Some(Place {
				connection,
				label: format!("{} · {database}", server_label(server)),
				database,
			})
		})
	}

	fn view(self, api: Api, open: OpenServers, legend: &'static str) -> impl IntoView {
		let servers = move || {
			let list = open.get().into_iter();
			list
				.map(|s| {
					let connection = s.connection;
					view! {
						<option value=connection.to_string() selected=move || self.connection.get() == connection>
							{server_label(&s)}
						</option>
					}
				})
				.collect_view()
		};
		let databases = move || {
			let list = self.databases.get().into_iter();
			list
				.map(|name| {
					let this = name.clone();
					view! {
						<option value=name.clone() selected=move || self.database.with(|d| *d == this)>
							{name.clone()}
						</option>
					}
				})
				.collect_view()
		};
		let to_server = move |ev| {
			let value = event_target_value(&ev);
			let found = open.with_untracked(|o| o.iter().map(|s| s.connection).find(|c| c.to_string() == value));
			let Some(connection) = found else { return };
			let before = self.database.get_untracked();
			self.connection.set(connection);
			self.databases.set(Vec::new());
			self.database.set(String::new());
			self.load(api, Some(before));
		};
		view! {
			<fieldset class="compare-side">
				<legend>{legend}</legend>
				<label>{t!("Server")} <select on:change=to_server>{servers}</select></label>
				<label>
					{t!("Database")} <select on:change=move |ev| self.database.set(event_target_value(&ev))>
						<option value="" selected=move || self.database.with(String::is_empty)>
							{t!("Choose…")}
						</option>
						{databases}
					</select>
				</label>
			</fieldset>
		}
	}
}

/// What the last script leaves out, with the reason, and what it warns of.
#[derive(Debug, Clone, Default)]
struct Notes {
	left_out: Vec<(String, String)>,
	warnings: Vec<(String, String)>,
}

/// What both kinds of comparison share: how far it is, and what came of it.
#[derive(Clone, Copy)]
struct Work {
	api: Api,
	docs: StoredValue<Documents>,
	open: OpenServers,
	stop: StoredValue<Stop>,
	progress: RwSignal<Option<Progress>>,
	said: RwSignal<Option<Result<String, String>>>,
	notes: RwSignal<Notes>,
}

impl Work {
	fn start(self, what: &str) -> Stop {
		let stop = Stop::default();
		self.stop.set_value(stop.clone());
		self.said.set(None);
		self.notes.set(Notes::default());
		self.step(what, 0, 1);
		stop
	}

	fn step(self, what: &str, done: u64, total: u64) {
		let _ = self.progress.try_set(Some(Progress {
			what: what.to_owned(),
			done,
			total,
		}));
	}

	/// `None` for the text: there is nothing to say. `false`: the page is gone.
	fn end(self, said: Option<Result<String, String>>) -> bool {
		if self.progress.try_set(None).is_some() {
			return false;
		}
		self.said.set(said);
		true
	}

	fn is_busy(self) -> bool {
		self.progress.with(Option::is_some)
	}

	/// Opens the script in a query window on the target; a long one becomes a file.
	async fn hand_over(self, target: &Place, script: String) -> Result<String, String> {
		if script.len() <= WINDOW {
			crate::workspace::open_script(
				self.open,
				self.docs.get_value(),
				target.connection,
				Some(target.database.clone()),
				script,
			);
			return Ok(t!("The script is in a query window on the target. Read it before you run it.").to_owned());
		}
		let name = file_name(&format!("{}.Changes", target.database), "sql");
		let parts = js_sys::Array::new();
		parts.push(&wasm_bindgen::JsValue::from_str(&BYTE_ORDER_MARK.to_string()));
		parts.push(&wasm_bindgen::JsValue::from_str(&script));
		match crate::platform::save(&name, &parts).await? {
			Saved::Not => Err(t!("Not saved.").to_owned()),
			_ => Ok(t!("The script is too long for a query window: saved {0}.", 0 = name)),
		}
	}

	/// What the script leaves out and warns of, below the list.
	fn notes_view(self) -> impl IntoView {
		let list = move || {
			let Notes { left_out, warnings } = self.notes.get();
			if left_out.is_empty() && warnings.is_empty() {
				return None;
			}
			let part = |title: &'static str, list: Vec<(String, String)>| {
				let lines = list.into_iter().map(|(name, why)| {
					view! {
						<li>
							<bdi>{name}</bdi>
							": "
							{known(&why)}
						</li>
					}
				});
				let lines = lines.collect_view();
				view! {
					<section class="card" aria-label=title>
						<h3>{title}</h3>
						<ul class="problems">{lines}</ul>
					</section>
				}
			};
			Some((
				(!warnings.is_empty()).then(|| part(t!("Warnings"), warnings)),
				(!left_out.is_empty()).then(|| part(t!("Left out"), left_out)),
			))
		};
		view! { {list} }
	}

	/// The bar at the end of the page with its buttons, or *Cancel* while something runs.
	fn footer(self, buttons: impl Fn() -> AnyView + Send + Sync + 'static) -> impl IntoView {
		let status = move || {
			if let Some(p) = self.progress.get() {
				return Some(progress_view(p));
			}
			Some(match self.said.get()? {
				Ok(text) => view! { <p class="success">{text}</p> }.into_any(),
				Err(e) => view! {
					<p class="auth-error" role="alert">
						{known(&e)}
					</p>
				}
				.into_any(),
			})
		};
		view! {
			<footer class="page-actions">
				<div class="page-status" aria-live="polite">
					{status}
				</div>
				<Show when=move || self.is_busy() fallback=buttons>
					<button on:click=move |_| self.stop.with_value(|s| s.stop(self.api))>{t!("Cancel")}</button>
				</Show>
			</footer>
		}
	}
}

#[component]
pub(crate) fn ComparePage(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let open = use_open_servers();
	let work = Work {
		api,
		docs: StoredValue::new(use_documents()),
		open,
		stop: StoredValue::new(Stop::default()),
		progress: RwSignal::new(None),
		said: RwSignal::new(None),
		notes: RwSignal::new(Notes::default()),
	};
	on_cleanup(move || {
		let _ = work.stop.try_with_value(|s| s.stop(api));
	});
	// Another server is the likelier target, with a database of the same name.
	let other = open.with_untracked(|o| o.iter().map(|s| s.connection).find(|c| *c != connection));
	let source = Side::new(connection, database.clone());
	let target = Side::new(other.unwrap_or(connection), String::new());
	source.load(api, None);
	target.load(api, other.map(|_| database.clone()));
	let what = RwSignal::new(What::Structure);
	let same = Memo::new(move |_| {
		source.connection.get() == target.connection.get() && source.database.with(|a| target.database.with(|b| a == b))
	});
	let places = Memo::new(move |_| {
		if same.get() {
			return None;
		}
		Some(Places {
			source: source.place(open)?,
			target: target.place(open)?,
		})
	});
	let swap = move |_| {
		fn exchange<T: Clone + Send + Sync + 'static>(a: RwSignal<T>, b: RwSignal<T>) {
			let kept = a.get_untracked();
			a.set(b.get_untracked());
			b.set(kept);
		}
		batch(move || {
			exchange(source.connection, target.connection);
			exchange(source.databases, target.databases);
			exchange(source.database, target.database);
		});
	};
	let busy = move || work.is_busy();
	view! {
		<div class="page-form login-page move-page" role="form" aria-label=t!("Compare")>
			<header class="page-head">
				<h2>{t!("Compare · {0}", 0 = database)}</h2>
			</header>
			<fieldset class="card compare-places" disabled=busy>
				<legend>{t!("What to compare")}</legend>
				<div class="compare-sides">
					{source.view(api, open, t!("Source"))}
					<button class="flat" type="button" title=t!("Swap source and target") on:click=swap>
						{icon("repeat")}
						{t!("Swap")}
					</button> {target.view(api, open, t!("Target"))}
				</div>
				<Show when=move || same.get() && !source.database.with(String::is_empty)>
					<p class="warning">{t!("Source and target are the same database.")}</p>
				</Show>
				<p class="hint">
					{t!(
						"The script makes the target like the source. It opens in a query window: nothing changes before you run it."
					)}
				</p>
				{radio(
					t!("What to compare").to_owned(),
					format!("compare-what-{connection}"),
					what,
					[(What::Structure, t!("Structure")), (What::Rows, t!("Rows"))],
				)}
			</fieldset>
			{move || match what.get() {
				What::Structure => view! { <structure::Structure work=work places=places /> }.into_any(),
				What::Rows => view! { <rows::RowsOf work=work places=places /> }.into_any(),
			}}
		</div>
	}
}
