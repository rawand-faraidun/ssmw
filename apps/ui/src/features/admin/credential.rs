//! New Credential and Credential Properties (SSMS: Security → Credentials): name, identity, secret and, for a new
//! server credential, a cryptographic provider. SQL Server never gives a secret back, so an existing credential
//! keeps its own unless a new one is typed; and since `ALTER CREDENTIAL` without a secret erases the stored one, a new
//! identity alone needs that confirmed. Save runs on the server as a plain batch; Open as script shows the statement
//! with the secret left out.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_domain::credential::{CredentialChange, CredentialDetails, CredentialForm};
use ssmw_domain::identity::{Permission, Role};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::credential::credential_change_statement;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// Identities SQL Server knows for backups to URL and Azure (server credentials).
const IDENTITIES: [&str; 3] = ["SHARED ACCESS SIGNATURE", "S3 Access Key", "Managed Identity"];
/// Identities of database scoped credentials (external data sources, Azure SQL Database's own).
const SCOPED_IDENTITIES: [&str; 4] = [
	"SHARED ACCESS SIGNATURE",
	"S3 Access Key",
	"Managed Identity",
	"User Identity",
];

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its fields in order")]
pub(crate) fn CredentialView(
	doc: u32,
	connection: ConnectionId,
	database: Option<String>,
	name: Option<String>,
) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let database = StoredValue::new(database);
	let target = RwSignal::new(name);
	let form = RwSignal::new(None::<Result<CredentialForm, String>>);
	let change = RwSignal::new(CredentialChange {
		database: database.get_value(),
		..CredentialChange::default()
	});
	// The secret stays in these two until Save; the change holds it only while being checked or sent.
	let (secret, again) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
	let new_secret = RwSignal::new(false);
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
		let wanted = name.clone();
		spawn_local(async move {
			let call = SecurityCall::CredentialForm {
				connection,
				database: database.get_value(),
				name,
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::CredentialForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) if f.credential.is_none() && wanted.is_some() => Err(t!(
					"There is no credential {0} (any more): it was dropped.",
					0 = wanted.unwrap_or_default()
				)),
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				let start = f.credential.as_ref().map_or_else(
					|| CredentialChange {
						database: database.get_value(),
						..CredentialChange::default()
					},
					|c| CredentialChange::from_details(database.get_value().as_deref(), c),
				);
				let _ = change.try_set(start);
				let _ = secret.try_set(String::new());
				let _ = again.try_set(String::new());
				let _ = new_secret.try_set(false);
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

	let loaded = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).cloned());
	let current = move || loaded().and_then(|f| f.credential);
	let is_new = move || target.with(Option::is_none);
	// A new credential's secret goes when typed; an existing one's only when "New secret" is ticked.
	let gives_secret = move || {
		if is_new() {
			secret.with(|s| !s.is_empty())
		} else {
			new_secret.get()
		}
	};
	// The change as the checks and the script see it: a stand-in of the secret's length, not copies of it.
	let shaped = move || {
		let mut c = change.get();
		let length = secret.with(|s| s.encode_utf16().count());
		c.secret = gives_secret().then(|| Secret("x".repeat(length)));
		c
	};
	// The change with the typed secret: made only to send it.
	let typed = move || {
		let mut c = change.get_untracked();
		c.secret = gives_secret().then(|| Secret(secret.get_untracked()));
		c
	};
	let identity_moves =
		move || current().is_some_and(|c| change.with(|ch| ch.identity != c.identity)) && !gives_secret();
	let problems = move || -> Vec<String> {
		let mut out: Vec<String> = shaped().problems(current().as_ref()).iter().map(|p| known(p)).collect();
		if gives_secret() && secret.with(|s| s.chars().any(char::is_control)) {
			out.push(known(
				"The secret is at most 4,000 characters, without control characters.",
			));
		}
		if gives_secret() && secret.with(|s| again.with(|a| s != a)) {
			out.push(t!("The secrets don't match.").to_owned());
		}
		out.dedup();
		out
	};
	let script = move || credential_change_statement(&shaped(), current().as_ref(), false).ok();
	let nothing_to_do = move || !is_new() && script().is_some_and(|s| s.is_empty());
	let blocked = move || !can_change || busy.get() || !problems().is_empty() || nothing_to_do();

	let to_window = move |_| {
		let Some(text) = script() else { return };
		crate::workspace::open_script(open, docs, connection, database.get_value(), text);
	};
	let save = move |_| {
		touched.set(true);
		if blocked() {
			return;
		}
		let credential = change.with_untracked(|c| c.name.trim().to_owned());
		// Erasing a secret can't be undone: always asked.
		let erasing = !is_new() && change.with_untracked(|c| c.erase_secret) && !gives_secret();
		let question = if is_new() {
			t!("Create the credential {0}?", 0 = credential.clone())
		} else if erasing {
			t!(
				"Change the credential {0}? Its stored secret is erased: whatever uses it can't sign in with it any more.",
				0 = credential.clone()
			)
		} else {
			t!("Change the credential {0}?", 0 = credential.clone())
		};
		let action = if is_new() { t!("Create credential") } else { t!("Save") };
		crate::workspace::confirm_change(confirm, open, connection, &question, action, erasing, move || {
			busy.set(true);
			status.set(None);
			let c = typed();
			let seen = current();
			let created = c.original.is_none();
			spawn_local(async move {
				let result = api
					.call(SecurityCall::SaveCredential {
						connection,
						change: c,
						seen,
					})
					.await;
				match result {
					Ok(_) => {
						let text = if created {
							t!("Credential {0} created.", 0 = credential.clone())
						} else {
							t!("Credential {0} saved.", 0 = credential.clone())
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						docs.show_credential(doc, &credential);
						if let Some(reload) = reload {
							let folder = if database.with_value(Option::is_some) {
								ssmw_domain::objects::ObjectKind::ScopedCredentialsFolder
							} else {
								ssmw_domain::objects::ObjectKind::CredentialsFolder
							};
							reload.folder(connection, folder);
						}
						// Busy until the page has the credential again (Create isn't pressed twice).
						if target.try_set(Some(credential)).is_none() {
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

	let secret_fields = move || {
		view! {
			<label>
				{t!("Secret")}
				<input
					type="password"
					autocomplete="new-password"
					prop:value=move || secret.get()
					on:input=move |ev| {
						secret.set(event_target_value(&ev));
						edited();
					}
				/>
			</label>
			<label>
				{t!("Confirm secret")}
				<input
					type="password"
					autocomplete="new-password"
					prop:value=move || again.get()
					on:input=move |ev| {
						again.set(event_target_value(&ev));
						edited();
					}
				/>
			</label>
		}
	};

	// A template the operator finishes (the password isn't SSMW's to pick), in a query window on the database.
	let master_key_script = move || {
		crate::workspace::open_script(
			open,
			docs,
			connection,
			database.get_value(),
			"-- What you type here is kept like any query: in this window's draft and in the query history.\nCREATE MASTER KEY \
			 ENCRYPTION BY PASSWORD = <strong password>;\n-- Then back it up: BACKUP MASTER KEY TO FILE = \
			 N'…' ENCRYPTION BY PASSWORD = <another password>;\n"
				.to_owned(),
		);
	};
	let fields = move |f: CredentialForm| {
		let CredentialForm {
			credential,
			providers,
			logins,
			proxies,
			sources,
			master_key,
			makes_master_key,
			sees_all,
		} = f;
		let scoped = database.with_value(Option::is_some);
		// SQL Server needs the database's master key for a scoped credential (Azure SQL Database makes it itself).
		let needs_master_key = scoped && !master_key && !makes_master_key && credential.is_none();
		let existing = credential.is_some();
		let system = credential.as_ref().is_some_and(CredentialDetails::is_system);
		let url_named = credential
			.as_ref()
			.is_some_and(|c| c.name.starts_with("https://") || c.name.starts_with("s3://"));
		let identity_list = format!("credential-identities-{doc}");
		let identity_id = identity_list.clone();
		let has_providers = !providers.is_empty() && !existing && database.with_value(Option::is_none);
		view! {
			<Show when=move || system>
				<p class="hint">{t!("This credential is SQL Server's own and isn't changed here.")}</p>
			</Show>
			{(scoped && !sees_all)
				.then(|| {
					view! { <p class="hint">{t!("Without CONTROL on the database, its scoped credentials don't show.")}</p> }
				})}
			{needs_master_key
				.then(|| {
					view! {
						<div class="warning">
							<p>
								{t!(
									"This database has no master key, which SQL Server needs to keep a database scoped credential's secret: create one first."
								)}
							</p>
							<button class="flat" on:click=move |_| master_key_script()>
								{icon("file-code")}
								{t!("Script a master key")}
							</button>
						</div>
					}
				})}
			{scoped
				.then(|| {
					view! {
						<p class="hint">{t!("Backups to URL sign in with server credentials, not database scoped ones.")}</p>
					}
				})}
			<fieldset class="card" disabled=!can_change || system>
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Credential name")}
						<input
							node_ref=name_input
							autocomplete="off"
							spellcheck="false"
							readonly=existing
							prop:value=move || change.with(|c| c.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.name = v);
								edited();
							}
						/>
					</label>
					<label>
						{t!("Identity")}
						<input
							autocomplete="off"
							spellcheck="false"
							list=identity_list
							prop:value=move || change.with(|c| c.identity.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								change.update(|c| c.identity = v);
								edited();
							}
						/>
					</label>
					{(!existing).then(secret_fields)}
					{has_providers
						.then(|| {
							view! {
								<label>
									{t!("Cryptographic provider")}
									<select on:change=move |ev| {
										let v = event_target_value(&ev);
										change.update(|c| c.provider = Some(v).filter(|v| !v.is_empty()));
										edited();
									}>
										<option value="">{t!("None")}</option>
										{providers
											.into_iter()
											.map(|p| {
												let shown = p.clone();
												view! { <option value=p>{shown}</option> }
											})
											.collect_view()}
									</select>
								</label>
							}
						})}
				</div>
				<datalist id=identity_id>
					{if scoped { SCOPED_IDENTITIES.as_slice() } else { IDENTITIES.as_slice() }
						.iter()
						.map(|i| view! { <option value=*i /> })
						.collect_view()}
				</datalist>
				{existing
					.then(|| {
						view! {
							<label class="check">
								<input
									type="checkbox"
									prop:checked=move || new_secret.get()
									on:change=move |ev| {
										new_secret.set(event_target_checked(&ev));
										edited();
									}
								/>
								{t!("Give a new secret")}
							</label>
							<Show when=move || new_secret.get()>
								<div class="form-grid">{secret_fields()}</div>
							</Show>
							<p class="hint">{t!("SQL Server never shows a stored secret; it stays unless you give a new one.")}</p>
							<Show when=identity_moves>
								<label class="check warning">
									<input
										type="checkbox"
										prop:checked=move || change.with(|c| c.erase_secret)
										on:change=move |ev| {
											let on = event_target_checked(&ev);
											change.update(|c| c.erase_secret = on);
											edited();
										}
									/>
									{t!("A new identity without a new secret erases the stored secret: erase it")}
								</label>
							</Show>
						}
					})}
			</fieldset>
			{credential
				.map(|c| {
					let dates = view! {
						<dt>{t!("Created")}</dt>
						<dd>{c.created}</dd>
						<dt>{t!("Changed")}</dt>
						<dd>{c.modified}</dd>
					};
					if scoped {
						return view! {
							<fieldset class="card">
								<legend>{t!("Used by")}</legend>
								<dl class="properties-list">
									{dates} <dt>{t!("External data sources and models")}</dt>
									<dd>{if sources.is_empty() { t!("None").to_owned() } else { sources.join(", ") }}</dd>
								</dl>
								{(!sources.is_empty())
									.then(|| {
										view! {
											<p class="hint">
												{t!(
													"External data sources and models using it keep it from being deleted: drop or change them first."
												)}
											</p>
										}
									})}
							</fieldset>
						}
							.into_any();
					}
					view! {
						<fieldset class="card">
							<legend>{t!("Used by")}</legend>
							{(!sees_all)
								.then(|| {
									view! {
										<p class="hint">{t!("Without VIEW ANY DEFINITION, logins mapped to it may not all show.")}</p>
									}
								})}
							<dl class="properties-list">
								{dates}
								{c
									.provider
									.map(|p| {
										view! {
											<dt>{t!("Cryptographic provider")}</dt>
											<dd>
												<bdi dir="ltr">{p}</bdi>
											</dd>
										}
									})} <dt>{t!("Logins")}</dt>
								<dd>{if logins.is_empty() { t!("None").to_owned() } else { logins.join(", ") }}</dd>
								<dt>{t!("Agent proxies")}</dt>
								<dd>
									{match &proxies {
										None => t!("Couldn't read msdb.").to_owned(),
										Some(p) if p.is_empty() => t!("None").to_owned(),
										Some(p) => p.join(", "),
									}}
								</dd>
							</dl>
							{(!logins.is_empty())
								.then(|| {
									view! {
										<p class="hint">
											{t!("Logins mapped to it keep it from being deleted: map them off it on their Login page first.")}
										</p>
									}
								})}
							{proxies
								.as_ref()
								.is_some_and(|p| !p.is_empty())
								.then(|| {
									view! { <p class="warning">{t!("Deleting it stops the Agent proxies above from working.")}</p> }
								})}
							{url_named
								.then(|| {
									view! {
										<p class="hint">{t!("Backups to this URL sign in with this credential: without it they fail.")}</p>
									}
								})}
						</fieldset>
					}
						.into_any()
				})}
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page credential-page"
			role="form"
			aria-label=move || match (is_new(), database.with_value(Option::is_some)) {
				(true, false) => t!("New Credential"),
				(true, true) => t!("New Database Scoped Credential"),
				(false, _) => t!("Credential Properties"),
			}
		>
			<header class="page-head">
				<h2>
					{move || match (database.get_value(), target.get()) {
						(None, None) => t!("New Credential").to_owned(),
						(Some(d), None) => t!("New Database Scoped Credential · {0}", 0 = d),
						(None, Some(n)) => t!("Credential Properties · {0}", 0 = n),
						(Some(d), Some(n)) => t!("Credential Properties · {0}.{1}", 0 = d, 1 = n),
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
							return Some(view! { <p class="hint">{t!("Changing credentials needs an operator.")}</p> }.into_any());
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
						{move || if is_new() { t!("Create credential") } else { t!("Save") }}
					</button>
				</Show>
			</footer>
		</div>
	}
}
