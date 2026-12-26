//! Edit Top 200 Rows: a table's first rows in a grid to change in place — edit cells (Ctrl+0 sets NULL), add rows,
//! mark rows deleted — then Script or Save the changes. Saving runs one all-or-nothing script in a query window (every
//! UPDATE / DELETE must find its row by key), so it is visible, audited and in the history like any other script.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::edit::{EditTable, RowEdit};
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_scripting::edit::edit_script;
use ssmw_ui_kit::{icon, takes_focus};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// Rows read, like SSMS's Edit Top 200 Rows.
const TOP: u32 = 200;

#[derive(Debug, Clone, PartialEq)]
struct RowState {
	/// As read; `None` for a new row.
	original: Option<Vec<Option<String>>>,
	values: Vec<Option<String>>,
	/// Cells given a value in a new row (others take their default).
	touched: Vec<bool>,
	deleted: bool,
	/// Columns of this row that were too large to read whole: never compared.
	opaque: Vec<usize>,
}

impl RowState {
	fn changed(&self, column: usize) -> bool {
		match &self.original {
			Some(o) => o.get(column) != self.values.get(column),
			None => self.touched.get(column).copied().unwrap_or(false),
		}
	}

	fn edit(&self) -> Option<RowEdit> {
		match (&self.original, self.deleted) {
			(None, true) => None,
			(None, false) => Some(RowEdit::Insert {
				values: (0..self.values.len())
					.filter(|i| self.touched[*i])
					.map(|i| (i, self.values[i].clone()))
					.collect(),
			}),
			(Some(original), true) => Some(RowEdit::Delete {
				original: original.clone(),
				opaque: self.opaque.clone(),
			}),
			(Some(original), false) => {
				let changes: Vec<(usize, Option<String>)> = (0..self.values.len())
					.filter(|i| self.changed(*i))
					.map(|i| (i, self.values[i].clone()))
					.collect();
				(!changes.is_empty()).then(|| RowEdit::Update {
					original: original.clone(),
					changes,
					opaque: self.opaque.clone(),
				})
			}
		}
	}
}

fn rows_of(table: &EditTable) -> Vec<RowState> {
	table
		.rows
		.iter()
		.enumerate()
		.map(|(n, r)| RowState {
			original: Some(r.clone()),
			values: r.clone(),
			touched: vec![false; r.len()],
			opaque: table
				.truncated
				.iter()
				.filter(|(row, _)| *row == n)
				.map(|(_, c)| *c)
				.collect(),
			deleted: false,
		})
		.collect()
}

#[component]
pub(crate) fn EditRowsView(connection: ConnectionId, database: String, schema: String, table: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = ssmw_ui_kit::use_confirm();
	let azure_db = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.is_some_and(|s| s.info.engine == Engine::AzureSqlDatabase)
	});
	let names = StoredValue::new((database, schema, table));
	let loaded = RwSignal::new(None::<Result<EditTable, String>>);
	let rows = RwSignal::new(Vec::<RowState>::new());
	let editing = RwSignal::new(None::<(usize, usize)>);
	let draft = RwSignal::new(String::new());
	let dirty = RwSignal::new(false);
	let saved = RwSignal::new(false);
	let selected = RwSignal::new(None::<usize>);
	let message = RwSignal::new(None::<String>);

	let load = move || {
		loaded.set(None);
		editing.set(None);
		saved.set(false);
		message.set(None);
		spawn_local(async move {
			let (database, schema, table) = names.get_value();
			let call = ExplorerCall::EditRows {
				connection,
				database,
				schema,
				table,
				top: TOP,
			};
			let result = match api.call(call).await {
				Ok(Reply::EditRows(t)) => Ok(t),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(t) = &result {
				let _ = rows.try_set(rows_of(t));
			}
			let _ = loaded.try_set(Some(result));
		});
	};
	load();

	let pending = move || rows.with(|r| r.iter().filter_map(RowState::edit).count());
	let script = move || -> Result<String, String> {
		let Some(Ok(table)) = loaded.get_untracked() else {
			return Err(t!("nothing loaded").into());
		};
		let edits: Vec<RowEdit> = rows.with_untracked(|r| r.iter().filter_map(RowState::edit).collect());
		let (database, schema, name) = names.get_value();
		edit_script((!azure_db).then_some(database.as_str()), &schema, &name, &table, &edits).map_err(|e| e.to_string())
	};
	let to_window = move |run: bool| match script() {
		Ok(text) => {
			let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
			else {
				return;
			};
			let database = Some(names.get_value().0);
			if run {
				docs.open_query_and_run(connection, server, database, text);
				// Saving twice would run the script twice: locked until Refresh reads what the server has now.
				saved.set(true);
				message.set(Some(
					t!("Saving in a query window. When it succeeded, Refresh here to edit further.").into(),
				));
			} else {
				docs.open_query(connection, server, database, Some(text));
			}
		}
		Err(e) => message.set(Some(e)),
	};
	// Only typing changes a cell: clicking a NULL and leaving must not turn it into ''.
	let commit = move || {
		if !dirty.get_untracked() {
			editing.set(None);
			return;
		}
		if let Some((r, c)) = editing.get_untracked() {
			let text = draft.get_untracked();
			rows.update(|all| {
				if let Some(row) = all.get_mut(r) {
					row.values[c] = Some(text);
					row.touched[c] = true;
				}
			});
			editing.set(None);
		}
	};
	let set_null = move || {
		if let Some((r, c)) = editing.get_untracked() {
			rows.update(|all| {
				if let Some(row) = all.get_mut(r) {
					row.values[c] = None;
					row.touched[c] = true;
				}
			});
			editing.set(None);
		}
	};
	let add_row = move || {
		let width = loaded.with_untracked(|l| l.as_ref().and_then(|t| t.as_ref().ok()).map_or(0, |t| t.columns.len()));
		rows.update(|all| {
			all.push(RowState {
				original: None,
				values: vec![None; width],
				touched: vec![false; width],
				deleted: false,
				opaque: Vec::new(),
			});
		});
	};
	let toggle_delete = move || {
		if let Some(i) = selected.get_untracked() {
			rows.update(|all| {
				if let Some(row) = all.get_mut(i) {
					row.deleted = !row.deleted;
				}
			});
		}
	};
	let refresh = move || {
		if pending() > 0 && !saved.get_untracked() {
			let question =
				ssmw_ui_kit::Question::new(t!("Discard the changes that were not saved?"), t!("Discard changes")).danger();
			confirm.ask(question, load);
		} else {
			load();
		}
	};

	view! {
		<div class="edit-rows" role="region" aria-label=t!("Edit rows")>
			<div class="query-toolbar" role="toolbar" aria-label=t!("Rows")>
				<strong>{move || names.with_value(|(_, s, t)| format!("{s}.{t}"))}</strong>
				<span class="hint grow">{t!("The first 200 rows. Enter keeps a value, Esc cancels, Ctrl+0 sets NULL.")}</span>
				<button class="flat" on:click=move |_| add_row()>
					{icon("plus")}
					{t!("Add row")}
				</button>
				<button class="flat" disabled=move || selected.get().is_none() on:click=move |_| toggle_delete()>
					{icon("trash-2")}
					{move || {
						let gone = selected.get().is_some_and(|i| rows.with(|r| r.get(i).is_some_and(|r| r.deleted)));
						if gone { t!("Keep row") } else { t!("Delete row") }
					}}
				</button>
				<button class="flat" on:click=move |_| refresh()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
			</div>
			{move || match loaded.get() {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(table)) => {
					let columns = table.columns.clone();
					let view_only = !table.addressable();
					let read_only_reason = table.read_only.clone();
					let truncated = StoredValue::new(table.truncated.clone());
					let heads = columns
						.iter()
						.map(|c| {
							let mut note = c.type_name.clone();
							if c.in_key() {
								note.push_str(t!(", key"));
							}
							if !c.editable() {
								note.push_str(t!(", read-only"));
							}
							view! {
								<th title=note>
									{c.in_key().then(|| icon("key-round"))} {c.name.clone()}
									<span class="type">{c.type_name.clone()}</span>
								</th>
							}
						})
						.collect_view();
					let columns = StoredValue::new(columns);
					view! {
						{view_only
							.then(|| {
								let why = read_only_reason
									.map_or_else(
										|| {
											t!("it has no primary key or unique key on NOT NULL columns that rows can be found by").to_owned()
										},
										|r| t!("it is {r}", r = r),
									);
								view! { <p class="callout">{icon("lock-keyhole")} {t!("View only: {why}.", why = why)}</p> }
							})}
						<div class="table-scroll">
							<table class="details-table edit-grid" aria-label=t!("Rows")>
								<thead>
									<tr>
										<th>
											<span class="visually-hidden">{t!("Row")}</span>
										</th>
										{heads}
									</tr>
								</thead>
								<tbody>
									<For each=move || 0..rows.with(Vec::len) key=|i| *i let:r>
										<tr
											class:selected=move || selected.get() == Some(r)
											class:deleted=move || rows.with(|all| all.get(r).is_some_and(|x| x.deleted))
											class:new-row=move || rows.with(|all| all.get(r).is_some_and(|x| x.original.is_none()))
										>
											<th>
												<button
													class="row-number"
													aria-label=t!("Select row {0}", 0 = r + 1)
													on:click=move |_| selected.set(Some(r))
												>
													{r + 1}
												</button>
											</th>
											{(0..columns.with_value(Vec::len))
												.map(|c| {
													let is_truncated = truncated.with_value(|t| t.contains(&(r, c)));
													let editable = move || {
														!view_only && !is_truncated && columns.with_value(|cols| cols[c].editable())
															&& !rows
																.with(|all| {
																	all
																		.get(r)
																		.and_then(|x| x.values.get(c).cloned())
																		.flatten()
																		.is_some_and(|v| v.contains(['\r', '\n']))
																})
													};
													let value = move || {
														rows.with(|all| all.get(r).and_then(|x| x.values.get(c).cloned()).flatten())
													};
													let is_null = move || {
														rows.with(|all| all.get(r).is_some_and(|x| x.values.get(c).is_some_and(Option::is_none)))
													};
													let original = move || {
														rows
															.with(|all| all.get(r).and_then(|x| x.original.as_ref()?.get(c).cloned()))
															.map(|v| v.unwrap_or_else(|| "NULL".into()).chars().take(60).collect::<String>())
													};
													let changed = move || rows.with(|all| all.get(r).is_some_and(|x| x.changed(c)));
													// What the server has, short: for the hint under the cell being edited.
													// Line breaks don't survive a one-line input: such values are edited with a script.
													view! {
														<td
															class:changed=changed
															class:editing=move || editing.get() == Some((r, c))
															class:null=is_null
															class:readonly=move || !editable()
															class:large=is_truncated
															title=is_truncated.then_some(t!("Over 64 KB: edit it with a script"))
															tabindex=move || if editable() { "0" } else { "-1" }
															on:click=move |_| {
																selected.set(Some(r));
																if editable() && !saved.get_untracked() && !rows.with_untracked(|all| all[r].deleted) {
																	draft.set(value().unwrap_or_default());
																	dirty.set(false);
																	editing.set(Some((r, c)));
																}
															}
															on:keydown=move |ev| {
																if editable() && !saved.get_untracked() && ev.key() == "Enter"
																	&& editing.get_untracked().is_none()
																{
																	ev.prevent_default();
																	draft.set(value().unwrap_or_default());
																	dirty.set(false);
																	editing.set(Some((r, c)));
																}
															}
														>
															{move || {
																if editing.get() == Some((r, c)) {
																	view! {
																		<input
																			class="cell-input"
																			aria-label=t!("Cell value")
																			use:takes_focus
																			prop:value=move || draft.get()
																			on:input=move |ev| {
																				draft.set(event_target_value(&ev));
																				dirty.set(true);
																			}
																			on:keydown=move |ev| match ev.key().as_str() {
																				"Enter" => {
																					ev.stop_propagation();
																					ev.prevent_default();
																					commit();
																				}
																				"Escape" => {
																					ev.stop_propagation();
																					editing.set(None);
																				}
																				"0" if ev.ctrl_key() || ev.meta_key() => {
																					ev.prevent_default();
																					set_null();
																				}
																				_ => {}
																			}
																			on:blur=move |_| commit()
																		/>
																		<span class="cell-hint">
																			{original().map(|v| view! { <b>{t!("Was {v}", v = v)}</b> })}
																			{t!("Enter keeps, Esc cancels")}
																		</span>
																	}
																		.into_any()
																} else if is_truncated {
																	t!("(large value)").to_owned().into_any()
																} else {
																	value().unwrap_or_else(|| "NULL".to_owned()).into_any()
																}
															}}
														</td>
													}
												})
												.collect_view()}
										</tr>
									</For>
								</tbody>
							</table>
						</div>
					}
						.into_any()
				}
			}}
			<Show when=move || pending() != 0 || message.get().is_some()>
				<footer class="unsaved-bar">
					{icon("pencil-line")} <p class="grow" role="status">
						{move || {
							message
								.get()
								.unwrap_or_else(|| tn!(pending(), "{n} row changed, not saved yet", "{n} rows changed, not saved yet"))
						}}
					</p> <Show when=move || !saved.get() && pending() != 0>
						<button class="flat" on:click=move |_| to_window(false)>
							{icon("file-code")}
							{t!("See the script")}
						</button>
						<button on:click=move |_| refresh()>{icon("undo-2")} {t!("Revert")}</button>
						<button class="primary" on:click=move |_| to_window(true)>
							{icon("check")}
							{t!("Apply")}
						</button>
					</Show>
				</footer>
			</Show>
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn row_states_become_edits() {
		let original = vec![Some("1".to_owned()), Some("a".to_owned())];
		let mut row = RowState {
			original: Some(original.clone()),
			values: original.clone(),
			touched: vec![false, false],
			deleted: false,
			opaque: vec![],
		};
		assert_eq!(row.edit(), None);
		row.values[1] = None;
		assert_eq!(
			row.edit(),
			Some(RowEdit::Update {
				original: original.clone(),
				changes: vec![(1, None)],
				opaque: vec![],
			})
		);
		row.deleted = true;
		assert_eq!(
			row.edit(),
			Some(RowEdit::Delete {
				original,
				opaque: vec![]
			})
		);
		let new = RowState {
			original: None,
			values: vec![None, Some("x".into())],
			touched: vec![false, true],
			deleted: false,
			opaque: vec![],
		};
		assert_eq!(
			new.edit(),
			Some(RowEdit::Insert {
				values: vec![(1, Some("x".into()))]
			})
		);
	}
}
