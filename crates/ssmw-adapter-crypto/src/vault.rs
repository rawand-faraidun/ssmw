//! Secrets at rest. Format of a sealed value: `0x01 ‖ nonce (24 B) ‖ ciphertext ‖ tag (16 B)`; the caller's context
//! is the AEAD associated data, so a ciphertext only opens for the record it was sealed for.

use std::fs;
use std::io::Write;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ssmw_application::ports::{SealedSecret, SecretVault};
use ssmw_application::{Error, Result};
use zeroize::Zeroizing;

const VERSION: u8 = 1;
const NONCE_LEN: usize = 24;
const KEY_LEN: usize = 32;

/// Where the master key came from (logged at startup, never the key itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
	/// Handed over by the product (an environment variable, the system's keychain).
	Given,
	ExistingFile,
	GeneratedFile,
}

/// The credential vault.
pub struct Vault {
	cipher: XChaCha20Poly1305,
}

impl std::fmt::Debug for Vault {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Vault(..)")
	}
}

impl Vault {
	/// From a 32-byte key.
	pub fn from_key(key: &[u8; KEY_LEN]) -> Self {
		Self {
			cipher: XChaCha20Poly1305::new(key.into()),
		}
	}

	/// From the key handed over (base64 of 32 bytes), otherwise from `key_file`, generating it (mode 0600)
	/// on first start.
	pub fn load(given: Option<&str>, key_file: &Path) -> Result<(Self, KeySource)> {
		if given.is_some() || key_file.exists() {
			return Self::existing(given, key_file);
		}
		let text = Self::new_key_text()?;
		write_key_file(key_file, &text)?;
		Ok((Self::from_text(&text)?, KeySource::GeneratedFile))
	}

	/// The key in use: the one handed over, else `key_file` (never generated).
	pub fn existing(given: Option<&str>, key_file: &Path) -> Result<(Self, KeySource)> {
		if let Some(text) = given {
			return Ok((Self::from_text(text)?, KeySource::Given));
		}
		Ok((Self::from_file(key_file)?, KeySource::ExistingFile))
	}

	/// From a key file's base64 text.
	pub fn from_file(key_file: &Path) -> Result<Self> {
		let text = Zeroizing::new(fs::read_to_string(key_file).map_err(|e| Error::Storage(e.to_string()))?);
		Self::from_text(&text)
	}

	/// From base64 of 32 bytes.
	pub fn from_text(text: &str) -> Result<Self> {
		let key = decode_key(text)?;
		Ok(Self::from_key(&key))
	}

	/// A new random key, as base64 (what `SSMW_SECRET_KEY` and the key file hold).
	pub fn new_key_text() -> Result<Zeroizing<String>> {
		let mut key = Zeroizing::new([0u8; KEY_LEN]);
		getrandom::fill(key.as_mut_slice()).map_err(|_| Error::Crypto)?;
		Ok(Zeroizing::new(STANDARD.encode(key.as_slice())))
	}
}

/// Writes a new key file (owner-only, never over an existing file), flushed to disk.
pub fn write_key_file(path: &Path, text: &str) -> Result<()> {
	write_private(path, text.as_bytes())
}

fn decode_key(text: &str) -> Result<Zeroizing<[u8; KEY_LEN]>> {
	let bytes = Zeroizing::new(
		STANDARD
			.decode(text.trim())
			.map_err(|_| Error::Invalid("secret key must be base64 of 32 bytes".into()))?,
	);
	let mut key = Zeroizing::new([0u8; KEY_LEN]);
	if bytes.len() != KEY_LEN {
		return Err(Error::Invalid("secret key must be base64 of 32 bytes".into()));
	}
	key.copy_from_slice(&bytes);
	Ok(key)
}

fn write_private(path: &Path, contents: &[u8]) -> Result<()> {
	if let Some(dir) = path.parent() {
		fs::create_dir_all(dir).map_err(|e| Error::Storage(e.to_string()))?;
	}
	let mut options = fs::OpenOptions::new();
	options.write(true).create_new(true);
	#[cfg(unix)]
	{
		use std::os::unix::fs::OpenOptionsExt;
		options.mode(0o600);
	}
	let mut file = options
		.open(path)
		.map_err(|e| Error::Storage(format!("cannot create key file: {e}")))?;
	file
		.write_all(contents)
		.and_then(|()| file.sync_all())
		.map_err(|e| Error::Storage(e.to_string()))
}

impl SecretVault for Vault {
	fn seal(&self, plaintext: &str, context: &[u8]) -> Result<SealedSecret> {
		let mut nonce = [0u8; NONCE_LEN];
		getrandom::fill(&mut nonce).map_err(|_| Error::Crypto)?;
		let ciphertext = self
			.cipher
			.encrypt(
				&XNonce::from(nonce),
				Payload {
					msg: plaintext.as_bytes(),
					aad: context,
				},
			)
			.map_err(|_| Error::Crypto)?;
		let mut out = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
		out.push(VERSION);
		out.extend_from_slice(&nonce);
		out.extend_from_slice(&ciphertext);
		Ok(SealedSecret(out))
	}

	fn open(&self, sealed: &SealedSecret, context: &[u8]) -> Result<String> {
		let bytes = &sealed.0;
		if bytes.len() < 1 + NONCE_LEN + 16 || bytes[0] != VERSION {
			return Err(Error::Crypto);
		}
		let nonce: [u8; NONCE_LEN] = bytes[1..=NONCE_LEN].try_into().map_err(|_| Error::Crypto)?;
		let plain = Zeroizing::new(
			self
				.cipher
				.decrypt(
					&XNonce::from(nonce),
					Payload {
						msg: &bytes[1 + NONCE_LEN..],
						aad: context,
					},
				)
				.map_err(|_| Error::Crypto)?,
		);
		String::from_utf8(plain.to_vec()).map_err(|_| Error::Crypto)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn vault() -> Vault {
		Vault::from_key(&[7; KEY_LEN])
	}

	#[test]
	fn round_trip_with_matching_context() {
		let v = vault();
		let sealed = v.seal("p@ss wörd", b"owner:1/login:2").expect("seal");
		assert_eq!(v.open(&sealed, b"owner:1/login:2").expect("open"), "p@ss wörd");
	}

	#[test]
	fn nonces_differ() {
		let v = vault();
		assert_ne!(v.seal("x", b"c").expect("a"), v.seal("x", b"c").expect("b"));
	}

	#[test]
	fn wrong_context_key_or_tampering_fails() {
		let v = vault();
		let sealed = v.seal("secret", b"login:1").expect("seal");
		assert!(v.open(&sealed, b"login:2").is_err());
		assert!(Vault::from_key(&[8; KEY_LEN]).open(&sealed, b"login:1").is_err());
		let mut tampered = sealed.clone();
		let last = tampered.0.len() - 1;
		tampered.0[last] ^= 1;
		assert!(v.open(&tampered, b"login:1").is_err());
		assert!(v.open(&SealedSecret(vec![1, 2, 3]), b"login:1").is_err());
	}

	#[test]
	fn key_file_is_generated_once_and_private() {
		let dir = std::env::temp_dir().join(format!("ssmw-vault-test-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		let file = dir.join("secret.key");
		let (a, src) = Vault::load(None, &file).expect("generate");
		assert_eq!(src, KeySource::GeneratedFile);
		let sealed = a.seal("hello", b"c").expect("seal");
		let (b, src) = Vault::load(None, &file).expect("reload");
		assert_eq!(src, KeySource::ExistingFile);
		assert_eq!(b.open(&sealed, b"c").expect("open"), "hello");
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			assert_eq!(fs::metadata(&file).expect("meta").permissions().mode() & 0o777, 0o600);
		}
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn a_given_key_wins_and_is_validated() {
		let key = STANDARD.encode([9u8; KEY_LEN]);
		let (_, src) = Vault::load(Some(&key), Path::new("/nonexistent/never-created")).expect("env");
		assert_eq!(src, KeySource::Given);
		assert!(Vault::load(Some("too-short"), Path::new("/x")).is_err());
	}
}
