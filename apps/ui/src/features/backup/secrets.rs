//! The secrets a backup needs, entered in place and sent straight to the server (never into a query window,
//! whose text is kept in drafts and history): credentials for backups to URL, and backing up the certificate that
//! encrypts backups.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::Secret;
use ssmw_domain::backup::BackupEncryptor;
use ssmw_domain::credential::{
	BackupCredential, CertificateBackup, CredentialKind, NewCredential, PrivateKey, credential_covers, credential_name,
};
use ssmw_protocol::{BackupCall, ConnectionId, Reply};

use ssmw_ui_kit::{icon, known};

use crate::connection::use_link;

/// For each container / bucket of `urls`, whether the server has its credential, and a form to create it.
#[component]
pub(crate) fn UrlCredentials(connection: ConnectionId, #[prop(into)] urls: Signal<Vec<String>>) -> impl IntoView {
	let api = use_link();
	let credentials = RwSignal::new(Vec::<BackupCredential>::new());
	let refresh = RwSignal::new(0_u32);
	Effect::new(move |_| {
		refresh.track();
		spawn_local(async move {
			if let Ok(Reply::BackupCredentials(list)) = api.call(BackupCall::Credentials { connection }).await {
				let _ = credentials.try_set(list);
			}
		});
	});
	// Containers the URLs need a credential for, and whether one exists.
	let needed = move || {
		let names: Vec<String> = credentials.with(|c| c.iter().map(|c| c.name.clone()).collect());
		let mut out: Vec<(String, bool)> = Vec::new();
		for url in urls.get() {
			if let Some(name) = credential_name(&url)
				&& !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name))
			{
				out.push((name, credential_covers(&names, &url)));
			}
		}
		out
	};
	view! {
		<div class="credentials">
			{move || {
				needed()
					.into_iter()
					.map(|(name, found)| {
						if found {
							view! { <p class="success">{icon("circle-check")} {t!(" Credential {name}", name = name)}</p> }.into_any()
						} else {
							view! {
								<CredentialForm
									connection=connection
									name=name
									on_saved=Callback::new(move |()| refresh.update(|n| *n += 1))
								/>
							}
								.into_any()
						}
					})
					.collect_view()
			}}
		</div>
	}
}

#[component]
fn CredentialForm(connection: ConnectionId, name: String, on_saved: Callback<()>) -> impl IntoView {
	let api = use_link();
	let kind = CredentialKind::for_url(&name).unwrap_or(CredentialKind::AzureSas);
	let (secret, key_id) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
	let status = RwSignal::new(None::<Result<(), String>>);
	let busy = RwSignal::new(false);
	on_cleanup(move || {
		let _ = secret.try_set(String::new());
	});
	let label = name.clone();
	let save = move |_| {
		let typed = secret.get_untracked();
		let value = match kind {
			// A SAS copied with its leading "?" is fine.
			CredentialKind::AzureSas => typed.trim().trim_start_matches('?').to_owned(),
			CredentialKind::S3 => format!("{}:{}", key_id.get_untracked().trim(), typed.trim()),
		};
		let credential = NewCredential {
			name: name.clone(),
			kind,
			secret: Secret(value),
			replace: false,
		};
		if let Some(problem) = credential.problems().into_iter().next() {
			status.set(Some(Err(known(&problem))));
			return;
		}
		busy.set(true);
		spawn_local(async move {
			let result = api.call(BackupCall::CreateCredential { connection, credential }).await;
			let _ = busy.try_set(false);
			match result {
				Ok(_) => {
					let _ = secret.try_set(String::new());
					let _ = status.try_set(Some(Ok(())));
					on_saved.run(());
				}
				Err(e) => {
					let _ = status.try_set(Some(Err(e.message)));
				}
			}
		});
	};
	view! {
		<div class="credential-form">
			<p class="warning">{t!("No credential for {label} yet: backups there will fail without one.", label = label)}</p>
			<div class="inline-fields">
				{(kind == CredentialKind::S3)
					.then(|| {
						view! {
							<input
								aria-label=t!("Access key ID")
								placeholder=t!("Access key ID")
								autocomplete="off"
								data-1p-ignore=""
								data-lpignore="true"
								data-bwignore=""
								data-form-type="other"
								prop:value=move || key_id.get()
								on:input=move |ev| key_id.set(event_target_value(&ev))
							/>
						}
					})}
				<input
					class="grow"
					type="password"
					autocomplete="off"
					data-1p-ignore=""
					data-lpignore="true"
					data-bwignore=""
					data-form-type="other"
					aria-label=if kind == CredentialKind::S3 { t!("Secret key") } else { t!("Shared access signature") }
					placeholder=if kind == CredentialKind::S3 { t!("Secret key") } else { t!("SAS token (sv=…&sig=…)") }
					prop:value=move || secret.get()
					on:input=move |ev| secret.set(event_target_value(&ev))
				/> <button disabled=move || busy.get() on:click=save>
					{t!("Create credential")}
				</button>
			</div>
			{move || {
				status
					.get()
					.map(|r| match r {
						Ok(()) => view! { <p class="success">{t!("Credential created.")}</p> }.into_any(),
						Err(e) => {
							view! {
								<p class="auth-error" role="alert">
									{e}
								</p>
							}
								.into_any()
						}
					})
			}}
		</div>
	}
}

/// A name safe in a file name: letters, digits and `-_` kept, the rest `_`.
fn file_safe(name: &str) -> String {
	name
		.chars()
		.map(|c| {
			if c.is_alphanumeric() || matches!(c, '-' | '_') {
				c
			} else {
				'_'
			}
		})
		.collect()
}

/// `yyyyMMdd_HHmmss` now (local time).
fn stamp() -> String {
	let d = js_sys::Date::new_0();
	format!(
		"{:04}{:02}{:02}_{:02}{:02}{:02}",
		d.get_full_year(),
		d.get_month() + 1,
		d.get_date(),
		d.get_hours(),
		d.get_minutes(),
		d.get_seconds()
	)
}

/// Back up the certificate that encrypts the backup (with its private key), so it can be restored elsewhere.
#[component]
pub(crate) fn CertificateBackupForm(
	connection: ConnectionId,
	#[prop(into)] certificate: Signal<Option<BackupEncryptor>>,
	#[prop(into)] folder: Signal<String>,
	#[prop(into)] join: Callback<(String, String), String>,
) -> impl IntoView {
	let api = use_link();
	let (password, confirm) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
	let current = RwSignal::new(String::new());
	let kind = move || certificate.with(|c| c.as_ref().map_or(PrivateKey::MasterKey, |c| c.private_key));
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	on_cleanup(move || {
		let _ = password.try_set(String::new());
		let _ = confirm.try_set(String::new());
		let _ = current.try_set(String::new());
	});
	let save = move |_| {
		let Some(cert) = certificate.get_untracked() else {
			return;
		};
		let private_key = cert.private_key;
		if private_key != PrivateKey::Absent && password.get_untracked() != confirm.get_untracked() {
			status.set(Some(Err(t!("The passwords don't match.").to_owned())));
			return;
		}
		// New names each time: BACKUP CERTIFICATE never overwrites a file.
		let base = format!("{}_{}", file_safe(&cert.name), stamp());
		let dir = folder.get_untracked();
		let backup = CertificateBackup {
			file: join.run((dir.clone(), format!("{base}.cer"))),
			private_key_file: join.run((dir, format!("{base}.pvk"))),
			certificate: cert.name,
			password: Secret(password.get_untracked()),
			private_key,
			current_password: (private_key == PrivateKey::Password).then(|| Secret(current.get_untracked())),
		};
		if let Some(problem) = backup.problems().into_iter().next() {
			status.set(Some(Err(known(&problem))));
			return;
		}
		let done = if private_key == PrivateKey::Absent {
			t!(
				"Saved {0}. It has no private key, so backups it encrypts can't be restored elsewhere.",
				0 = backup.file
			)
		} else {
			t!(
				"Saved {0} and {1}. Keep them, and the password, apart from the backups.",
				0 = backup.file,
				1 = backup.private_key_file
			)
		};
		busy.set(true);
		spawn_local(async move {
			let result = api.call(BackupCall::Certificate { connection, backup }).await;
			let _ = busy.try_set(false);
			let _ = password.try_set(String::new());
			let _ = confirm.try_set(String::new());
			let _ = current.try_set(String::new());
			let _ = status.try_set(Some(result.map(|_| done).map_err(|e| {
				if e.message.contains("Cannot write into file") {
					t!("{0} (the SQL Server service account can't write there)", 0 = e.message)
				} else {
					e.message
				}
			})));
		});
	};
	view! {
		<Show when=move || certificate.with(Option::is_some)>
			<details class="certificate-backup">
				<summary>{t!("Back up this certificate…")}</summary>
				<p class="hint">
					{move || {
						let name = certificate.with(|c| c.as_ref().map(|c| c.name.clone()).unwrap_or_default());
						if kind() == PrivateKey::Absent {
							t!(
								"{name} has no private key: only the certificate (.cer) is written, in {0}.", name = name, 0 = folder.get()
							)
						} else {
							t!(
								"Writes {name}_<date>.cer and .pvk (the private key, encrypted with this password) in {0}.", name = name, 0 = folder.get()
							)
						}
					}}
				</p>
				<Show when=move || kind() == PrivateKey::Password>
					<input
						type="password"
						autocomplete="off"
						data-1p-ignore=""
						data-lpignore="true"
						data-bwignore=""
						aria-label=t!("Current private key password")
						placeholder=t!("Its current password")
						prop:value=move || current.get()
						on:input=move |ev| current.set(event_target_value(&ev))
					/>
				</Show>
				<div class="inline-fields">
					<Show when=move || kind() != PrivateKey::Absent>
						<input
							type="password"
							autocomplete="new-password"
							data-1p-ignore=""
							data-lpignore="true"
							data-bwignore=""
							aria-label=t!("Private key password")
							placeholder=t!("Password")
							prop:value=move || password.get()
							on:input=move |ev| password.set(event_target_value(&ev))
						/>
						<input
							type="password"
							autocomplete="new-password"
							data-1p-ignore=""
							data-lpignore="true"
							data-bwignore=""
							aria-label=t!("Confirm password")
							placeholder=t!("Confirm")
							prop:value=move || confirm.get()
							on:input=move |ev| confirm.set(event_target_value(&ev))
						/>
					</Show>
					<button disabled=move || busy.get() on:click=save>
						{t!("Back up certificate")}
					</button>
				</div>
				{move || {
					status
						.get()
						.map(|r| match r {
							Ok(m) => view! { <p class="success">{m}</p> }.into_any(),
							Err(e) => {
								view! {
									<p class="auth-error" role="alert">
										{e}
									</p>
								}
									.into_any()
							}
						})
				}}
			</details>
		</Show>
	}
}
