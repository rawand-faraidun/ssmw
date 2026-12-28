//! The table designer: columns, indexes, keys, checks, triggers and permissions of one table, new or not. Nothing
//! happens on the server until Apply, which runs one script in a query window; then the page reads the table again.

use std::collections::BTreeMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::design::{TableDesign, TableForm};
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::objects::{ObjectKind, ObjectRef};
use ssmw_domain::permissions::{Securable, SecurableKind, Subject};
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_scripting::alter::design_script;
use ssmw_ui_kit::{icon, known, tab_keys, use_confirm};

use super::columns::Columns;
use super::parts::{Checks, Indexes, Keys};
use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::explorer::tree::ExplorerReload;
use crate::workspace::use_open_servers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
	Columns,
	Indexes,
	Keys,
	Constraints,
	Triggers,
	Permissions,
}

/// Another table, as far as a foreign key wants to know.
#[derive(Debug, Clone)]
pub(crate) struct Other {
	pub(crate) schema: String,
	pub(crate) name: String,
	pub(crate) columns: Vec<String>,
	/// Of its primary key.
	pub(crate) key: Vec<String>,
}

/// What every part of the page works on.
#[derive(Clone, Copy)]
pub(crate) struct Page {
	pub(crate) design: RwSignal<TableDesign>,
	/// The design with the names nobody typed; they show where a name is missing.
	pub(crate) named: Memo<TableDesign>,
	pub(crate) form: RwSignal<TableForm>,
	pub(crate) can_change: Signal<bool>,
	/// Types that aren't one, as they were typed, and why; by the number of the column.
	pub(crate) wrong: RwSignal<BTreeMap<usize, (String, String)>>,
	/// The columns of tables a foreign key points at, once asked for.
	pub(crate) others: RwSignal<Vec<Other>>,
}

impl Page {
	pub(crate) fn text(self, get: impl Fn(&TableDesign) -> String) -> String {
		self.design.with(get)
	}

	pub(crate) fn is(self, get: impl Fn(&TableDesign) -> bool) -> bool {
		self.design.with(get)
	}
}

/// A line to type in, bound to one thing of the design.
pub(crate) fn field(
	page: Page,
	label: &str,
	hint: impl Fn(&TableDesign) -> String + Send + Sync + 'static,
	get: impl Fn(&TableDesign) -> String + Send + Sync + 'static,
	set: impl Fn(&mut TableDesign, String) + 'static,
) -> impl IntoView {
	view! {
		<label>
			{label.to_owned()}
			<input
				spellcheck="false"
				readonly=move || !page.can_change.get()
				placeholder=move || page.named.with(&hint)
				prop:value=move || page.text(&get)
				on:change=move |ev| page.design.update(|d| set(d, event_target_value(&ev)))
			/>
		</label>
	}
}

/// A box to tick, bound to one thing of the design.
pub(crate) fn tick(
	page: Page,
	label: &str,
	get: impl Fn(&TableDesign) -> bool + Send + Sync + 'static,
	set: impl Fn(&mut TableDesign, bool) + 'static,
) -> impl IntoView {
	view! {
		<label class="check">
			<input
				type="checkbox"
				disabled=move || !page.can_change.get()
				prop:checked=move || page.is(&get)
				on:change=move |ev| page.design.update(|d| set(d, event_target_checked(&ev)))
			/>
			{label.to_owned()}
		</label>
	}
}

/// One of several values, bound to one thing of the design.
pub(crate) fn choice(
	page: Page,
	label: &str,
	values: Vec<(String, String)>,
	get: impl Fn(&TableDesign) -> String + Send + Sync + Copy + 'static,
	set: impl Fn(&mut TableDesign, String) + 'static,
) -> impl IntoView {
	view! {
		<label>
			{label.to_owned()}
			<select
				disabled=move || !page.can_change.get()
				on:change=move |ev| page.design.update(|d| set(d, event_target_value(&ev)))
			>
				{values
					.into_iter()
					.map(|(value, text)| {
						let me = value.clone();
						view! {
							<option value=value prop:selected=move || page.text(get) == me>
								{text}
							</option>
						}
					})
					.collect_view()}
			</select>
		</label>
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(crate) fn TableDesigner(
	doc: u32,
	connection: ConnectionId,
	database: String,
	schema: String,
	/// `None`: a new table.
	name: Option<String>,
) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let operator = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	});
	let server = StoredValue::new(server);
	let database = StoredValue::new(database);
	// Which table: Apply can give it another name.
	let which = StoredValue::new((schema.clone(), name));
	let design = RwSignal::new(TableDesign::new_in(&schema));
	let form = RwSignal::new(TableForm::default());
	let problem = RwSignal::new(None::<String>);
	let loading = RwSignal::new(true);
	// Apply sent its script to a query window, and what it left isn't on the page yet.
	let sent = RwSignal::new(false);
	let failed = RwSignal::new(false);
	let tab = RwSignal::new(Tab::Columns);
	let may_change = Signal::derive(move || {
		operator
			&& form.with(|f| f.can_change)
			&& design.with(|d| {
				d.was
					.as_ref()
					.is_none_or(|t| t.unsupported.is_none() && t.memory.is_none())
			})
	});
	let page = Page {
		design,
		named: Memo::new(move |_| design.with(TableDesign::named)),
		form,
		// What is typed while a script runs would be gone with the table it makes.
		can_change: Signal::derive(move || !sent.get() && may_change.get()),
		wrong: RwSignal::new(BTreeMap::new()),
		others: RwSignal::new(Vec::new()),
	};
	let read = move |schema: String, name: Option<String>| async move {
		let call = ExplorerCall::TableForm {
			connection,
			database: database.get_value(),
			schema,
			name,
		};
		match api.call(call).await {
			Ok(Reply::TableForm(p)) => p.open().map_err(|_| t!("unexpected reply").to_owned()),
			Ok(_) => Err(t!("unexpected reply").to_owned()),
			Err(e) => Err(e.message),
		}
	};
	let show = move |f: TableForm| {
		let (schema, _) = which.get_value();
		let next = match &f.table {
			Some(t) => TableDesign::of(t.clone(), f.references.clone()),
			None => TableDesign::new_in(&schema),
		};
		form.set(f);
		page.wrong.update(BTreeMap::clear);
		design.set(next);
		failed.set(false);
	};
	let load = move || {
		loading.set(true);
		problem.set(None);
		spawn_local(async move {
			let (schema, name) = which.get_value();
			let wanted = name.is_some();
			let got = read(schema, name).await;
			if loading.try_set(false).is_some() {
				return;
			}
			match got {
				Ok(f) if wanted && f.table.is_none() => problem.set(Some(t!("This table isn't there.").to_owned())),
				Ok(f) => show(f),
				Err(e) => problem.set(Some(e)),
			}
		});
	};
	load();
	let changes = Memo::new(move |_| {
		design.with(|d| {
			// A name alone is something to lose too.
			d.changes().max(usize::from(d.was.is_none() && !d.now.name.is_empty()))
		})
	});
	Effect::new(move |_| docs.set_unsaved(doc, changes.get() > 0));

	// The script ended: the page follows what the server has now. When that is the old table, the script failed, and
	// what was typed stays.
	let reload = use_context::<ExplorerReload>();
	let reading = StoredValue::new(false);
	Effect::new(move |_| {
		let Some((c, folder, _)) = reload.and_then(|r| r.0.get()) else {
			return;
		};
		if c != connection || folder != ObjectKind::TablesFolder || !sent.get_untracked() || reading.get_value() {
			return;
		}
		reading.set_value(true);
		let (schema, name) = design.with_untracked(|d| (d.now.schema.clone(), d.now.name.trim().to_owned()));
		let was = design.with_untracked(|d| d.was.clone());
		spawn_local(async move {
			let got = read(schema.clone(), Some(name.clone())).await;
			match got {
				Ok(f) if f.table.is_some() && f.table != was => {
					which.try_set_value((schema.clone(), Some(name.clone())));
					docs.show_table_design(doc, &schema, &name);
					show(f);
				}
				Ok(_) => {
					let _ = failed.try_set(true);
				}
				Err(e) => {
					let _ = problem.try_set(Some(e));
				}
			}
			reading.try_set_value(false);
			let _ = sent.try_set(false);
		});
	});

	let problems = Memo::new(move |_| {
		if changes.get() == 0 && page.wrong.with(BTreeMap::is_empty) {
			return Vec::new();
		}
		let types = page
			.wrong
			.with(|w| w.values().map(|(_, why)| known(why)).collect::<Vec<_>>());
		if !types.is_empty() {
			return types;
		}
		page.named.with(|d| match d.problems() {
			list if !list.is_empty() => list.iter().map(|p| known(p)).collect(),
			_ => design_script(d).err().map(|e| vec![e.to_string()]).unwrap_or_default(),
		})
	});
	let script = move || page.named.with(|d| design_script(d).ok()).filter(|s| !s.is_empty());
	let see = move || {
		if let Some(text) = script() {
			docs.open_query(connection, server.get_value(), Some(database.get_value()), Some(text));
		}
	};
	let apply = move || {
		let Some(text) = script() else { return };
		let (name, warnings) = design.with(|d| {
			let was = d.was.as_ref().map(|t| format!("{}.{}", t.schema, t.name));
			(was, d.warnings())
		});
		let mut question = match name {
			Some(name) => t!("Change the table {0}?", 0 = name),
			None => t!(
				"Create the table {0}?",
				0 = design.with(|d| format!("{}.{}", d.now.schema, d.now.name.trim()))
			),
		};
		for w in &warnings {
			question.push(' ');
			question.push_str(&known(w));
		}
		let run = move || {
			failed.set(false);
			sent.set(true);
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some(database.get_value()),
				text,
				ObjectKind::TablesFolder,
			);
		};
		crate::workspace::confirm_change(
			confirm,
			open,
			connection,
			&question,
			t!("Apply"),
			!warnings.is_empty(),
			run,
		);
	};
	let revert = move || {
		page.wrong.update(BTreeMap::clear);
		design.update(|d| {
			*d = match d.was.take() {
				Some(was) => TableDesign::of(was, std::mem::take(&mut d.references)),
				None => TableDesign::new_in(&d.now.schema),
			}
		});
		failed.set(false);
	};

	let count = move |t: Tab| {
		design.with(|d| {
			let constraints = d
				.now
				.indexes
				.iter()
				.filter(|i| i.primary_key || i.unique_constraint)
				.count();
			match t {
				Tab::Columns => Some(d.now.columns.len()),
				Tab::Indexes => Some(d.now.indexes.len() - constraints),
				Tab::Keys => Some(constraints + d.now.foreign_keys.len()),
				Tab::Constraints => Some(d.now.checks.len() + d.now.columns.iter().filter(|c| c.default.is_some()).count()),
				Tab::Triggers => Some(form.with(|f| f.triggers.len())),
				Tab::Permissions => None,
			}
		})
	};
	let tabs = [
		(Tab::Columns, t!("Columns")),
		(Tab::Indexes, t!("Indexes")),
		(Tab::Keys, t!("Keys")),
		(Tab::Constraints, t!("Constraints")),
		(Tab::Triggers, t!("Triggers")),
		(Tab::Permissions, t!("Permissions")),
	];
	let is_new = move || design.with(|d| d.was.is_none());
	let head = move || {
		view! {
			<div class="design-head">
				{move || {
					is_new()
						.then(|| {
							let schemas = form.with(|f| f.schemas.iter().map(|s| (s.clone(), s.clone())).collect());
							choice(page, t!("Schema"), schemas, |d| d.now.schema.clone(), |d, v| d.now.schema = v)
						})
				}}
				{field(
					page,
					t!("Table name"),
					|_| String::new(),
					|d| d.now.name.clone(),
					|d, v| v.trim().clone_into(&mut d.now.name),
				)}
				{field(
					page,
					t!("Description"),
					|_| t!("None").to_owned(),
					|d| d.now.description.clone().unwrap_or_default(),
					|d, v| d.now.description = Some(v).filter(|v| !v.trim().is_empty()),
				)}
			</div>
		}
	};
	let refused = move || {
		design.with(|d| {
			let t = d.was.as_ref()?;
			let why = match &t.unsupported {
				Some(why) => known(why),
				None if t.memory.is_some() => t!("memory-optimized tables").to_owned(),
				None => return None,
			};
			Some(t!("SSMW can't change {0} here.", 0 = why))
		})
	};
	view! {
		<div class="table-designer" role="form" aria-label=t!("Table designer")>
			<div class="design-tabs" role="tablist" aria-label=t!("Parts of the table") on:keydown=move |ev| tab_keys(&ev)>
				{tabs
					.into_iter()
					.map(|(t, text)| {
						view! {
							<button
								role="tab"
								aria-selected=move || (tab.get() == t).to_string()
								tabindex=move || if tab.get() == t { "0" } else { "-1" }
								disabled=move || t == Tab::Permissions && is_new()
								on:click=move |_| tab.set(t)
							>
								{text}
								{move || count(t).map(|n| view! { <span class="count">{n}</span> })}
							</button>
						}
					})
					.collect_view()}
			</div>
			<div class="design-body">
				{move || {
					if let Some(e) = problem.get() {
						return view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any();
					}
					if loading.get() {
						return view! { <p class="empty">{t!("Loading…")}</p> }.into_any();
					}
					match tab.get() {
						Tab::Columns => {
							view! {
								{head()}
								<Columns page=page />
							}
								.into_any()
						}
						Tab::Indexes => view! { <Indexes page=page /> }.into_any(),
						Tab::Keys => view! { <Keys page=page connection=connection database=database.get_value() /> }.into_any(),
						Tab::Constraints => view! { <Checks page=page /> }.into_any(),
						Tab::Triggers => triggers(page, connection, server.get_value(), database.get_value()).into_any(),
						Tab::Permissions => {
							let (schema, name) = which.get_value();
							let subject = Subject::Securable(
								Securable::object(SecurableKind::Table, &schema, &name.unwrap_or_default()),
							);
							crate::lazy::permissions_document(doc, connection, Some(database.get_value()), subject).into_any()
						}
					}
				}}
			</div>
			{move || {
				let why = refused()
					.or_else(|| (!operator).then(|| t!("Changing a table needs an operator.").to_owned()))
					.or_else(|| {
						(!loading.get() && problem.with(Option::is_none) && !form.with(|f| f.can_change))
							.then(|| t!("This login may not change the table.").to_owned())
					})?;
				Some(view! { <p class="callout design-note">{why}</p> })
			}}
			<Show when=move || (changes.get() != 0 || !page.wrong.with(BTreeMap::is_empty)) && may_change.get()>
				<footer class="unsaved-bar">
					{icon("pencil-line")} <div class="grow" role="status">
						{move || {
							if sent.get() {
								return view! { <p>{t!("Running in a query window…")}</p> }.into_any();
							}
							let list = problems.get();
							if !list.is_empty() {
								return view! {
									<ul class="problems">{list.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul>
								}
									.into_any();
							}
							if failed.get() {
								return view! {
									<p>{t!("The script didn't work, so the table is as it was. Its query window says why.")}</p>
								}
									.into_any();
							}
							let n = changes.get();
							view! {
								<p>
									{if is_new() {
										t!("A new table, not saved yet").to_owned()
									} else {
										tn!(n, "{n} change not saved yet", "{n} changes not saved yet")
									}}
								</p>
							}
								.into_any()
						}}
					</div> <button class="flat" disabled=move || !problems.with(Vec::is_empty) on:click=move |_| see()>
						{icon("file-code")}
						{t!("See the script")}
					</button> <button disabled=move || sent.get() on:click=move |_| revert()>
						{icon("undo-2")}
						{t!("Revert")}
					</button>
					<button
						class="primary"
						disabled=move || sent.get() || !problems.with(Vec::is_empty)
						on:click=move |_| apply()
					>
						{icon("check")}
						{t!("Apply")}
					</button>
				</footer>
			</Show>
		</div>
	}
}

/// The table's triggers; each opens as a script.
fn triggers(page: Page, connection: ConnectionId, server: String, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let at = StoredValue::new((server, database));
	let table = move || {
		page
			.design
			.with_untracked(|d| d.was.as_ref().map(|t| (t.schema.clone(), t.name.clone())))
	};
	let open = move |trigger: String| {
		let Some((schema, name)) = table() else { return };
		let (server, database) = at.get_value();
		spawn_local(async move {
			let node = ObjectRef {
				database: Some(database.clone()),
				schema: Some(schema.clone()),
				name: Some(name),
				child: Some(trigger.clone()),
				..ObjectRef::server().with_kind(ObjectKind::Trigger)
			};
			let stored = match api.call(ExplorerCall::Definition { connection, node }).await {
				Ok(Reply::Definition(d)) => d,
				Ok(_) => None,
				Err(e) => {
					crate::notices::tell(crate::notices::Kind::Bad, &trigger, &e.message);
					return;
				}
			};
			let text = ssmw_scripting::module::script_module(
				ssmw_scripting::module::ScriptAs::Alter,
				ssmw_scripting::module::ModuleKind::Trigger,
				&database,
				&schema,
				&trigger,
				stored.as_ref(),
			)
			.unwrap_or_else(|e| format!("-- {}\n", ssmw_tsql::comment_text(&e.to_string())));
			docs.open_query(connection, server, Some(database), Some(text));
		});
	};
	let new = move || {
		let Some((schema, name)) = table() else { return };
		let (server, database) = at.get_value();
		let part = |n: &str| ssmw_tsql::quote_ident(n).unwrap_or_default();
		let text = format!(
			"CREATE TRIGGER {0}.{1} ON {0}.{2}\nAFTER INSERT, UPDATE, DELETE\nAS\nBEGIN\n\tSET NOCOUNT ON;\n\nEND;\nGO\n",
			part(&schema),
			part(&format!("TR_{name}")),
			part(&name)
		);
		docs.open_query(connection, server, Some(database), Some(text));
	};
	view! {
		<div class="design-list">
			<table class="details-table" aria-label=t!("Triggers")>
				<thead>
					<tr>
						<th scope="col">{t!("Name")}</th>
						<th scope="col">{t!("When")}</th>
						<th scope="col">{t!("State")}</th>
						<th scope="col" />
					</tr>
				</thead>
				<tbody>
					{move || {
						page
							.form
							.with(|f| f.triggers.clone())
							.into_iter()
							.map(|t| {
								let name = t.name.clone();
								view! {
									<tr>
										<td>{icon("zap")} {t.name}</td>
										<td>
											<code>{if t.instead_of { "INSTEAD OF " } else { "AFTER " }} {t.events}</code>
										</td>
										<td>{if t.disabled { t!("Disabled") } else { t!("Enabled") }}</td>
										<td>
											<button class="flat" on:click=move |_| open(name.clone())>
												{icon("file-code")}
												{t!("Open as script")}
											</button>
										</td>
									</tr>
								}
							})
							.collect_view()
					}}
				</tbody>
			</table>
			<Show when=move || page.form.with(|f| f.triggers.is_empty())>
				<p class="empty">{t!("This table has no triggers.")}</p>
			</Show>
			<Show when=move || page.can_change.get() && page.design.with(|d| d.was.is_some())>
				<div class="design-add">
					<button on:click=move |_| new()>{icon("plus")} {t!("New trigger…")}</button>
				</div>
			</Show>
		</div>
	}
}
