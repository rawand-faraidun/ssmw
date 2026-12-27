//! Move to another schema: what a schema holds (tables, views, modules, sequences, types, …), ticked and moved to
//! another one with `ALTER SCHEMA … TRANSFER`, all or none. A move drops the permissions on what moves and leaves the
//! text of modules as it was, so the page says how many of each there are.

use std::collections::HashSet;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::objects::ObjectKind;
use ssmw_domain::schemas::{Movable, MovableClass, SchemaContents, SchemaMove};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::schema::move_script;
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, known, sort_rows, tr, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

const COLUMNS: [HeadColumn; 5] = [
	HeadColumn::hidden(n!("Move")),
	HeadColumn::text(n!("Name")),
	HeadColumn::text(n!("Kind")),
	HeadColumn::number(n!("Permissions")),
	HeadColumn::number(n!("Used by")),
];

/// Rows shown at once: the filter finds the rest.
const SHOWN: usize = 500;

type Item = (MovableClass, String);

fn kind_label(kind: &str) -> &'static str {
	tr(match kind.trim() {
		"U" => n!("Table"),
		"V" => n!("View"),
		"P" | "PC" | "X" => n!("Procedure"),
		"FN" | "IF" | "TF" | "FS" | "FT" | "AF" => n!("Function"),
		"SN" => n!("Synonym"),
		"SO" => n!("Sequence"),
		"SQ" => n!("Queue"),
		"D" => n!("Default"),
		"TT" => n!("Table type"),
		"T" => n!("Type"),
		"XS" => n!("XML schema collection"),
		_ => n!("Object"),
	})
}

/// The tree's folder that lists things of this kind.
fn folder(kind: &str) -> Option<ObjectKind> {
	Some(match kind.trim() {
		"U" => ObjectKind::TablesFolder,
		"V" => ObjectKind::ViewsFolder,
		"P" | "PC" => ObjectKind::StoredProceduresFolder,
		"FN" | "FS" => ObjectKind::ScalarFunctionsFolder,
		"IF" | "TF" | "FT" => ObjectKind::TableValuedFunctionsFolder,
		"AF" => ObjectKind::AggregateFunctionsFolder,
		"SN" => ObjectKind::SynonymsFolder,
		"SO" => ObjectKind::SequencesFolder,
		"SQ" => ObjectKind::QueuesFolder,
		"TT" => ObjectKind::UserDefinedTableTypesFolder,
		"T" => ObjectKind::UserDefinedDataTypesFolder,
		_ => return None,
	})
}

fn sort_key(m: &Movable, column: usize) -> SortKey {
	match column {
		1 => SortKey::text(&m.name),
		2 => SortKey::text(kind_label(&m.kind)),
		3 => SortKey::Number(f64::from(m.grants)),
		_ => SortKey::Number(f64::from(m.used_by)),
	}
}

fn key(m: &Movable) -> Item {
	(m.class, m.name.clone())
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(crate) fn MoveObjectsView(
	doc: u32,
	connection: ConnectionId,
	database: String,
	schema: String,
	/// Ticked when the page opens (the object it was opened from).
	object: Option<String>,
) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let database = StoredValue::new(database);
	let schema = StoredValue::new(schema);
	let object = StoredValue::new(object);
	let form = RwSignal::new(None::<Result<SchemaContents, String>>);
	let ticked = RwSignal::new(HashSet::<Item>::new());
	let target = RwSignal::new(String::new());
	let filter = RwSignal::new(String::new());
	let sort = RwSignal::new(None::<Sort>);
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let status_line = NodeRef::<leptos::html::Div>::new();

	let load = move || {
		spawn_local(async move {
			let call = SecurityCall::SchemaContents {
				connection,
				database: database.get_value(),
				schema: schema.get_value(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::SchemaContents(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(c)) => Ok(c),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(now) = &loaded {
				let first = object.try_update_value(Option::take).flatten();
				let _ = ticked.try_update(|t| {
					t.retain(|item| now.items.iter().any(|m| key(m) == *item));
					if let Some(name) = first {
						// A type may have an object's name: the page is opened from objects first.
						t.extend(now.items.iter().filter(|m| m.name == name && !m.bound).take(1).map(key));
						if let Some(bound) = now.items.iter().find(|m| m.name == name && m.bound) {
							let _ = filter.try_set(bound.name.clone());
						}
					}
				});
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();

	let contents = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).cloned());
	let change = move || SchemaMove {
		database: database.get_value(),
		from: schema.get_value(),
		to: target.get(),
		items: ticked.with(|t| {
			let mut items: Vec<Item> = t.iter().cloned().collect();
			items.sort();
			items
		}),
	};
	let problems = move || -> Vec<String> {
		let Some(now) = contents() else { return Vec::new() };
		change().problems(&now).iter().map(|p| known(p)).collect()
	};
	let script = move || contents().and_then(|now| move_script(&change(), &now).ok());
	let blocked = move || !can_change || busy.get() || contents().is_none() || !problems().is_empty();
	let matching = Memo::new(move |_| {
		let needle = filter.with(|f| f.trim().to_lowercase());
		let mut list = contents().map_or_else(Vec::new, |c| c.items);
		list.retain(|m| needle.is_empty() || m.name.to_lowercase().contains(&needle));
		sort_rows(&mut list, sort.get(), sort_key);
		list
	});
	let chosen = move || -> Vec<Movable> {
		let mut items = contents().map_or_else(Vec::new, |c| c.items);
		ticked.with(|t| items.retain(|m| t.contains(&key(m))));
		items
	};
	let all_ticked = move || {
		matching.with(|m| {
			let mut free = m.iter().filter(|m| !m.bound).peekable();
			free.peek().is_some() && ticked.with(|t| free.all(|m| t.contains(&key(m))))
		})
	};
	let tick_all = move |on: bool| {
		matching.with_untracked(|m| {
			ticked.update(|t| {
				for item in m.iter().filter(|m| !m.bound).map(key) {
					if on {
						t.insert(item);
					} else {
						t.remove(&item);
					}
				}
			});
		});
		status.set(None);
	};

	let to_window = move |_| {
		let Some(text) = script() else { return };
		crate::workspace::open_script(open, docs, connection, Some(database.get_value()), text);
	};
	let save = move |_| {
		if blocked() {
			return;
		}
		let c = change();
		let moved = chosen();
		let count = c.items.len();
		let question = if let [(_, name)] = c.items.as_slice() {
			t!(
				"Move {0}.{1} to the schema {2}? Queries that name the old schema stop working.",
				0 = c.from.clone(),
				1 = name.clone(),
				2 = c.to.clone()
			)
		} else {
			t!(
				"Move {0} things from the schema {1} to {2}? Queries that name the old schema stop working.",
				0 = count,
				1 = c.from.clone(),
				2 = c.to.clone()
			)
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Move"), true, move || {
			busy.set(true);
			status.set(None);
			spawn_local(async move {
				let to = c.to.clone();
				match api.call(SecurityCall::MoveObjects { connection, change: c }).await {
					Ok(_) => {
						let text = if count == 1 {
							t!("Moved to the schema {0}.", 0 = to)
						} else {
							t!("{0} things moved to the schema {1}.", 0 = count, 1 = to)
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						load();
						let mut folders: Vec<ObjectKind> = Vec::new();
						for f in moved.iter().filter_map(|m| folder(&m.kind)) {
							if !folders.contains(&f) {
								folders.push(f);
							}
						}
						if let Some(reload) = reload {
							for f in folders {
								reload.folder(connection, f);
								// One folder a turn: the tree sees each.
								leptos::task::tick().await;
							}
						}
					}
					Err(e) => {
						let _ = busy.try_set(false);
						let _ = status.try_set(Some(Err(e.message)));
					}
				}
				if let Some(line) = status_line.get_untracked() {
					let _ = line.focus();
				}
			});
		});
	};

	let warnings = move || {
		let chosen = chosen();
		let grants: u32 = chosen.iter().map(|m| m.grants).sum();
		let used = chosen.iter().filter(|m| m.used_by > 0).count();
		let text = chosen.iter().filter(|m| m.keeps_its_text()).count();
		view! {
			{(grants > 0)
				.then(|| {
					view! {
						<p class="warning">
							{t!("{0} permissions on what is ticked are dropped: grant them again after the move.", 0 = grants)}
						</p>
					}
				})}
			{(used > 0)
				.then(|| {
					view! {
						<p class="warning">
							{t!(
								"{0} of the ticked are named by other procedures, views, functions or constraints (Used by): those keep the old name.", 0 = used
							)}
						</p>
					}
				})}
			{(text > 0)
				.then(|| {
					view! {
						<p class="warning">
							{t!(
								"Procedures, functions and views keep the text they were created with, old schema name included: alter them after the move."
							)}
						</p>
					}
				})}
		}
	};

	let row = move |m: Movable| {
		let item = key(&m);
		let (asked, picked) = (item.clone(), item);
		let bound = m.bound;
		view! {
			<tr class:dimmed=bound>
				<td>
					<input
						type="checkbox"
						aria-label=t!("Move {0}", 0 = m.name.clone())
						disabled=bound || !can_change
						prop:checked=move || ticked.with(|t| t.contains(&asked))
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							ticked
								.update(|t| {
									if on {
										t.insert(picked.clone());
									} else {
										t.remove(&picked);
									}
								});
							status.set(None);
						}
					/>
				</td>
				<th scope="row">
					<bdi dir="ltr">{m.name.clone()}</bdi>
					{bound
						.then(|| {
							view! { <span class="hint">" " {t!("can't move: something is schema-bound to it")}</span> }
						})}
				</th>
				<td>{kind_label(&m.kind)}</td>
				<td class="num">{(m.grants > 0).then_some(m.grants)}</td>
				<td class="num">{(m.used_by > 0).then_some(m.used_by)}</td>
			</tr>
		}
	};

	let body = move |c: SchemaContents| {
		let empty = c.items.is_empty();
		let target_id = format!("move-to-{doc}");
		view! {
			<fieldset class="card" disabled=!can_change>
				<legend>{t!("Move to")}</legend>
				<div class="form-grid">
					<label>
						{t!("Schema")}
						<select
							id=target_id
							prop:value=move || target.get()
							on:change=move |ev| {
								target.set(event_target_value(&ev));
								status.set(None);
							}
						>
							<option value="" selected=move || target.with(String::is_empty)>
								{t!("Choose…")}
							</option>
							{c
								.schemas
								.into_iter()
								.map(|name| {
									let same = name.clone();
									let value = name.clone();
									view! {
										<option value=value selected=move || target.with(|t| *t == same)>
											{name}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
				</div>
				{warnings}
			</fieldset>
			<fieldset class="card">
				<legend>{t!("What to move")}</legend>
				{if empty {
					view! { <p class="empty">{t!("Nothing in this schema can be moved.")}</p> }.into_any()
				} else {
					view! {
						<div class="move-tools">
							<label class="check">
								<input
									type="checkbox"
									disabled=!can_change
									prop:checked=all_ticked
									on:change=move |ev| tick_all(event_target_checked(&ev))
								/>
								{t!("All that match")}
							</label>
							<input
								class="mapping-filter"
								type="search"
								autocomplete="off"
								aria-label=t!("Filter by name")
								placeholder=t!("Filter")
								prop:value=move || filter.get()
								on:input=move |ev| filter.set(event_target_value(&ev))
							/>
							<span class="hint">
								{move || {
									t!("{0} of {1} ticked", 0 = ticked.with(HashSet::len), 1 = contents().map_or(0, |c| c.items.len()))
								}}
							</span>
						</div>
						<div class="grant-scroll">
							<table class="details-table static-rows">
								<caption class="visually-hidden">{t!("What to move")}</caption>
								<thead>
									<SortHead columns=COLUMNS.to_vec() sort=sort />
								</thead>
								<tbody>
									<For
										each=move || matching.with(|m| m.iter().take(SHOWN).cloned().collect::<Vec<_>>())
										key=|m| (key(m), m.grants, m.used_by, m.bound)
										let:m
									>
										{row(m)}
									</For>
								</tbody>
							</table>
						</div>
						<Show when=move || matching.with(|m| m.len() > SHOWN)>
							<p class="hint">{t!("The first {0} show: filter for the others.", 0 = SHOWN)}</p>
						</Show>
					}
						.into_any()
				}}
			</fieldset>
		}
		.into_any()
	};

	view! {
		<div class="page-form login-page move-page" role="form" aria-label=t!("Move to another schema")>
			<header class="page-head">
				<h2>{move || t!("Move to another schema · {0}.{1}", 0 = database.get_value(), 1 = schema.get_value())}</h2>
			</header>
			{move || match form.get() {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(c)) => body(c),
			}}
			<footer class="page-actions">
				<button
					class="flat"
					disabled=move || busy.get()
					on:click=move |_| {
						busy.set(true);
						status.set(None);
						load();
					}
				>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none_or(|s| s.is_empty()) on:click=to_window>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite" tabindex="-1" node_ref=status_line>
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing schemas needs an operator.")}</p> }.into_any());
						}
						if let Some(s) = status.get() {
							return Some(
								match s {
									Ok(text) => view! { <p class="success">{text}</p> }.into_any(),
									Err(text) => {
										view! {
											<p class="auth-error" role="alert">
												{text}
											</p>
										}
											.into_any()
									}
								},
							);
						}
						let problems = problems();
						(!problems.is_empty())
							.then(|| {
								view! {
									<ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul>
								}
									.into_any()
							})
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=blocked on:click=save>
						{t!("Move")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
