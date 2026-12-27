//! New Schema and Schema Properties (SSMS: Schema - New, Schema Properties → General): the name and the owner. SQL
//! Server has no rename for a schema, so an existing one changes only its owner. Save runs on the server; Open as
//! script shows the same statement.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::schemas::{SchemaChange, SchemaForm};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::schema::schema_script;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its fields in order")]
pub(crate) fn SchemaView(doc: u32, connection: ConnectionId, database: String, name: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let database = StoredValue::new(database);
	let target = RwSignal::new(name);
	let form = RwSignal::new(None::<Result<SchemaForm, String>>);
	let change = RwSignal::new(database.with_value(|d| SchemaChange::new_in(d)));
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	let touched = RwSignal::new(false);
	let edited = move || {
		touched.set(true);
		status.set(None);
	};
	let name_input = NodeRef::<leptos::html::Input>::new();
	let status_line = NodeRef::<leptos::html::Div>::new();

	let load = move || {
		let Some(name) = target.try_get_untracked() else { return };
		let database = database.get_value();
		let wanted = name.clone();
		spawn_local(async move {
			let call = SecurityCall::SchemaForm {
				connection,
				database: database.clone(),
				name,
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::SchemaForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) if f.schema.is_none() && wanted.is_some() => Err(t!(
					"There is no schema {0} (any more): it was dropped.",
					0 = wanted.unwrap_or_default()
				)),
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				let start = f.schema.as_ref().map_or_else(
					|| SchemaChange::new_in(&database),
					|s| SchemaChange::from_schema(&database, s),
				);
				let _ = change.try_set(start);
				let _ = touched.try_set(false);
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();
	Effect::new(move |done: Option<bool>| {
		if done == Some(true) || !target.with_untracked(Option::is_none) {
			return true;
		}
		name_input.get().is_some_and(|input| input.focus().is_ok())
	});

	let current = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.schema.clone()));
	let is_new = move || target.with(Option::is_none);
	let problems = move || -> Vec<String> {
		change
			.with(|c| c.problems(current().as_ref()))
			.iter()
			.map(|p| known(p))
			.collect()
	};
	let script = move || change.with(|c| schema_script(c, current().as_ref()).ok());
	let nothing_to_do = move || !is_new() && script().is_some_and(|s| s.is_empty());
	let blocked = move || !can_change || busy.get() || !problems().is_empty() || nothing_to_do();

	let to_window = move |_| {
		let Some(text) = script() else { return };
		crate::workspace::open_script(open, docs, connection, Some(database.get_value()), text);
	};
	let save = move |_| {
		touched.set(true);
		if blocked() {
			return;
		}
		let schema = change.with_untracked(|c| c.name.trim().to_owned());
		let question = if is_new() {
			t!("Create the schema {0}?", 0 = schema.clone())
		} else {
			t!(
				"Give the schema {0} another owner? The permissions granted on the schema itself are dropped.",
				0 = schema.clone()
			)
		};
		let action = if is_new() { t!("Create schema") } else { t!("Save") };
		crate::workspace::confirm_change(confirm, open, connection, &question, action, false, move || {
			busy.set(true);
			status.set(None);
			let c = change.get_untracked();
			let seen = current();
			let created = c.original.is_none();
			spawn_local(async move {
				let result = api
					.call(SecurityCall::SaveSchema {
						connection,
						change: c,
						seen,
					})
					.await;
				match result {
					Ok(_) => {
						let text = if created {
							t!("Schema {0} created.", 0 = schema.clone())
						} else {
							t!("Schema {0} saved.", 0 = schema.clone())
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						docs.show_schema(doc, &schema);
						if let Some(reload) = reload {
							reload.folder(connection, ssmw_domain::objects::ObjectKind::SchemasFolder);
						}
						// Busy until the page has the schema again (Create isn't pressed twice).
						if target.try_set(Some(schema)).is_none() {
							load();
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

	let fields = move |f: SchemaForm| {
		let SchemaForm {
			schema,
			owners,
			objects,
			grants,
		} = f;
		let loaded_owner = schema.as_ref().and_then(|s| s.owner.clone());
		// ALTER AUTHORIZATION drops the schema's own grants, and its modules' ownership chains change.
		let existing_schema = schema.is_some();
		let owner_moves =
			move || existing_schema && change.with(|c| c.owner_name().is_some_and(|o| Some(o) != loaded_owner.as_deref()));
		let fixed = schema.as_ref().is_some_and(|s| s.built_in);
		let existing = schema.is_some();
		let owner_list = format!("schema-owners-{doc}");
		let owner_id = owner_list.clone();
		view! {
			<Show when=move || fixed>
				<p class="hint">{t!("This schema comes with every database and isn't changed here.")}</p>
			</Show>
			<fieldset class="card" disabled=!can_change || fixed>
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Schema name")}
						<input
							node_ref=name_input
							autocomplete="off"
							spellcheck="false"
							readonly=existing
							aria-describedby=existing.then(|| format!("schema-name-hint-{doc}"))
							prop:value=move || change.with(|c| c.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.name = v);
								edited();
							}
						/>
					</label>
					<label>
						{t!("Owner")}
						<input
							autocomplete="off"
							spellcheck="false"
							list=owner_list
							placeholder=move || is_new().then_some(t!("You (empty)"))
							prop:value=move || change.with(|c| c.owner.clone().unwrap_or_default())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.owner = Some(v).filter(|v| !v.trim().is_empty()));
								edited();
							}
						/>
					</label>
				</div>
				{existing
					.then(|| {
						view! {
							<p class="hint" id=format!("schema-name-hint-{doc}")>
								{t!(
									"SQL Server can't rename a schema: create another and move its objects there (ALTER SCHEMA … TRANSFER)."
								)}
							</p>
						}
					})}
				<datalist id=owner_id>{owners.into_iter().map(|o| view! { <option value=o /> }).collect_view()}</datalist>
				<Show when=owner_moves.clone()>
					<p class="warning">
						{if grants == 0 {
							t!(
								"Under a new owner, modules in this schema may stop reaching the old owner's objects through ownership chaining."
							)
								.to_owned()
						} else {
							t!(
								"A new owner drops the {0} permissions granted on this schema, and modules in it may stop reaching the old owner's objects through ownership chaining.",
								0 = grants
							)
						}}
					</p>
				</Show>
			</fieldset>
			{(existing && !fixed)
				.then(|| {
					view! {
						<fieldset class="card">
							<legend>{t!("Contents")}</legend>
							<p>
								{if objects == 0 {
									t!("Empty: it can be deleted.").to_owned()
								} else {
									t!(
										"{0} objects, types or XML schema collections: deleting it needs them moved or dropped first.", 0 = objects
									)
								}}
							</p>
							{(objects > 0 && can_change)
								.then(|| {
									view! {
										<button
											class="flat"
											type="button"
											on:click=move |_| {
												if let Some(name) = target.get_untracked() {
													docs.open_move_objects(connection, database.get_value(), name, None);
												}
											}
										>
											{icon("layers")}
											{t!("Move to another schema…")}
										</button>
									}
								})}
						</fieldset>
					}
				})}
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page schema-page"
			role="form"
			aria-label=move || if is_new() { t!("New Schema") } else { t!("Schema Properties") }
		>
			<header class="page-head">
				<h2>
					{move || {
						let db = database.get_value();
						match target.get() {
							None => t!("New Schema · {0}", 0 = db),
							Some(n) => t!("Schema Properties · {0}.{1}", 0 = db, 1 = n),
						}
					}}
				</h2>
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
				Some(Ok(f)) => fields(f),
			}}
			<footer class="page-actions">
				<button class="flat" disabled=move || script().is_none_or(|s| s.is_empty()) on:click=to_window>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite" tabindex="-1" node_ref=status_line>
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing schemas needs an operator.")}</p> }.into_any());
						}
						let problems = problems();
						if form.with(|f| !matches!(f, Some(Ok(_)))) || !touched.get() || problems.is_empty() {
							return status
								.get()
								.map(|s| match s {
									Ok(text) => view! { <p class="success">{text}</p> }.into_any(),
									Err(text) => {
										view! {
											<p class="auth-error" role="alert">
												{text}
											</p>
										}
											.into_any()
									}
								});
						}
						Some(
							view! { <ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul> }
								.into_any(),
						)
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=blocked on:click=save>
						{move || if is_new() { t!("Create schema") } else { t!("Save") }}
					</button>
				</Show>
			</footer>
		</div>
	}
}
