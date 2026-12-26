//! Certificates, asymmetric keys and symmetric keys in a database: what their read-only Properties page shows; and a
//! database's transparent data encryption (TDE) state. Nothing secret: no private keys, key material or certificate
//! bodies are read.

use serde::{Deserialize, Serialize};

/// Which kind of key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyKind {
	Certificate,
	AsymmetricKey,
	SymmetricKey,
}

/// What encrypts a symmetric key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEncryption {
	/// SQL Server's description, e.g. `ENCRYPTION BY CERTIFICATE OAEP256`.
	pub how: String,
	/// The certificate's or key's name; `None` for a password or the database master key, or when `hidden`.
	pub by: Option<String>,
	/// A key or certificate this connection can't see.
	pub hidden: bool,
}

/// A key's properties; what a kind doesn't have is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KeyDetails {
	pub name: String,
	pub owner: Option<String>,
	pub algorithm: Option<String>,
	/// In bits.
	pub key_length: Option<i32>,
	/// `0x…` (certificates and asymmetric keys).
	pub thumbprint: Option<String>,
	/// How the private key is kept (`ENCRYPTED_BY_MASTER_KEY`, `NO_PRIVATE_KEY`, …).
	pub private_key: Option<String>,
	/// An extensible key management provider's type, when the key lives there.
	pub provider: Option<String>,
	pub created: Option<String>,
	pub modified: Option<String>,
	pub subject: Option<String>,
	pub issuer: Option<String>,
	pub serial: Option<String>,
	/// Validity, UTC.
	pub starts: Option<String>,
	pub expires: Option<String>,
	pub expired: bool,
	/// Expires within 30 days.
	pub expires_soon: bool,
	/// Its validity starts later.
	pub not_yet_valid: bool,
	/// When the private key was last backed up (certificates; `None`: never recorded).
	pub private_key_backup: Option<String>,
	/// Service Broker may use it to begin a dialog.
	pub begin_dialog: Option<bool>,
	pub key_guid: Option<String>,
	/// What encrypts a symmetric key.
	pub encrypted_by: Vec<KeyEncryption>,
}

impl KeyDetails {
	/// A certificate with a private key that has no backup recorded.
	pub fn private_key_unsaved(&self) -> bool {
		self.subject.is_some()
			&& self.private_key_backup.is_none()
			&& self.private_key.as_deref().is_some_and(|p| p != "NO_PRIVATE_KEY")
	}
}

/// What the Key Properties page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KeyProperties {
	/// `None`: no such key, or this connection can't see it.
	pub key: Option<KeyDetails>,
	/// The database has a master key (`None`: can't tell, the catalog hides it from this connection).
	pub master_key: Option<bool>,
	/// The service master key opens it (so SQL Server opens it without a password).
	pub master_key_by_server: bool,
	/// `VIEW DEFINITION` on the database: without, only keys this connection owns or may view show.
	pub sees_all: bool,
	/// `BACKUP CERTIFICATE` exists here (not on Azure SQL Database, where no private key backup is ever recorded).
	pub backups: bool,
}

/// A database's encryption key (TDE), as `sys.dm_database_encryption_keys` has it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EncryptionKey {
	/// 0 none, 1 unencrypted, 2 encrypting, 3 encrypted, 4 key change, 5 decrypting, 6 protector change.
	pub state: i32,
	/// While encrypting or decrypting, e.g. `37.5`.
	pub percent: Option<String>,
	pub algorithm: Option<String>,
	pub key_length: Option<i32>,
	/// `CERTIFICATE`, `ASYMMETRIC KEY`, …
	pub encryptor_type: Option<String>,
	pub thumbprint: Option<String>,
	/// UTC.
	pub created: Option<String>,
	pub regenerated: Option<String>,
	pub set: Option<String>,
	pub opened: Option<String>,
	pub modified: Option<String>,
	/// The encryption scan (2019+): `NONE`, `RUNNING`, `SUSPENDED`, `ABORTED`, `COMPLETE`.
	pub scan: Option<String>,
	pub scan_modified: Option<String>,
}

impl EncryptionKey {
	/// Encrypting, decrypting or changing key or protector: the database is being rewritten.
	pub const fn in_progress(&self) -> bool {
		matches!(self.state, 2 | 4 | 5 | 6)
	}
}

/// What protects a database encryption key: a certificate or asymmetric key in master.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Protector {
	pub name: String,
	/// `certificate` or `asymmetric key`.
	pub kind: String,
	/// UTC.
	pub expires: Option<String>,
	pub expired: bool,
	pub expires_soon: bool,
	/// When its private key was last backed up (`None`: never recorded).
	pub private_key_backup: Option<String>,
}

/// The Database Encryption page: a database's TDE state.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent facts SQL Server reports")]
pub struct DatabaseEncryption {
	/// `sys.databases.is_encrypted` (anyone may read it).
	pub encrypted: bool,
	/// The key's details could be read (`VIEW SERVER STATE`, `VIEW SERVER SECURITY STATE` on 2022+, `VIEW DATABASE
	/// STATE` on Azure SQL Database).
	pub details: bool,
	/// `None`: no database encryption key (or `details` is false).
	pub key: Option<EncryptionKey>,
	/// `None`: not found in master, unreadable there, or on Azure SQL Database, where it lives in the logical server.
	pub protector: Option<Protector>,
	/// tempdb is encrypted whenever any database is.
	pub tempdb: bool,
	/// Azure SQL Database or Managed Instance: TDE may be managed by Azure (service-managed key).
	pub azure: bool,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_unsaved_private_key_is_a_certificate_s_with_no_backup() {
		let cert = KeyDetails {
			subject: Some("s".into()),
			private_key: Some("ENCRYPTED_BY_MASTER_KEY".into()),
			..KeyDetails::default()
		};
		assert!(cert.private_key_unsaved());
		let saved = KeyDetails {
			private_key_backup: Some("2026-01-01 00:00:00".into()),
			..cert.clone()
		};
		assert!(!saved.private_key_unsaved());
		let public = KeyDetails {
			private_key: Some("NO_PRIVATE_KEY".into()),
			..cert.clone()
		};
		assert!(!public.private_key_unsaved());
		let asym = KeyDetails { subject: None, ..cert };
		assert!(!asym.private_key_unsaved());
	}

	#[test]
	fn a_key_being_rewritten_is_in_progress() {
		for (state, busy) in [
			(0, false),
			(1, false),
			(2, true),
			(3, false),
			(4, true),
			(5, true),
			(6, true),
		] {
			let key = EncryptionKey {
				state,
				..EncryptionKey::default()
			};
			assert_eq!(key.in_progress(), busy, "{state}");
		}
	}
}
