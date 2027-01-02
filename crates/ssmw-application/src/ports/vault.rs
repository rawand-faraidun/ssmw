use crate::Result;

/// An encrypted secret as stored at rest (format owned by the vault adapter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedSecret(pub Vec<u8>);

/// Encrypts secrets (saved passwords, client secrets) for storage.
///
/// `context` binds a ciphertext to where it belongs (e.g. owner + login id): opening it with another context
/// fails, so a sealed secret copied to another row is useless.
pub trait SecretVault: Send + Sync {
	fn seal(&self, plaintext: &str, context: &[u8]) -> Result<SealedSecret>;
	fn open(&self, sealed: &SealedSecret, context: &[u8]) -> Result<String>;
}

/// Hashes and verifies SSMW account passwords. Implementations run the (deliberately slow) work off the async
/// runtime.
#[async_trait::async_trait]
pub trait PasswordHasher: Send + Sync {
	/// Returns a PHC-format hash string.
	async fn hash(&self, password: &str) -> Result<String>;
	/// Constant-time verification; `Ok(false)` for a wrong password.
	async fn verify(&self, password: &str, hash: &str) -> Result<bool>;
}

/// Encrypts exported connection bundles with a user-chosen passphrase (portable between SSMW instances, unlike the
/// vault's master key).
pub trait BundleCipher: Send + Sync {
	fn seal(&self, passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>>;
	/// Fails with [`crate::Error::Crypto`] for a wrong passphrase or a damaged file.
	fn open(&self, passphrase: &str, sealed: &[u8]) -> Result<Vec<u8>>;
}

/// What a sealed value belongs to: its vault context comes from this (see [`crate::vault_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealedKind {
	/// A saved login's password or client secret (`id`: the login).
	LoginSecret,
	/// A saved script's text (`id`: the script).
	SavedScript,
	/// A query history entry's text (`id`: the entry).
	QueryHistory,
	/// The text of a script in the audit trail (`id`: the entry; no owner: user names change).
	AuditStatement,
}

/// One sealed value at rest, as stored (`owner` and `id` as their text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedRecord {
	pub kind: SealedKind,
	pub owner: String,
	pub id: String,
	pub sealed: SealedSecret,
}

/// Every value the vault sealed, to seal them again with another key, and the value that tells which key that is.
#[async_trait::async_trait]
pub trait SealedStore: Send + Sync {
	async fn sealed_records(&self) -> Result<Vec<SealedRecord>>;
	/// Replaces the sealed values of these records and the key check, all or nothing.
	async fn reseal(&self, records: Vec<SealedRecord>, check: SealedSecret) -> Result<()>;
	async fn key_check(&self) -> Result<Option<SealedSecret>>;
	async fn set_key_check(&self, check: SealedSecret) -> Result<()>;
}
