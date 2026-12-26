//! Database Encryption (SSMS: Tasks → Manage Database Encryption), read-only: whether the database is encrypted with
//! transparent data encryption, the encryption key, the scan's progress, and the certificate in master that protects
//! the key, with its expiry and whether its private key was ever backed up (without one, the database's backups
//! can't be restored on another server). Turning TDE on or off and rotating keys are left to a query window.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::keys::{DatabaseEncryption, EncryptionKey};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_ui_kit::icon;

use crate::connection::use_link;

/// The page's heading (and tab title).
pub(crate) fn encryption_title(database: &str) -> String {
	t!("Database Encryption · {0}", 0 = database)
}

/// What `sys.dm_database_encryption_keys.encryption_state` means.
fn state_label(state: i32) -> &'static str {
	match state {
		1 => t!("Not encrypted"),
		2 => t!("Encrypting"),
		3 => t!("Encrypted"),
		4 => t!("Changing the key"),
		5 => t!("Decrypting"),
		6 => t!("Changing the protector"),
		_ => t!("No key"),
	}
}

#[component]
pub(crate) fn EncryptionView(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let form = RwSignal::new(None::<Result<DatabaseEncryption, String>>);
	let busy = RwSignal::new(false);
	let database = StoredValue::new(database);
	let load = move || {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		spawn_local(async move {
			let call = SecurityCall::DatabaseEncryption {
				connection,
				database: database.get_value(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::DatabaseEncryption(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(e)) => Ok(e),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();
	let heading = move || database.with_value(|d| encryption_title(d));
	view! {
		<div class="page-form login-page encryption-page" role="region" aria-label=heading>
			<header class="page-head">
				<h2>{heading}</h2>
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
				Some(Ok(e)) => details(e),
			}}
			<footer class="page-actions">
				<button
					class="flat"
					aria-busy=move || busy.get().then_some("true")
					on:click=move |_| {
						form.set(None);
						load();
					}
				>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
			</footer>
		</div>
	}
}

/// One `<dt>` / `<dd>` pair, left out when there is no value.
fn fact(label: &'static str, value: Option<String>) -> Option<impl IntoView> {
	value.map(|v| {
		view! {
			<dt>{label}</dt>
			<dd>{v}</dd>
		}
	})
}

fn yes_no(b: bool) -> String {
	(if b { t!("Yes") } else { t!("No") }).to_owned()
}

#[allow(
	clippy::needless_pass_by_value,
	reason = "built from a reply that is dropped afterwards"
)]
fn details(e: DatabaseEncryption) -> AnyView {
	let DatabaseEncryption {
		encrypted,
		details,
		key,
		protector,
		tempdb,
		azure,
	} = e;
	let in_progress = key.as_ref().is_some_and(EncryptionKey::in_progress);
	let progress = key.as_ref().filter(|_| in_progress).map(|k| {
		t!(
			"{0}: {1}% done. Refresh to follow it.",
			0 = state_label(k.state),
			1 = k.percent.clone().unwrap_or_else(|| "0".to_owned())
		)
	});
	// Azure keeps the protector itself (service-managed, or a key in Azure Key Vault).
	let azure_managed = azure && key.is_some() && protector.is_none();
	let unsaved = !azure
		&& protector
			.as_ref()
			.is_some_and(|p| p.kind == "certificate" && p.private_key_backup.is_none());
	let protector_expired = protector.as_ref().is_some_and(|p| p.expired);
	let protector_soon = protector.as_ref().is_some_and(|p| p.expires_soon);
	let no_key = details && key.is_none() && !tempdb;
	view! {
		{(!details)
			.then(|| {
				view! {
					<p class="hint">
						{t!(
							"SQL Server keeps the key's details from this connection (they need VIEW SERVER STATE, VIEW SERVER SECURITY STATE on SQL Server 2022 and later, or VIEW DATABASE STATE on Azure SQL Database): only whether the database is encrypted shows."
						)}
					</p>
				}
			})}
		{tempdb.then(|| view! { <p class="hint">{t!("tempdb is encrypted whenever any database on the server is.")}</p> })}
		{progress
			.map(|text| {
				view! {
					<p class="hint" role="status">
						{text}
					</p>
				}
			})}
		{no_key
			.then(|| {
				view! {
					<p class="empty">{t!("This database has no database encryption key: it isn't encrypted with TDE.")}</p>
				}
			})}
		{azure_managed
			.then(|| {
				view! {
					<p class="hint">
						{t!(
							"Azure manages the key's protector (service-managed, or a key in Azure Key Vault): it doesn't show here."
						)}
					</p>
				}
			})}
		{protector_expired
			.then(|| {
				view! {
					<p class="warning">
						{t!(
							"The certificate protecting the key has expired. TDE keeps working, but plan to protect the key with a new certificate."
						)}
					</p>
				}
			})}
		{protector_soon
			.then(|| {
				view! { <p class="warning">{t!("The certificate protecting the key expires within 30 days.")}</p> }
			})}
		{unsaved
			.then(|| {
				view! {
					<p class="warning">
						{t!(
							"No backup of the protecting certificate's private key was made on this server (BACKUP CERTIFICATE): without one, this database and its backups can't be restored on another server. A certificate restored here from a file may have one elsewhere."
						)}
					</p>
				}
			})}
		<fieldset class="card">
			<legend>{t!("Encryption")}</legend>
			<dl class="properties-list">
				<dt>{t!("Encrypted")}</dt>
				<dd>{yes_no(encrypted)}</dd>
				{key
					.map(|k| {
						let regenerated = k.regenerated.filter(|r| k.created.as_ref() != Some(r));
						let algorithm = match (k.algorithm, k.key_length) {
							(Some(a), Some(n)) => Some(format!("{a} {n}")),
							(a, _) => a,
						};
						view! {
							<dt>{t!("State")}</dt>
							<dd>{state_label(k.state)}</dd>
							{fact(t!("Encryption scan"), k.scan)}
							{fact(t!("Algorithm"), algorithm)}
							{fact(t!("Encrypted by"), k.encryptor_type)}
							{fact(t!("Thumbprint"), k.thumbprint)}
							{fact(t!("Created (UTC)"), k.created)}
							{fact(t!("Regenerated (UTC)"), regenerated)}
							{fact(t!("Turned on (UTC)"), k.set)}
							{fact(t!("Opened (UTC)"), k.opened)}
						}
					})}
			</dl>
		</fieldset>
		{protector
			.map(|p| {
				view! {
					<fieldset class="card">
						<legend>{t!("Protected by")}</legend>
						<dl class="properties-list">
							<dt>{t!("Name")}</dt>
							<dd>{format!("master.{}", p.name)}</dd>
							{fact(t!("Expires (UTC)"), p.expires)}
							{(p.kind == "certificate")
								.then(|| {
									view! {
										<dt>{t!("Private key backed up")}</dt>
										<dd>{p.private_key_backup.unwrap_or_else(|| t!("Not recorded").to_owned())}</dd>
									}
								})}
						</dl>
					</fieldset>
				}
			})}
	}
	.into_any()
}
