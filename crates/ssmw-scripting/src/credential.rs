//! `CREATE / ALTER CREDENTIAL` and `BACKUP CERTIFICATE` statements. They hold secrets, so SSMW sends them as plain
//! batches (SQL Server masks such statements in traces and doesn't cache them) and never shows them in a window.

use ssmw_domain::credential::{CertificateBackup, CredentialChange, CredentialDetails, NewCredential, PrivateKey};
use ssmw_tsql::quote_ident;

use crate::backup::BackupError;

/// Appends `N'…'` with quotes doubled, straight into `out` (no temporary copy of a secret).
pub(crate) fn push_literal(out: &mut String, text: &str) {
	out.push_str("N'");
	for c in text.chars() {
		if c == '\'' {
			out.push('\'');
		}
		out.push(c);
	}
	out.push('\'');
}

/// Room for a statement with these texts quoted, so building it never reallocates (and leaves no partial copies
/// in freed memory). The caller wipes the result.
fn capacity(texts: &[&str]) -> usize {
	texts.iter().map(|t| t.len() * 2 + 8).sum::<usize>() + 160
}

/// The statement for a credential; `exists` turns it into `ALTER CREDENTIAL` (only when replacing is asked for).
pub fn credential_statement(c: &NewCredential, exists: bool) -> Result<String, BackupError> {
	let problems = c.problems();
	if !problems.is_empty() {
		return Err(BackupError::Invalid(problems));
	}
	if exists && !c.replace {
		return Err(BackupError::Invalid(vec![
			"A credential with this name already exists.".to_owned(),
		]));
	}
	let name = quote_ident(c.name.trim())?;
	let mut out = String::with_capacity(capacity(&[&name, c.kind.identity(), c.secret.expose()]));
	out.push_str(if exists { "ALTER" } else { "CREATE" });
	out.push_str(" CREDENTIAL ");
	out.push_str(&name);
	out.push_str(" WITH IDENTITY = ");
	push_literal(&mut out, c.kind.identity());
	out.push_str(", SECRET = ");
	push_literal(&mut out, c.secret.expose());
	out.push(';');
	Ok(out)
}

/// What a script shows in place of a secret: the real one goes only in the batch SSMW runs. Not a literal, so the
/// script doesn't run until it is typed in (run as it is, it would store this text as the secret).
pub const SECRET_PLACEHOLDER: &str = "<secret>";

/// `CREATE` / `ALTER [DATABASE SCOPED] CREDENTIAL` for the Credential page (`current`: the credential as it is now,
/// `None` for a new one); empty when nothing changes. With `reveal` off the secret shows as
/// [`SECRET_PLACEHOLDER`], for a script to look at; the caller wipes a revealed one after use.
pub fn credential_change_statement(
	c: &CredentialChange,
	current: Option<&CredentialDetails>,
	reveal: bool,
) -> Result<String, BackupError> {
	let problems = c.problems(current);
	if !problems.is_empty() {
		return Err(BackupError::Invalid(problems));
	}
	if !c.changes(current) {
		return Ok(String::new());
	}
	let name = quote_ident(c.name.trim())?;
	let provider = c.provider_name().map(quote_ident).transpose()?;
	let secret = c
		.secret
		.as_ref()
		.map(|s| if reveal { s.expose() } else { SECRET_PLACEHOLDER });
	let mut out = String::with_capacity(capacity(&[
		&name,
		&c.identity,
		secret.unwrap_or_default(),
		provider.as_deref().unwrap_or_default(),
	]));
	out.push_str(if current.is_some() { "ALTER " } else { "CREATE " });
	if c.database.is_some() {
		out.push_str("DATABASE SCOPED ");
	}
	out.push_str("CREDENTIAL ");
	out.push_str(&name);
	out.push_str(" WITH IDENTITY = ");
	push_literal(&mut out, &c.identity);
	if let Some(secret) = secret {
		out.push_str(", SECRET = ");
		if reveal {
			push_literal(&mut out, secret);
		} else {
			out.push_str(secret);
		}
	}
	if let Some(p) = &provider {
		out.push_str(" FOR CRYPTOGRAPHIC PROVIDER ");
		out.push_str(p);
	}
	out.push(';');
	Ok(out)
}

/// `BACKUP CERTIFICATE … WITH PRIVATE KEY (…)`; runs in master. Paths are used exactly as given (checked before).
pub fn certificate_backup_statement(b: &CertificateBackup) -> Result<String, BackupError> {
	let problems = b.problems();
	if !problems.is_empty() {
		return Err(BackupError::Invalid(problems));
	}
	let cert = quote_ident(&b.certificate)?;
	let current = b.current_password.as_ref().map_or("", |p| p.expose());
	let mut out = String::with_capacity(capacity(&[
		&cert,
		&b.file,
		&b.private_key_file,
		b.password.expose(),
		current,
	]));
	out.push_str("BACKUP CERTIFICATE ");
	out.push_str(&cert);
	out.push_str(" TO FILE = ");
	push_literal(&mut out, &b.file);
	if b.private_key == PrivateKey::Absent {
		out.push(';');
		return Ok(out);
	}
	out.push_str(" WITH PRIVATE KEY (FILE = ");
	push_literal(&mut out, &b.private_key_file);
	out.push_str(", ENCRYPTION BY PASSWORD = ");
	push_literal(&mut out, b.password.expose());
	if b.private_key == PrivateKey::Password {
		out.push_str(", DECRYPTION BY PASSWORD = ");
		push_literal(&mut out, current);
	}
	out.push_str(");");
	Ok(out)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Secret;
	use ssmw_domain::credential::CredentialKind;

	use super::*;

	#[test]
	fn credential_page_statements() {
		let new = CredentialChange {
			name: "app]cred".into(),
			identity: "dom\\o'neil".into(),
			secret: Some(Secret("pa'ss".into())),
			..CredentialChange::default()
		};
		assert_eq!(
			credential_change_statement(&new, None, true).expect("create"),
			"CREATE CREDENTIAL [app]]cred] WITH IDENTITY = N'dom\\o''neil', SECRET = N'pa''ss';"
		);
		assert_eq!(
			credential_change_statement(&new, None, false).expect("script"),
			"CREATE CREDENTIAL [app]]cred] WITH IDENTITY = N'dom\\o''neil', SECRET = <secret>;"
		);
		let ekm = CredentialChange {
			secret: None,
			provider: Some("vault".into()),
			..new.clone()
		};
		assert_eq!(
			credential_change_statement(&ekm, None, true).expect("ekm"),
			"CREATE CREDENTIAL [app]]cred] WITH IDENTITY = N'dom\\o''neil' FOR CRYPTOGRAPHIC PROVIDER [vault];"
		);
		let current = CredentialDetails {
			name: "app]cred".into(),
			identity: "old".into(),
			..CredentialDetails::default()
		};
		let mut alter = CredentialChange::from_details(Some("Shop"), &current);
		assert_eq!(
			credential_change_statement(&alter, Some(&current), true).expect("same"),
			""
		);
		alter.identity = "new".into();
		assert!(
			credential_change_statement(&alter, Some(&current), true).is_err(),
			"erases the secret unasked"
		);
		alter.erase_secret = true;
		assert_eq!(
			credential_change_statement(&alter, Some(&current), true).expect("alter"),
			"ALTER DATABASE SCOPED CREDENTIAL [app]]cred] WITH IDENTITY = N'new';"
		);
		alter.name = "other".into();
		assert!(
			credential_change_statement(&alter, Some(&current), true).is_err(),
			"no rename"
		);
	}

	#[test]
	fn statements_quote_everything() {
		let c = NewCredential {
			name: "https://acct.blob.core.windows.net/backups".into(),
			kind: CredentialKind::AzureSas,
			secret: Secret("sv=2024&sig=a'b".into()),
			replace: true,
		};
		assert_eq!(
			credential_statement(&c, false).expect("create"),
			"CREATE CREDENTIAL [https://acct.blob.core.windows.net/backups] WITH IDENTITY = N'SHARED ACCESS SIGNATURE', SECRET = N'sv=2024&sig=a''b';"
		);
		assert!(
			credential_statement(&c, true)
				.expect("alter")
				.starts_with("ALTER CREDENTIAL")
		);
		let no_replace = NewCredential { replace: false, ..c };
		assert!(credential_statement(&no_replace, true).is_err());
		let b = CertificateBackup {
			certificate: "Backup]Cert".into(),
			file: "/b/c.cer".into(),
			private_key_file: "/b/c.pvk".into(),
			password: Secret("pa'ssword1".into()),
			private_key: PrivateKey::MasterKey,
			current_password: None,
		};
		assert_eq!(
			certificate_backup_statement(&b).expect("backup"),
			"BACKUP CERTIFICATE [Backup]]Cert] TO FILE = N'/b/c.cer' WITH PRIVATE KEY (FILE = N'/b/c.pvk', ENCRYPTION BY PASSWORD = N'pa''ssword1');"
		);
		let own = CertificateBackup {
			private_key: PrivateKey::Password,
			current_password: Some(Secret("old-one".into())),
			..b.clone()
		};
		assert!(
			certificate_backup_statement(&own)
				.expect("pw")
				.ends_with(", DECRYPTION BY PASSWORD = N'old-one');")
		);
		let public = CertificateBackup {
			private_key: PrivateKey::Absent,
			..b
		};
		assert_eq!(
			certificate_backup_statement(&public).expect("public"),
			"BACKUP CERTIFICATE [Backup]]Cert] TO FILE = N'/b/c.cer';"
		);
	}
}
