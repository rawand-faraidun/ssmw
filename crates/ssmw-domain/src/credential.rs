//! Secrets SQL Server needs for backups: credentials for backups to URL (Azure Blob Storage SAS, S3 access keys),
//! and the password that protects a certificate's private key when it is backed up; and the Credential page's
//! server and database scoped credentials. They travel as [`Secret`] and are never put in a query window (drafts
//! are kept in the browser, scripts in the query history).

use serde::{Deserialize, Serialize};

use crate::Secret;
use crate::security::NAME_MAX;

/// What a backup credential authenticates with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CredentialKind {
	/// Azure Blob Storage: a shared access signature for the container.
	AzureSas,
	/// S3-compatible storage (SQL Server 2022+): `AccessKeyID:SecretKeyID`.
	S3,
}

impl CredentialKind {
	/// `WITH IDENTITY = …`.
	pub const fn identity(self) -> &'static str {
		match self {
			Self::AzureSas => "SHARED ACCESS SIGNATURE",
			Self::S3 => "S3 Access Key",
		}
	}

	/// The kind a backup URL needs.
	pub fn for_url(url: &str) -> Option<Self> {
		let u = url.trim().to_ascii_lowercase();
		if u.starts_with("https://") {
			Some(Self::AzureSas)
		} else if u.starts_with("s3://") {
			Some(Self::S3)
		} else {
			None
		}
	}
}

/// A credential on the server (`sys.credentials`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupCredential {
	pub name: String,
	pub identity: String,
	/// `yyyy-mm-dd hh:mm:ss`.
	pub created: String,
}

/// The credential name SQL Server looks for when backing up to `url`: the URL up to the container (Azure) or the
/// bucket (S3), e.g. `https://acct.blob.core.windows.net/backups`.
pub fn credential_name(url: &str) -> Option<String> {
	let url = url.trim();
	let (scheme, rest) = url.split_once("://")?;
	let mut parts = rest.splitn(3, '/');
	let (host, container) = (parts.next()?, parts.next()?);
	if host.is_empty() || container.is_empty() {
		return None;
	}
	Some(format!("{scheme}://{host}/{container}"))
}

/// Whether one of the credentials `names` applies to `url` (SQL Server uses the credential whose name is a prefix).
pub fn credential_covers(names: &[String], url: &str) -> bool {
	let url = url.trim().to_ascii_lowercase();
	names.iter().any(|n| {
		let n = n.trim_end_matches('/').to_ascii_lowercase();
		url.starts_with(&format!("{n}/"))
	})
}

/// A credential to create (or replace) for backups to URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewCredential {
	/// See [`credential_name`].
	pub name: String,
	pub kind: CredentialKind,
	/// The SAS token (without the leading `?`), or `AccessKeyID:SecretKeyID`.
	pub secret: Secret,
	/// `ALTER CREDENTIAL` when it exists already.
	pub replace: bool,
}

impl NewCredential {
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let name = self.name.trim();
		if CredentialKind::for_url(name) != Some(self.kind) || credential_name(name).as_deref() != Some(name) {
			out.push("The credential name is the URL up to the container or bucket.".to_owned());
		}
		if name.chars().count() > 128 {
			out.push("Credential names are at most 128 characters.".to_owned());
		}
		let secret = self.secret.expose();
		match self.kind {
			CredentialKind::AzureSas => {
				if secret.starts_with('?') || !secret.contains("sig=") {
					out.push("Paste the shared access signature token (sv=…&sig=…) without the leading \"?\".".to_owned());
				}
			}
			CredentialKind::S3 => {
				let ok = secret
					.split_once(':')
					.is_some_and(|(id, key)| !id.is_empty() && !key.is_empty() && !id.contains(':'));
				if !ok {
					out.push("Give both the access key ID and the secret key.".to_owned());
				}
			}
		}
		if secret.len() > 4000 || secret.chars().any(char::is_control) {
			out.push("That secret isn't valid.".to_owned());
		}
		out
	}
}

/// How a certificate's private key is protected (`sys.certificates.pvt_key_encryption_type`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrivateKey {
	/// By the database master key (the usual case).
	#[default]
	MasterKey,
	/// By its own password, needed to back it up.
	Password,
	/// Not there: only the public certificate can be backed up (and restores elsewhere won't work).
	Absent,
}

/// Back up a certificate (and its private key, encrypted by a password) to files on the SQL Server machine.
/// Without it an encrypted backup can't be restored on another server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateBackup {
	/// A certificate in master.
	pub certificate: String,
	/// `.cer` file for the certificate.
	pub file: String,
	/// `.pvk` file for the private key.
	pub private_key_file: String,
	/// Encrypts the private key in the `.pvk` file.
	pub password: Secret,
	pub private_key: PrivateKey,
	/// The private key's current password, when it has one ([`PrivateKey::Password`]).
	pub current_password: Option<Secret>,
}

impl CertificateBackup {
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		if self.certificate.trim().is_empty() {
			out.push("Choose the certificate.".to_owned());
		}
		let ext = |path: &str| {
			path
				.rsplit_once('.')
				.map(|(_, e)| e.to_ascii_lowercase())
				.unwrap_or_default()
		};
		let with_key = self.private_key != PrivateKey::Absent;
		if self.file.trim().is_empty() || (with_key && self.private_key_file.trim().is_empty()) {
			out.push("Give the files.".to_owned());
		} else if ext(&self.file) != "cer" || (with_key && ext(&self.private_key_file) != "pvk") {
			out.push("The certificate goes to a .cer file and its private key to a .pvk file.".to_owned());
		}
		if self.private_key == PrivateKey::Password && self.current_password.as_ref().is_none_or(|p| p.expose().is_empty())
		{
			out.push("Give the private key's current password.".to_owned());
		}
		if !with_key {
			return out;
		}
		if [&self.file, &self.private_key_file]
			.iter()
			.any(|p| p.split(['/', '\\']).any(|part| part == ".."))
		{
			out.push("No \"..\" in the file paths.".to_owned());
		}
		let password = self.password.expose();
		if password.chars().count() < 8 || password.chars().count() > 128 || password.chars().any(char::is_control) {
			out.push("The private key password needs 8 to 128 characters (no control characters).".to_owned());
		}
		out
	}
}

/// A credential as the Credential page shows it: a server one (`sys.credentials`) or, with a database, a database
/// scoped one (`sys.database_scoped_credentials`). The secret is never read back: SQL Server doesn't give it out.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CredentialDetails {
	pub name: String,
	pub identity: String,
	/// `yyyy-mm-dd hh:mm:ss`.
	pub created: String,
	pub modified: String,
	/// The cryptographic provider (EKM) it is for, if any (server credentials only).
	pub provider: Option<String>,
}

impl CredentialDetails {
	/// `##…##` credentials are SQL Server's own.
	pub fn is_system(&self) -> bool {
		self.name.starts_with("##")
	}
}

/// What the Credential page needs (`credential` `None`: a new one).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CredentialForm {
	pub credential: Option<CredentialDetails>,
	/// Enabled cryptographic providers a new server credential can be for.
	pub providers: Vec<String>,
	/// Logins mapped to it (`ALTER LOGIN … WITH CREDENTIAL`): SQL Server refuses to drop it while there are (15541).
	pub logins: Vec<String>,
	/// SQL Server Agent proxies using it (they stop working when it goes); `None`: msdb couldn't be read.
	pub proxies: Option<Vec<String>>,
	/// External data sources and models using a database scoped credential (SQL Server refuses to drop it while there
	/// are).
	pub sources: Vec<String>,
	/// Database scoped credentials: whether the database has a master key (SQL Server needs one, 15581).
	pub master_key: bool,
	/// Azure SQL Database makes the master key itself when the first scoped credential is created.
	pub makes_master_key: bool,
	/// Whether this connection sees every credential and login (`VIEW ANY DEFINITION` or the `ALTER ANY …`
	/// permissions): without, a credential may not show, and the logins list may be short.
	pub sees_all: bool,
}

/// A new credential, or a new identity / secret for one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CredentialChange {
	/// `None`: a server credential; `Some`: a database scoped one in that database.
	pub database: Option<String>,
	/// The credential's name now; `None` for a new one.
	pub original: Option<String>,
	pub name: String,
	pub identity: String,
	/// `None`: none given. A new credential then has no secret; for an existing one, ALTER without a secret erases
	/// the stored one, so that takes `erase_secret`.
	pub secret: Option<Secret>,
	/// The existing credential's secret goes (the identity changes without a new secret).
	pub erase_secret: bool,
	/// A new server credential for this cryptographic provider.
	pub provider: Option<String>,
}

/// Identity and secret texts: `nvarchar(4000)`.
const TEXT_MAX: usize = 4000;

impl CredentialChange {
	/// The page's starting values for an existing credential.
	pub fn from_details(database: Option<&str>, c: &CredentialDetails) -> Self {
		Self {
			database: database.map(str::to_owned),
			original: Some(c.name.clone()),
			name: c.name.clone(),
			identity: c.identity.clone(),
			..Self::default()
		}
	}

	pub fn provider_name(&self) -> Option<&str> {
		self.provider.as_deref().map(str::trim).filter(|p| !p.is_empty())
	}

	/// Whether saving changes anything for the credential as it is now.
	pub fn changes(&self, current: Option<&CredentialDetails>) -> bool {
		current.is_none_or(|c| self.identity != c.identity || self.secret.is_some() || self.erase_secret)
	}

	/// What stops the change, given the credential as it is now (`None`: a new one). Empty when it can go ahead.
	pub fn problems(&self, current: Option<&CredentialDetails>) -> Vec<String> {
		let mut out = Vec::new();
		let bad = |n: &str| n.encode_utf16().count() > NAME_MAX || n.chars().any(char::is_control);
		if self.database.as_deref().is_some_and(|d| d.trim().is_empty() || bad(d)) {
			out.push("That isn't a database name.".to_owned());
		}
		let name = self.name.trim();
		if name.is_empty() {
			out.push("Type the credential name.".to_owned());
		} else if bad(name) {
			out.push("Credential names are at most 128 characters, without control characters.".to_owned());
		} else if current.is_none() && name.starts_with('#') {
			out.push("Credential names can't start with #: those are SQL Server's own.".to_owned());
		}
		if self.identity.trim().is_empty() {
			out.push("Type the identity.".to_owned());
		} else if self.identity.encode_utf16().count() > TEXT_MAX || self.identity.chars().any(char::is_control) {
			out.push("The identity is at most 4,000 characters, without control characters.".to_owned());
		}
		if let Some(s) = &self.secret
			&& (s.expose().encode_utf16().count() > TEXT_MAX || s.expose().chars().any(char::is_control))
		{
			out.push("The secret is at most 4,000 characters, without control characters.".to_owned());
		}
		if let Some(p) = self.provider_name() {
			if self.database.is_some() {
				out.push("Database scoped credentials aren't for a cryptographic provider.".to_owned());
			} else if current.is_some() {
				out.push("SQL Server can't change a credential's provider: drop it and create it again.".to_owned());
			} else if bad(p) {
				out.push("Provider names are at most 128 characters.".to_owned());
			}
		}
		if let Some(c) = current {
			if c.is_system() {
				out.push(format!("{} is SQL Server's own and isn't changed here.", c.name));
			}
			if name != c.name {
				out.push("SQL Server can't rename a credential: create another and drop this one.".to_owned());
			}
			if self.secret.is_none() && self.identity != c.identity && !self.erase_secret {
				out.push(
					"Changing the identity without a new secret erases the stored one: give the secret again, or \
					 confirm it goes."
						.to_owned(),
				);
			}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_for_urls() {
		assert_eq!(
			credential_name("https://acct.blob.core.windows.net/backups/daily/Shop.bak").as_deref(),
			Some("https://acct.blob.core.windows.net/backups")
		);
		assert_eq!(
			credential_name("s3://minio:9000/bucket/Shop.bak").as_deref(),
			Some("s3://minio:9000/bucket")
		);
		assert_eq!(credential_name("https://acct.blob.core.windows.net/"), None);
		let names = vec!["https://acct.blob.core.windows.net/backups".to_owned()];
		assert!(credential_covers(
			&names,
			"https://ACCT.blob.core.windows.net/backups/Shop.bak"
		));
		assert!(!credential_covers(
			&names,
			"https://acct.blob.core.windows.net/backups2/Shop.bak"
		));
	}

	#[test]
	fn credentials_are_checked() {
		let c = |name: &str, kind, secret: &str| NewCredential {
			name: name.into(),
			kind,
			secret: Secret(secret.into()),
			replace: false,
		};
		let rejected = |x: NewCredential| !x.problems().is_empty();
		let azure = "https://acct.blob.core.windows.net/backups";
		assert_eq!(
			c(azure, CredentialKind::AzureSas, "sv=2024&sig=abc").problems(),
			Vec::<String>::new()
		);
		assert!(rejected(c(azure, CredentialKind::AzureSas, "?sv=2024&sig=abc")));
		assert!(rejected(c(
			&format!("{azure}/x.bak"),
			CredentialKind::AzureSas,
			"sv=1&sig=a"
		)));
		assert!(
			rejected(c(azure, CredentialKind::S3, "id:key")),
			"kind must match the URL"
		);
		assert_eq!(
			c("s3://minio:9000/b", CredentialKind::S3, "id:key").problems(),
			Vec::<String>::new()
		);
		assert!(rejected(c("s3://minio:9000/b", CredentialKind::S3, "nokey")));
		let cert = CertificateBackup {
			certificate: "BackupCert".into(),
			file: "/b/c.cer".into(),
			private_key_file: "/b/c.pvk".into(),
			password: Secret("short".into()),
			private_key: PrivateKey::MasterKey,
			current_password: None,
		};
		assert_eq!(cert.problems().len(), 1);
		let escape = CertificateBackup {
			file: "/b/../etc/c.txt".into(),
			password: Secret("long enough".into()),
			..cert
		};
		assert_eq!(escape.problems().len(), 2, "{:?}", escape.problems());
	}

	#[test]
	fn credential_changes_are_checked() {
		let new = CredentialChange {
			name: "#temp".into(),
			identity: " ".into(),
			provider: Some("p".into()),
			database: Some("Shop".into()),
			..CredentialChange::default()
		};
		assert_eq!(new.problems(None).len(), 3, "{:?}", new.problems(None));
		let sys = CredentialDetails {
			name: "##xp_cmdshell_proxy_account##".into(),
			identity: "a".into(),
			..CredentialDetails::default()
		};
		let mut keep = CredentialChange::from_details(None, &sys);
		assert!(!keep.changes(Some(&sys)));
		keep.secret = Some(Secret(String::new()));
		assert!(keep.changes(Some(&sys)));
		assert_eq!(keep.problems(Some(&sys)).len(), 1, "system credentials aren't changed");
	}
}
