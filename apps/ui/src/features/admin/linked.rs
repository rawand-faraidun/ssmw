//! New Linked Server and Linked Server Properties (SSMS: Server Objects → Linked Servers): how the remote server is
//! reached, how logins sign in there, and the server options. Saving runs on the server as a plain batch (remote
//! passwords never go through a query window); Open as script shows the statements with `<password>` in their place.
//! Test Connection and Delete are here too.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::linked::{
	LinkedLogin, LinkedOptions, LinkedServerChange, LinkedServerForm, LinkedTarget, LoginMapping,
};
use ssmw_domain::objects::ObjectKind;
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::linked::{default_options, linked_server_script};
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// A provider string to start from (technical, not translated). `yes` and `no` work with every version's provider;
/// `mandatory` and `optional` only from SQL Server 2025 on.
const PROVIDER_STRING_EXAMPLE: &str = "Encrypt=yes;TrustServerCertificate=no";

/// The page's heading (and tab title).
pub(crate) fn linked_title(name: Option<&str>) -> String {
	name.map_or_else(
		|| t!("New Linked Server").to_owned(),
		|n| t!("Linked Server Properties · {0}", 0 = n),
	)
}

/// A login mapping as edited (the password as typed, empty: keep the stored one).
#[derive(Debug, Clone, PartialEq, Default)]
struct MappingRow {
	id: u32,
	/// Empty: every other login.
	local: String,
	/// `own`, `remote`, `none`.
	how: String,
	user: String,
	password: String,
}

impl MappingRow {
	fn of(id: u32, l: &LinkedLogin) -> Self {
		let (how, user) = match &l.mapping {
			LoginMapping::OwnCredentials => ("own", String::new()),
			LoginMapping::Remote { user, .. } => ("remote", user.clone()),
			LoginMapping::NoContext => ("none", String::new()),
		};
		Self {
			id,
			local: l.local.clone().unwrap_or_default(),
			how: how.into(),
			user,
			password: String::new(),
		}
	}

	/// As a mapping; `real`: with the typed password (only to send), else a stand-in of its length.
	fn mapping(&self, real: bool) -> LinkedLogin {
		let mapping = match self.how.as_str() {
			"own" => LoginMapping::OwnCredentials,
			"remote" => LoginMapping::Remote {
				user: self.user.trim().to_owned(),
				password: (!self.password.is_empty()).then(|| {
					Secret(if real {
						self.password.clone()
					} else {
						"*".repeat(self.password.chars().count())
					})
				}),
			},
			_ => LoginMapping::NoContext,
		};
		LinkedLogin {
			local: (!self.local.is_empty()).then(|| self.local.clone()),
			mapping,
		}
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn LinkedServerView(doc: u32, connection: ConnectionId, name: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	});
	let server = StoredValue::new(server);
	let target = RwSignal::new(name);
	let form = RwSignal::new(None::<Result<LinkedServerForm, String>>);
	let new_name = RwSignal::new(String::new());
	let sql_server = RwSignal::new(true);
	let product = RwSignal::new(String::new());
	let provider = RwSignal::new("MSOLEDBSQL".to_owned());
	let data_source = RwSignal::new(String::new());
	let location = RwSignal::new(String::new());
	let provider_string = RwSignal::new(String::new());
	let catalog = RwSignal::new(String::new());
	let options = RwSignal::new(default_options());
	let timeouts = RwSignal::new(("0".to_owned(), "0".to_owned()));
	let mappings = RwSignal::new(Vec::<MappingRow>::new());
	let next_id = StoredValue::new(1_u32);
	let fresh_id = move || {
		let id = next_id.get_value();
		next_id.set_value(id + 1);
		id
	};
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let is_new = move || target.with(Option::is_none);
	let load = move || {
		let wanted = target.get_untracked();
		form.set(None);
		spawn_local(async move {
			let call = ServerCall::LinkedServerForm {
				connection,
				name: wanted.clone(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::LinkedServerForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) if f.server.is_none() && wanted.is_some() => Err(t!(
					"There is no linked server {0} (any more): it was dropped.",
					0 = wanted.unwrap_or_default()
				)),
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				if let Some(s) = &f.server {
					let _ = new_name.try_set(s.name.clone());
					let _ = options.try_set(s.options.clone());
					let _ = timeouts.try_set((
						s.options.connect_timeout.to_string(),
						s.options.query_timeout.to_string(),
					));
					let rows = s.logins.iter().map(|l| MappingRow::of(fresh_id(), l)).collect();
					let _ = mappings.try_set(rows);
				} else {
					// A new one: nobody signs in there until a mapping says so (SSMS lets every login in as itself).
					let _ = mappings.try_set(Vec::new());
					let promote = f.can_promote;
					let _ = options.try_update(|o| o.promotion = promote);
					if let Some(first) = f.providers.first() {
						let _ = provider.try_set(first.clone());
					}
				}
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();
	let current = move || {
		form.with(|f| match f {
			Some(Ok(f)) => f.server.clone(),
			_ => None,
		})
	};
	// The change; `real`: with the typed secrets (only when sending).
	let change = move |real: bool| -> LinkedServerChange {
		let (connect, query) = timeouts.get();
		let mut opts: LinkedOptions = options.get();
		opts.connect_timeout = connect.trim().parse().unwrap_or(-1);
		opts.query_timeout = query.trim().parse().unwrap_or(-1);
		let text = |s: RwSignal<String>| Some(s.get().trim().to_owned()).filter(|t| !t.is_empty());
		let targets = is_new().then(|| {
			if sql_server.get() {
				LinkedTarget::SqlServer
			} else {
				let typed = provider_string.get();
				LinkedTarget::Provider {
					product: product.get().trim().to_owned(),
					provider: provider.get(),
					data_source: data_source.get().trim().to_owned(),
					location: text(location),
					provider_string: (!typed.trim().is_empty()).then(|| {
						Secret(if real {
							typed.clone()
						} else {
							"*".repeat(typed.chars().count())
						})
					}),
					catalog: text(catalog),
				}
			}
		});
		LinkedServerChange {
			original: target.get(),
			name: new_name.get().trim().to_owned(),
			target: targets,
			options: opts,
			logins: mappings.with(|m| m.iter().map(|r| r.mapping(real)).collect()),
		}
	};
	let problems = move || change(false).problems();
	let script = move || {
		if !problems().is_empty() {
			return None;
		}
		linked_server_script(&change(false), current().as_ref(), false)
			.ok()
			.filter(|s| !s.is_empty())
	};
	let to_window = move |_| {
		if let Some(text) = script() {
			docs.open_query(connection, server.get_value(), Some("master".into()), Some(text));
		}
	};
	let save = move |_| {
		if script().is_none() {
			return;
		}
		let name = new_name.get_untracked().trim().to_owned();
		let question = if is_new() {
			t!("Add the linked server {0}?", 0 = name.clone())
		} else {
			t!("Change the linked server {0}?", 0 = name.clone())
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Save"), false, move || {
			busy.set(true);
			status.set(None);
			let c = change(true);
			let seen = current();
			let created = c.original.is_none();
			spawn_local(async move {
				match api
					.call(ServerCall::SaveLinkedServer {
						connection,
						change: Box::new(c),
						seen: seen.map(Box::new),
					})
					.await
				{
					Ok(_) => {
						let text = if created {
							t!("Linked server {0} added.", 0 = name.clone())
						} else {
							t!("Linked server {0} saved.", 0 = name.clone())
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						if created {
							let _ = target.try_set(Some(name.clone()));
							docs.show_linked_server(doc, &name);
						}
						if let Some(reload) = reload {
							reload.folder(connection, ObjectKind::LinkedServersFolder);
						}
						let _ = provider_string.try_set(String::new());
						load();
					}
					Err(e) => {
						let _ = status.try_set(Some(Err(e.message)));
						let _ = busy.try_set(false);
					}
				}
			});
		});
	};
	let test = move |_| {
		let Some(name) = target.get_untracked() else { return };
		busy.set(true);
		status.set(None);
		spawn_local(async move {
			let result = api
				.call(ServerCall::TestLinkedServer {
					connection,
					name: name.clone(),
				})
				.await;
			let _ = status.try_set(Some(match result {
				Ok(_) => Ok(t!("{0} answered.", 0 = name)),
				Err(e) => Err(e.message),
			}));
			let _ = busy.try_set(false);
		});
	};
	let drop = move |_| {
		let Some(name) = target.get_untracked() else { return };
		let question = t!(
			"Delete the linked server {0} and its login mappings? Queries and procedures that use it stop working.",
			0 = name.clone()
		);
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Delete"), true, move || {
			busy.set(true);
			spawn_local(async move {
				match api
					.call(ServerCall::DropLinkedServer {
						connection,
						name: name.clone(),
					})
					.await
				{
					Ok(_) => {
						crate::notices::tell(
							crate::notices::Kind::Ok,
							&t!("Linked server {0} deleted.", 0 = name),
							"",
						);
						if let Some(reload) = reload {
							reload.folder(connection, ObjectKind::LinkedServersFolder);
						}
						docs.close(doc);
					}
					Err(e) => {
						let _ = status.try_set(Some(Err(e.message)));
						let _ = busy.try_set(false);
					}
				}
			});
		});
	};

	let check = move |label: &'static str, get: fn(&LinkedOptions) -> bool, set: fn(&mut LinkedOptions, bool)| {
		view! {
			<label class="check">
				<input
					type="checkbox"
					disabled=!can_change
					prop:checked=move || options.with(get)
					on:change=move |ev| {
						let on = event_target_checked(&ev);
						options.update(|o| set(o, on));
					}
				/>
				{label}
			</label>
		}
	};
	let text_field = move |label: &'static str, signal: RwSignal<String>| {
		view! {
			<label>
				{label}
				<input
					disabled=!can_change
					prop:value=move || signal.get()
					on:input=move |ev| signal.set(event_target_value(&ev))
				/>
			</label>
		}
	};

	let body = move |f: LinkedServerForm| {
		let existing = f.server.clone();
		let providers = f.providers.clone();
		let logins = StoredValue::new(f.logins.clone());
		// Mappings change with ALTER ANY LOGIN too.
		let can_map = can_change && f.can_map;
		let update = move |id: u32, change: &dyn Fn(&mut MappingRow)| {
			mappings.update(|m| {
				if let Some(row) = m.iter_mut().find(|r| r.id == id) {
					change(row);
				}
			});
		};
		view! {
			{(!f.can_alter)
				.then(|| view! { <p class="hint">{t!("Changing linked servers needs ALTER ANY LINKED SERVER.")}</p> })}
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				{match existing {
					Some(s) => {
						view! {
							<dl class="properties-list">
								<dt>{t!("Name")}</dt>
								<dd>{s.name.clone()}</dd>
								<dt>{t!("Product")}</dt>
								<dd>{s.product.clone()}</dd>
								<dt>{t!("Provider")}</dt>
								<dd>{s.provider.clone()}</dd>
								{s
									.data_source
									.clone()
									.map(|d| {
										view! {
											<dt>{t!("Data source")}</dt>
											<dd class="mono">{d}</dd>
										}
									})}
								{s
									.catalog
									.clone()
									.map(|c| {
										view! {
											<dt>{t!("Catalog")}</dt>
											<dd>{c}</dd>
										}
									})}
								{s
									.provider_string
									.clone()
									.map(|p| {
										view! {
											<dt>{t!("Provider string")}</dt>
											<dd class="mono">{p}</dd>
										}
									})}
								{s
									.provider_string_hidden
									.then(|| {
										view! {
											<dt>{t!("Provider string")}</dt>
											<dd>{t!("(holds a password: not shown)")}</dd>
										}
									})}
							</dl>
							<p class="hint">{t!("How it is reached doesn't change here: delete it and add it again.")}</p>
						}
							.into_any()
					}
					None => {
						view! {
							<div class="form-grid">
								{text_field(t!("Linked server"), new_name)} <label class="check">
									<input
										type="radio"
										name=format!("linked-kind-{doc}")
										prop:checked=move || sql_server.get()
										on:change=move |_| sql_server.set(true)
									/>
									{t!("SQL Server (the name is its network name)")}
								</label> <label class="check">
									<input
										type="radio"
										name=format!("linked-kind-{doc}")
										prop:checked=move || !sql_server.get()
										on:change=move |_| sql_server.set(false)
									/>
									{t!("Through a provider")}
								</label>
							</div>
							<Show when=move || !sql_server.get()>
								<div class="form-grid">
									<label>
										{t!("Provider")}
										<select on:change=move |ev| {
											provider.set(event_target_value(&ev));
										}>
											{providers
												.iter()
												.map(|p| {
													let me = p.clone();
													view! {
														<option value=p.clone() prop:selected=move || provider.with(|v| *v == me)>
															{p.clone()}
														</option>
													}
												})
												.collect_view()}
										</select>
									</label>
									{text_field(t!("Product name"), product)}
									{text_field(t!("Data source (the remote server)"), data_source)}
									{text_field(t!("Location"), location)}
									{text_field(t!("Catalog (database)"), catalog)}
									<label>
										{t!("Provider string")}
										<input
											type="password"
											autocomplete="off"
											placeholder=PROVIDER_STRING_EXAMPLE
											prop:value=move || provider_string.get()
											on:input=move |ev| provider_string.set(event_target_value(&ev))
										/>
									</label>
								</div>
								<p class="hint">
									{t!(
										"SQL Server 2025's provider encrypts by default: a server without a trusted certificate needs TrustServerCertificate=yes (or Encrypt=no) in the provider string."
									)}
								</p>
							</Show>
							{f
								.linux
								.then(|| {
									view! {
										<p class="hint">
											{t!("On Linux, linked servers reach other SQL Servers only, with SQL Server logins.")}
										</p>
									}
								})}
						}
							.into_any()
					}
				}}
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Security")}</legend>
				{(!f.can_map).then(|| view! { <p class="hint">{t!("Changing login mappings needs ALTER ANY LOGIN.")}</p> })}
				<p class="hint">
					{t!(
						"Each mapping says how a local login signs in there; logins without one (and no mapping for every other login) can't use it."
					)}
				</p>
				<For each=move || mappings.get() key=|r| r.id let(row)>
					{
						let id = row.id;
						let get = move |f: fn(&MappingRow) -> String| {
							mappings.with(|m| m.iter().find(|r| r.id == id).map(f).unwrap_or_default())
						};
						let stored = !row.user.is_empty() && !is_new();
						view! {
							<div class="form-grid predicate" role="group" aria-label=t!("Mapping")>
								<label>
									{t!("Local login")}
									<select
										disabled=!can_map
										on:change=move |ev| {
											let v = event_target_value(&ev);
											update(id, &|r| r.local.clone_from(&v));
										}
									>
										<option value="" prop:selected=move || get(|r| r.local.clone()).is_empty()>
											{t!("Every other login")}
										</option>
										{logins
											.with_value(|all| {
												all
													.iter()
													.map(|l| {
														let me = l.clone();
														view! {
															<option value=l.clone() prop:selected=move || get(|r| r.local.clone()) == me>
																{l.clone()}
															</option>
														}
													})
													.collect_view()
											})}
									</select>
								</label>
								<label>
									{t!("Signs in")}
									<select
										disabled=!can_map
										on:change=move |ev| {
											let v = event_target_value(&ev);
											update(id, &|r| r.how.clone_from(&v));
										}
									>
										{[
											("own", t!("As itself")),
											("remote", t!("As a remote login")),
											("none", t!("Without a security context")),
										]
											.into_iter()
											.map(|(k, label)| {
												view! {
													<option value=k prop:selected=move || get(|r| r.how.clone()) == k>
														{label}
													</option>
												}
											})
											.collect_view()}
									</select>
								</label>
								<Show when=move || get(|r| r.how.clone()) == "remote">
									<label>
										{t!("Remote login")}
										<input
											disabled=!can_map
											prop:value=move || get(|r| r.user.clone())
											on:input=move |ev| {
												let v = event_target_value(&ev);
												update(id, &|r| r.user.clone_from(&v));
											}
										/>
									</label>
									<label>
										{t!("Remote password")}
										<input
											type="password"
											autocomplete="new-password"
											disabled=!can_map
											placeholder=if stored { t!("(kept)") } else { "" }
											prop:value=move || get(|r| r.password.clone())
											on:input=move |ev| {
												let v = event_target_value(&ev);
												update(id, &|r| r.password.clone_from(&v));
											}
										/>
									</label>
								</Show>
								<Show when=move || can_map>
									<button class="ghost" on:click=move |_| mappings.update(|m| m.retain(|r| r.id != id))>
										{t!("Remove")}
									</button>
								</Show>
							</div>
						}
					}
				</For>
				<Show when=move || can_map>
					<button
						class="ghost"
						on:click=move |_| {
							mappings
								.update(|m| {
									m.push(MappingRow {
										id: fresh_id(),
										how: "own".into(),
										..MappingRow::default()
									});
								});
						}
					>
						{icon("plus")}
						{t!("Add a mapping")}
					</button>
				</Show>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Server options")}</legend>
				<div class="checks role-checks">
					{check(t!("Data access (queries)"), |o| o.data_access, |o, v| o.data_access = v)}
					{check(t!("RPC (calls from there)"), |o| o.rpc, |o, v| o.rpc = v)}
					{check(t!("RPC out (EXEC … AT)"), |o| o.rpc_out, |o, v| o.rpc_out = v)}
					{check(t!("Collation compatible"), |o| o.collation_compatible, |o, v| o.collation_compatible = v)}
					{check(t!("Use remote collation"), |o| o.use_remote_collation, |o, v| o.use_remote_collation = v)}
					{check(t!("Lazy schema validation"), |o| o.lazy_schema_validation, |o, v| o.lazy_schema_validation = v)}
					{if f.can_promote {
						check(t!("Promote remote calls to distributed transactions"), |o| o.promotion, |o, v| o.promotion = v)
							.into_any()
					} else {
						view! {
							<label class="check">
								<input type="checkbox" disabled=true />
								{t!("Promote remote calls to distributed transactions")}
							</label>
						}
							.into_any()
					}}
				</div>
				{(!f.can_promote)
					.then(|| {
						view! {
							<p class="hint">
								{t!("SQL Server 2017 for Linux doesn't promote remote calls to distributed transactions.")}
							</p>
						}
					})}
				<div class="form-grid">
					<label>
						{t!("Connect timeout (seconds; 0: the server's)")}
						<input
							class="number"
							inputmode="numeric"
							disabled=!can_change
							prop:value=move || timeouts.with(|t| t.0.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								timeouts.update(|t| t.0 = v);
							}
						/>
					</label>
					<label>
						{t!("Query timeout (seconds; 0: the server's)")}
						<input
							class="number"
							inputmode="numeric"
							disabled=!can_change
							prop:value=move || timeouts.with(|t| t.1.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								timeouts.update(|t| t.1 = v);
							}
						/>
					</label>
					<label>
						{t!("Collation name")}
						<input
							disabled=!can_change
							prop:value=move || options.with(|o| o.collation_name.clone().unwrap_or_default())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								options.update(|o| o.collation_name = (!v.trim().is_empty()).then(|| v.trim().to_owned()));
							}
						/>
					</label>
				</div>
			</fieldset>
		}
			.into_any()
	};

	view! {
		<div class="page-form login-page linked-page" role="form" aria-label=move || linked_title(target.get().as_deref())>
			<header class="page-head">
				<h2>{move || linked_title(target.get().as_deref())}</h2>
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
				<button class="flat" disabled=move || script().is_none() on:click=to_window>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<Show when=move || !is_new() && can_change>
					<button class="flat" disabled=move || busy.get() on:click=test>
						{icon("plug-zap")}
						{t!("Test connection")}
					</button>
					<Show when=move || can_change>
						<button class="flat" disabled=move || busy.get() on:click=drop>
							{icon("trash-2")}
							{t!("Delete…")}
						</button>
					</Show>
				</Show>
				<div class="page-status" aria-live="polite">
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing linked servers needs an operator.")}</p> }.into_any());
						}
						let problems = problems();
						if !problems.is_empty() && form.with(|f| matches!(f, Some(Ok(_)))) {
							return Some(
								view! {
									<ul class="problems">
										{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
									</ul>
								}
									.into_any(),
							);
						}
						status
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
							})
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=move || script().is_none() || busy.get() on:click=save>
						{move || if is_new() { t!("Add linked server") } else { t!("Save") }}
					</button>
				</Show>
			</footer>
		</div>
	}
}
