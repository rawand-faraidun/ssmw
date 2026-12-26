//! Certificate, Asymmetric Key and Symmetric Key Properties (SSMS: a database's Security → Certificates / Keys),
//! read-only: owner, algorithm, thumbprint, how the private key is kept, a certificate's subject and validity, what
//! encrypts a symmetric key. Expired certificates and certificates' private keys with no backup recorded are pointed
//! out. Nothing secret is read.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::keys::{KeyDetails, KeyKind, KeyProperties};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_ui_kit::icon;

use crate::connection::use_link;

/// The page's heading (and tab title) for a key in `database`.
pub(crate) fn key_title(kind: KeyKind, database: &str, name: &str) -> String {
	match kind {
		KeyKind::Certificate => t!("Certificate Properties · {0}.{1}", 0 = database, 1 = name),
		KeyKind::AsymmetricKey => t!("Asymmetric Key Properties · {0}.{1}", 0 = database, 1 = name),
		KeyKind::SymmetricKey => t!("Symmetric Key Properties · {0}.{1}", 0 = database, 1 = name),
	}
}

#[component]
pub(crate) fn KeyView(connection: ConnectionId, database: String, kind: KeyKind, name: String) -> impl IntoView {
	let api = use_link();
	let form = RwSignal::new(None::<Result<KeyProperties, String>>);
	let busy = RwSignal::new(false);
	let target = StoredValue::new((database, name));
	let load = move || {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		let (database, name) = target.get_value();
		spawn_local(async move {
			let wanted = name.clone();
			let call = SecurityCall::KeyProperties {
				connection,
				database,
				kind,
				name,
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::KeyProperties(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(p)) if p.key.is_none() && p.sees_all => Err(match kind {
					KeyKind::Certificate => t!("There is no certificate {0} (any more): it was dropped.", 0 = wanted),
					KeyKind::AsymmetricKey => {
						t!("There is no asymmetric key {0} (any more): it was dropped.", 0 = wanted)
					}
					KeyKind::SymmetricKey => t!("There is no symmetric key {0} (any more): it was dropped.", 0 = wanted),
				}),
				Ok(Ok(p)) if p.key.is_none() => Err(t!(
					"{0} doesn't show: it may have been dropped, or this connection may not see it (VIEW DEFINITION).",
					0 = wanted
				)),
				Ok(Ok(p)) => Ok(p),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();
	let heading = move || target.with_value(|(d, n)| key_title(kind, d, n));
	view! {
		<div class="page-form login-page key-page" role="region" aria-label=heading>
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
				Some(Ok(p)) => details(kind, p),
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

fn details(kind: KeyKind, p: KeyProperties) -> AnyView {
	let Some(key) = p.key else {
		return ().into_any();
	};
	let unsaved = p.backups && key.private_key_unsaved();
	// The database's master key matters to keys it protects.
	let by_master_key = key.private_key.as_deref() == Some("ENCRYPTED_BY_MASTER_KEY")
		|| key.encrypted_by.iter().any(|e| e.how.contains("MASTER KEY"));
	let KeyDetails {
		owner,
		algorithm,
		key_length,
		thumbprint,
		private_key,
		provider,
		created,
		modified,
		subject,
		issuer,
		serial,
		starts,
		expires,
		expired,
		expires_soon,
		not_yet_valid,
		private_key_backup,
		begin_dialog,
		key_guid,
		encrypted_by,
		..
	} = key;
	let yes_no = |b: bool| (if b { t!("Yes") } else { t!("No") }).to_owned();
	let master_key = match p.master_key {
		_ if !by_master_key => None,
		None => Some(t!("Can't tell: this connection doesn't see it").to_owned()),
		Some(false) => Some(t!("None").to_owned()),
		Some(true) if p.master_key_by_server => Some(t!("Yes, opened by the service master key").to_owned()),
		Some(true) => Some(t!("Yes, opened with its password").to_owned()),
	};
	let certificate = kind == KeyKind::Certificate;
	view! {
		{(!p.sees_all)
			.then(|| {
				view! {
					<p class="hint">
						{t!("Without VIEW DEFINITION on the database, only keys this connection owns or may view show.")}
					</p>
				}
			})}
		{expired
			.then(|| {
				view! {
					<p class="warning">
						{t!(
							"This certificate has expired. SQL Server still uses it for encryption it already protects (TDE, backups), but Service Broker and signing may refuse it."
						)}
					</p>
				}
			})}
		{expires_soon.then(|| view! { <p class="warning">{t!("This certificate expires within 30 days.")}</p> })}
		{not_yet_valid
			.then(|| view! { <p class="hint">{t!("This certificate isn't valid yet: its validity starts later.")}</p> })}
		{unsaved
			.then(|| {
				view! {
					<p class="warning">
						{t!(
							"No backup of its private key was made on this server (BACKUP CERTIFICATE): without one, what it protects can't be restored on another server. A certificate restored here from a file may have one elsewhere."
						)}
					</p>
				}
			})}
		<fieldset class="card">
			<legend>{t!("General")}</legend>
			<dl class="properties-list">
				{fact(t!("Owner"), owner)} {fact(t!("Algorithm"), algorithm)}
				{fact(t!("Key length"), key_length.map(|n| t!("{0} bits", 0 = n)))} {fact(t!("Thumbprint"), thumbprint)}
				{fact(t!("Private key"), private_key)} {fact(t!("Key GUID"), key_guid)} {fact(t!("Provider"), provider)}
				{fact(t!("Created"), created)} {fact(t!("Changed"), modified)} {fact(t!("Database master key"), master_key)}
			</dl>
		</fieldset>
		{certificate
			.then(|| {
				view! {
					<fieldset class="card">
						<legend>{t!("Certificate")}</legend>
						<dl class="properties-list">
							{fact(t!("Subject"), subject)} {fact(t!("Issuer"), issuer)} {fact(t!("Serial number"), serial)}
							{fact(t!("Valid from (UTC)"), starts)} {fact(t!("Expires (UTC)"), expires)}
							<dt>{t!("Private key backed up")}</dt>
							<dd>{private_key_backup.unwrap_or_else(|| t!("Not recorded").to_owned())}</dd>
							{fact(t!("Service Broker dialogs"), begin_dialog.map(yes_no))}
						</dl>
					</fieldset>
				}
			})}
		{(kind == KeyKind::SymmetricKey)
			.then(|| {
				view! {
					<fieldset class="card">
						<legend>{t!("Encrypted by")}</legend>
						{if encrypted_by.is_empty() {
							view! { <p class="empty">{t!("None")}</p> }.into_any()
						} else {
							view! {
								<dl class="properties-list">
									{encrypted_by
										.into_iter()
										.map(|e| {
											view! {
												<dt>{e.how}</dt>
												<dd>
													{match (e.by, e.hidden) {
														(Some(by), _) => by,
														(None, true) => t!("A key or certificate this connection doesn't see").to_owned(),
														(None, false) => "—".to_owned(),
													}}
												</dd>
											}
										})
										.collect_view()}
								</dl>
							}
								.into_any()
						}}
					</fieldset>
				}
			})}
	}
	.into_any()
}
