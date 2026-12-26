//! Row-Level Security (a database's Security → Row-Level Security…): its security policies with their filter and
//! block predicates, turning one on or off, dropping a predicate or a policy, and a new policy (or predicate) from an
//! inline table-valued function and a table's columns. One change at a time: a policy's buttons pick it, and the form
//! below is the change while it is being written; either opens as a script or runs in a query window.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::data_security::{BlockOperation, NewPredicate, PolicyChange, PolicyForm, PredicateKind};
use ssmw_domain::identity::{Permission, Role};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::data_security::policy_script;
use ssmw_ui_kit::{icon, known, use_confirm};
use wasm_bindgen::JsCast as _;

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The page's heading (and tab title).
pub(crate) fn policy_title(database: &str) -> String {
	t!("Row-Level Security · {0}", 0 = database)
}

/// A predicate kind as the form's select has it.
fn kind_key(kind: PredicateKind) -> &'static str {
	match kind {
		PredicateKind::Filter => "filter",
		PredicateKind::Block(None) => "block",
		PredicateKind::Block(Some(BlockOperation::AfterInsert)) => "after-insert",
		PredicateKind::Block(Some(BlockOperation::AfterUpdate)) => "after-update",
		PredicateKind::Block(Some(BlockOperation::BeforeUpdate)) => "before-update",
		PredicateKind::Block(Some(BlockOperation::BeforeDelete)) => "before-delete",
	}
}

fn kind_of(key: &str) -> PredicateKind {
	match key {
		"block" => PredicateKind::Block(None),
		"after-insert" => PredicateKind::Block(Some(BlockOperation::AfterInsert)),
		"after-update" => PredicateKind::Block(Some(BlockOperation::AfterUpdate)),
		"before-update" => PredicateKind::Block(Some(BlockOperation::BeforeUpdate)),
		"before-delete" => PredicateKind::Block(Some(BlockOperation::BeforeDelete)),
		_ => PredicateKind::Filter,
	}
}

fn kind_text(kind: PredicateKind) -> String {
	match kind {
		PredicateKind::Filter => t!("Filter (reads)").to_owned(),
		PredicateKind::Block(None) => t!("Block (every write)").to_owned(),
		PredicateKind::Block(Some(op)) => t!("Block ({0})", 0 = op.keyword()),
	}
}

const KINDS: [PredicateKind; 6] = [
	PredicateKind::Filter,
	PredicateKind::Block(None),
	PredicateKind::Block(Some(BlockOperation::AfterInsert)),
	PredicateKind::Block(Some(BlockOperation::AfterUpdate)),
	PredicateKind::Block(Some(BlockOperation::BeforeUpdate)),
	PredicateKind::Block(Some(BlockOperation::BeforeDelete)),
];

/// What a change does, in a few words.
fn describe(change: &PolicyChange) -> String {
	match change {
		PolicyChange::Create { schema, name, .. } => t!("Create the policy {0}.{1}", 0 = schema, 1 = name),
		PolicyChange::State {
			schema,
			name,
			enabled: true,
		} => t!("Turn the policy {0}.{1} on", 0 = schema, 1 = name),
		PolicyChange::State { schema, name, .. } => t!("Turn the policy {0}.{1} off", 0 = schema, 1 = name),
		PolicyChange::AddPredicate { schema, name, .. } => t!("Add a predicate to {0}.{1}", 0 = schema, 1 = name),
		PolicyChange::DropPredicate {
			schema,
			name,
			table_schema,
			table,
			kind,
		} => t!(
			"Drop the {0} predicate on {1}.{2} from {3}.{4}",
			0 = kind_text(*kind),
			1 = table_schema,
			2 = table,
			3 = schema,
			4 = name
		),
		PolicyChange::Drop { schema, name } => t!("Drop the policy {0}.{1}", 0 = schema, 1 = name),
	}
}

/// A predicate being written: kind, `schema␟function`, `schema␟table` and a column per parameter.
#[derive(Debug, Clone, PartialEq, Default)]
struct PredicateRow {
	/// Keeps the row's controls while others come and go.
	id: u32,
	kind: String,
	function: String,
	table: String,
	arguments: Vec<String>,
}

fn split(two: &str) -> (String, String) {
	two
		.split_once('\u{1f}')
		.map(|(a, b)| (a.to_owned(), b.to_owned()))
		.unwrap_or_default()
}

impl PredicateRow {
	fn new(id: u32) -> Self {
		Self {
			id,
			kind: "filter".into(),
			..Self::default()
		}
	}

	fn predicate(&self) -> (PredicateKind, NewPredicate) {
		let (function_schema, function) = split(&self.function);
		let (table_schema, table) = split(&self.table);
		(
			kind_of(&self.kind),
			NewPredicate {
				function_schema,
				function,
				arguments: self.arguments.clone(),
				table_schema,
				table,
			},
		)
	}
}

/// Focuses the first select of the form with this id once the page has caught up.
fn focus_form(form_id: String) {
	request_animation_frame(move || {
		if let Some(el) = document()
			.query_selector(&format!("#{form_id} select"))
			.ok()
			.flatten()
			.and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
		{
			let _ = el.focus();
		}
	});
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn PolicyView(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	});
	let server = StoredValue::new(server);
	let database = StoredValue::new(database);
	let form = RwSignal::new(None::<Result<PolicyForm, String>>);
	// A policy's button picked this change; else the form below is the change once it is touched.
	let action = RwSignal::new(None::<PolicyChange>);
	let touched = RwSignal::new(false);
	let sent = RwSignal::new(false);
	// The form: a new policy (`target: None`) or a predicate added to one.
	let target = RwSignal::new(None::<(String, String)>);
	let new_schema = RwSignal::new(String::new());
	let new_name = RwSignal::new(String::new());
	let enabled = RwSignal::new(true);
	let schema_binding = RwSignal::new(true);
	let next_id = StoredValue::new(1_u32);
	let fresh_id = move || {
		let id = next_id.get_value();
		next_id.set_value(id + 1);
		id
	};
	let predicates = RwSignal::new(vec![PredicateRow::new(0)]);
	let form_id = StoredValue::new(format!("rls-form-{}", fresh_id()));
	let reset_form = move || {
		target.set(None);
		new_name.set(String::new());
		enabled.set(true);
		schema_binding.set(true);
		predicates.set(vec![PredicateRow::new(fresh_id())]);
		touched.set(false);
	};
	let load = move || {
		form.set(None);
		action.set(None);
		reset_form();
		spawn_local(async move {
			let call = SecurityCall::PolicyForm {
				connection,
				database: database.get_value(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::PolicyForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				let first = f.schemas.iter().find(|s| *s == "dbo").or(f.schemas.first()).cloned();
				let _ = new_schema.try_set(first.unwrap_or_default());
			}
			let _ = sent.try_set(false);
			let _ = form.try_set(Some(loaded));
		});
	};
	load();
	// Writing in the form makes it the change (a policy's button no longer is).
	let edited = move || {
		action.set(None);
		touched.set(true);
	};
	let drafted = move || -> PolicyChange {
		let rows = predicates.get();
		match target.get() {
			Some((schema, name)) => {
				let (kind, predicate) = rows.first().map_or(
					(PredicateKind::Filter, NewPredicate::default()),
					PredicateRow::predicate,
				);
				PolicyChange::AddPredicate {
					schema,
					name,
					kind,
					predicate,
				}
			}
			None => PolicyChange::Create {
				schema: new_schema.get(),
				name: new_name.get().trim().to_owned(),
				predicates: rows.iter().map(PredicateRow::predicate).collect(),
				enabled: enabled.get(),
				schema_binding: schema_binding.get(),
			},
		}
	};
	let pending = move || action.get().or_else(|| touched.get().then(drafted));
	Effect::new(move |_| {
		let _ = pending();
		sent.set(false);
	});
	let problems = move || -> Vec<String> {
		let Some(change) = pending() else { return Vec::new() };
		form.with(|f| match f {
			Some(Ok(f)) => change.problems(f).iter().map(|p| known(p)).collect(),
			_ => Vec::new(),
		})
	};
	let script = move || {
		let change = pending()?;
		if !problems().is_empty() {
			return None;
		}
		policy_script(&change).ok()
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some(database.get_value()), Some(text));
			return;
		}
		let Some(change) = pending() else { return };
		// Dropping, or turning a policy off, shows rows that were hidden: always asked.
		let risky = matches!(
			change,
			PolicyChange::Drop { .. } | PolicyChange::DropPredicate { .. } | PolicyChange::State { enabled: false, .. }
		);
		let question = t!("{0} in {1}?", 0 = describe(&change), 1 = database.get_value());
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), risky, move || {
			docs.open_query_and_run(connection, server.get_value(), Some(database.get_value()), text);
			sent.set(true);
		});
	};

	let body = move |f: PolicyForm| {
		let functions = StoredValue::new(f.functions.clone());
		let tables = StoredValue::new(f.tables.clone());
		let schemas = StoredValue::new(f.schemas.clone());
		let policies = f.policies.clone();
		let row_of = move |id: u32| predicates.with(|r| r.iter().find(|r| r.id == id).cloned());
		let update = move |id: u32, change: &dyn Fn(&mut PredicateRow)| {
			predicates.update(|r| {
				if let Some(row) = r.iter_mut().find(|r| r.id == id) {
					change(row);
				}
			});
			edited();
		};
		let picked = move |change: PolicyChange| {
			action.set(Some(change));
			touched.set(false);
		};
		let is_picked = move |change: &PolicyChange| action.with(|a| a.as_ref() == Some(change));
		view! {
			<fieldset class="card">
				<legend>{t!("Security policies")}</legend>
				<p class="hint">
					{t!(
						"A policy's predicates apply to everyone, dbo too, unless its function lets someone through. Without VIEW DEFINITION, policies may not show."
					)}
				</p>
				{policies.is_empty().then(|| view! { <p class="empty">{t!("This database has no security policies.")}</p> })}
				{policies
					.into_iter()
					.map(|p| {
						let (schema, name) = (p.schema.clone(), p.name.clone());
						let full = format!("{schema}.{name}");
						let toggle = PolicyChange::State {
							schema: schema.clone(),
							name: name.clone(),
							enabled: !p.enabled,
						};
						let drop = PolicyChange::Drop {
							schema: schema.clone(),
							name: name.clone(),
						};
						let drop_marked = drop.clone();
						let toggle_text = if p.enabled { t!("Turn off") } else { t!("Turn on") };
						let target_of = (schema.clone(), name.clone());
						let toggle_label = format!("{toggle_text}: {full}");
						let add_label = t!("Add a predicate to {0}", 0 = full.clone());
						let drop_label = t!("Drop policy: {0}", 0 = full.clone());
						view! {
							<div class="policy" class:removed=move || is_picked(&drop_marked)>
								<h3>
									{full.clone()} " "
									<span class="hint">
										{if p.enabled { t!("on") } else { t!("off") }} {p.schema_bound.then(|| t!(", schema-bound"))}
									</span>
								</h3>
								<ul class="paths">
									{p
										.predicates
										.into_iter()
										.map(|pr| {
											let change = PolicyChange::DropPredicate {
												schema: schema.clone(),
												name: name.clone(),
												kind: pr.kind,
												table_schema: pr.table_schema.clone(),
												table: pr.table.clone(),
											};
											let marked = change.clone();
											let on = format!("{}.{}", pr.table_schema, pr.table);
											let label = t!("Drop predicate: {0} on {1}", 0 = kind_text(pr.kind), 1 = on.clone());
											view! {
												<li class:removed=move || is_picked(&marked)>
													<span>{kind_text(pr.kind)} " " {on} " " <code>{pr.definition.clone()}</code></span>
													<Show when=move || can_change>
														<button
															class="ghost"
															aria-label=label.clone()
															on:click={
																let change = change.clone();
																move |_| picked(change.clone())
															}
														>
															{t!("Drop predicate")}
														</button>
													</Show>
												</li>
											}
										})
										.collect_view()}
								</ul>
								<Show when=move || can_change>
									<div class="inline-fields">
										<button
											class="ghost"
											aria-label=toggle_label.clone()
											on:click={
												let toggle = toggle.clone();
												move |_| picked(toggle.clone())
											}
										>
											{toggle_text}
										</button>
										<button
											class="ghost"
											aria-label=add_label.clone()
											on:click={
												let target_of = target_of.clone();
												move |_| {
													action.set(None);
													target.set(Some(target_of.clone()));
													predicates.set(vec![PredicateRow::new(fresh_id())]);
													touched.set(false);
													focus_form(form_id.get_value());
												}
											}
										>
											{icon("plus")}
											{t!("Add a predicate…")}
										</button>
										<button
											class="ghost"
											aria-label=drop_label.clone()
											on:click={
												let drop = drop.clone();
												move |_| picked(drop.clone())
											}
										>
											{t!("Drop policy")}
										</button>
									</div>
								</Show>
							</div>
						}
					})
					.collect_view()}
			</fieldset>
			<Show when=move || can_change>
				<fieldset class="card" id=form_id.get_value()>
					<legend>
						{move || match target.get() {
							Some((s, n)) => t!("Add a predicate to {0}.{1}", 0 = s, 1 = n),
							None => t!("New security policy").to_owned(),
						}}
					</legend>
					<Show when=move || target.with(Option::is_none)>
						<div class="form-grid">
							<label>
								{t!("Schema")}
								<select on:change=move |ev| {
									new_schema.set(event_target_value(&ev));
									edited();
								}>
									{schemas
										.with_value(|all| {
											all
												.iter()
												.map(|s| {
													let me = s.clone();
													view! {
														<option value=s.clone() prop:selected=move || new_schema.with(|n| *n == me)>
															{s.clone()}
														</option>
													}
												})
												.collect_view()
										})}
								</select>
							</label>
							<label>
								{t!("Name")}
								<input
									prop:value=move || new_name.get()
									on:input=move |ev| {
										new_name.set(event_target_value(&ev));
										edited();
									}
								/>
							</label>
							<label class="check">
								<input
									type="checkbox"
									prop:checked=move || enabled.get()
									on:change=move |ev| {
										enabled.set(event_target_checked(&ev));
										edited();
									}
								/>
								{t!("On")}
							</label>
							<label class="check" title=t!("Its functions and tables can't change under it.")>
								<input
									type="checkbox"
									prop:checked=move || schema_binding.get()
									on:change=move |ev| {
										schema_binding.set(event_target_checked(&ev));
										edited();
									}
								/>
								{t!("Schema-bound")}
							</label>
						</div>
					</Show>
					<For each=move || predicates.get() key=|r| r.id let(row)>
						{
							let id = row.id;
							let number = predicates.with_untracked(|r| r.iter().position(|r| r.id == id).unwrap_or(0) + 1);
							let current = move |get: fn(&PredicateRow) -> String| row_of(id).map(|r| get(&r)).unwrap_or_default();
							view! {
								<div class="form-grid predicate" role="group" aria-label=t!("Predicate {0}", 0 = number)>
									<label>
										{t!("Predicate")}
										<select on:change=move |ev| {
											let v = event_target_value(&ev);
											update(id, &|r| r.kind.clone_from(&v));
										}>
											{KINDS
												.into_iter()
												.map(|k| {
													view! {
														<option value=kind_key(k) prop:selected=move || current(|r| r.kind.clone()) == kind_key(k)>
															{kind_text(k)}
														</option>
													}
												})
												.collect_view()}
										</select>
									</label>
									<label>
										{t!("Function")}
										<select on:change=move |ev| {
											let v = event_target_value(&ev);
											update(
												id,
												&|r| {
													r.function.clone_from(&v);
													r.arguments.clear();
												},
											);
										}>
											<option value="" prop:selected=move || current(|r| r.function.clone()).is_empty()>
												{t!("Pick a function…")}
											</option>
											{functions
												.with_value(|fs| {
													fs.iter()
														.map(|f| {
															let key = format!("{}\u{1f}{}", f.schema, f.name);
															let me = key.clone();
															let label = format!("{}.{}", f.schema, f.name);
															view! {
																<option value=key prop:selected=move || current(|r| r.function.clone()) == me>
																	{label}
																</option>
															}
														})
														.collect_view()
												})}
										</select>
									</label>
									<label>
										{t!("Table")}
										<select on:change=move |ev| {
											let v = event_target_value(&ev);
											update(
												id,
												&|r| {
													r.table.clone_from(&v);
													r.arguments.clear();
												},
											);
										}>
											<option value="" prop:selected=move || current(|r| r.table.clone()).is_empty()>
												{t!("Pick a table…")}
											</option>
											{tables
												.with_value(|ts| {
													ts.iter()
														.map(|t| {
															let key = format!("{}\u{1f}{}", t.schema, t.name);
															let me = key.clone();
															let label = format!("{}.{}", t.schema, t.name);
															view! {
																<option value=key prop:selected=move || current(|r| r.table.clone()) == me>
																	{label}
																</option>
															}
														})
														.collect_view()
												})}
										</select>
									</label>
									// The argument selects, made again when the function or table changes.
									{move || {
										let (function, table) = (current(|r| r.function.clone()), current(|r| r.table.clone()));
										let params = functions
											.with_value(|fs| {
												let (s, n) = split(&function);
												fs.iter().find(|f| f.schema == s && f.name == n).map(|f| f.parameters.clone())
											})
											.unwrap_or_default();
										let columns = tables
											.with_value(|ts| {
												let (s, n) = split(&table);
												ts.iter().find(|t| t.schema == s && t.name == n).map(|t| t.columns.clone())
											})
											.unwrap_or_default();
										params
											.into_iter()
											.enumerate()
											.map(|(p, (param, ty))| {
												let label = format!("{param} ({ty})");
												let columns = columns.clone();
												view! {
													<label>
														{label}
														<select on:change=move |ev| {
															let v = event_target_value(&ev);
															update(
																id,
																&|r| {
																	if r.arguments.len() <= p {
																		r.arguments.resize(p + 1, String::new());
																	}
																	r.arguments[p].clone_from(&v);
																},
															);
														}>
															<option value="">{t!("Pick a column…")}</option>
															{columns
																.into_iter()
																.map(|(c, ct)| {
																	let text = format!("{c} ({ct})");
																	let me = c.clone();
																	view! {
																		<option
																			value=c
																			prop:selected=move || {
																				row_of(id).is_some_and(|r| r.arguments.get(p) == Some(&me))
																			}
																		>
																			{text}
																		</option>
																	}
																})
																.collect_view()}
														</select>
													</label>
												}
											})
											.collect_view()
									}}
									<Show when=move || target.with(Option::is_none) && predicates.with(|r| r.len() > 1)>
										<button
											class="ghost"
											on:click=move |_| {
												predicates.update(|r| r.retain(|r| r.id != id));
												edited();
											}
										>
											{t!("Leave out")}
										</button>
									</Show>
								</div>
							}
						}
					</For>
					<div class="inline-fields">
						<Show when=move || target.with(Option::is_none)>
							<button
								class="ghost"
								on:click=move |_| {
									predicates.update(|r| r.push(PredicateRow::new(fresh_id())));
									edited();
								}
							>
								{icon("plus")}
								{t!("Another predicate")}
							</button>
						</Show>
						<Show when=move || target.with(Option::is_some)>
							<button class="ghost" on:click=move |_| reset_form()>
								{t!("Back to a new policy")}
							</button>
						</Show>
					</div>
					<p class="hint">
						{t!(
							"The function returns a row for the rows someone may see or write (an inline table-valued function, WITH SCHEMABINDING for a schema-bound policy); create it in a query window first."
						)}
					</p>
				</fieldset>
			</Show>
		}
			.into_any()
	};

	view! {
		<div
			class="page-form login-page policy-page"
			role="form"
			aria-label=move || database.with_value(|d| policy_title(d))
		>
			<header class="page-head">
				<h2>{move || database.with_value(|d| policy_title(d))}</h2>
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
				Some(Ok(f)) => body(f),
			}}
			<footer class="page-actions">
				<button class="flat" on:click=move |_| load()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						if !can_change {
							return Some(
								view! { <p class="hint">{t!("Changing security policies needs an operator.")}</p> }.into_any(),
							);
						}
						if sent.get() {
							return Some(
								view! { <p class="hint">{t!("Running in a query window: Refresh to see the result.")}</p> }.into_any(),
							);
						}
						let problems = problems();
						if !problems.is_empty() {
							return Some(
								view! {
									<ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul>
								}
									.into_any(),
							);
						}
						pending()
							.map(|c| {
								view! {
									<div class="pending-change">
										<p>{t!("Pending: {0}", 0 = describe(&c))}</p>
										<button
											class="ghost"
											on:click=move |_| {
												action.set(None);
												reset_form();
											}
										>
											{t!("Discard")}
										</button>
									</div>
								}
									.into_any()
							})
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=move || script().is_none() || sent.get() on:click=move |_| to_window(true)>
						{t!("Apply")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
