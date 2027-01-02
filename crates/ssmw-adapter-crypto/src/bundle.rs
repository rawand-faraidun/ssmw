//! Passphrase-encrypted export bundles: `SSMWB1 ‖ salt (16) ‖ nonce (24) ‖ XChaCha20-Poly1305(ciphertext ‖ tag)`,
//! key = Argon2id(passphrase, salt) with the same parameters as account passwords.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ssmw_application::ports::BundleCipher;
use ssmw_application::{Error, Result};
use zeroize::Zeroizing;

const MAGIC: &[u8; 6] = b"SSMWB1";
const SALT: usize = 16;
const NONCE: usize = 24;

/// Bundle cipher.
#[derive(Debug, Clone, Copy, Default)]
pub struct PassphraseBundle;

fn key(passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
	if passphrase.chars().count() < 8 {
		return Err(Error::Invalid("the passphrase needs at least 8 characters".into()));
	}
	let params = Params::new(19 * 1024, 2, 1, Some(32)).map_err(|_| Error::Crypto)?;
	let mut out = Zeroizing::new([0u8; 32]);
	Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
		.hash_password_into(passphrase.as_bytes(), salt, out.as_mut_slice())
		.map_err(|_| Error::Crypto)?;
	Ok(out)
}

impl BundleCipher for PassphraseBundle {
	fn seal(&self, passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
		let mut salt = [0u8; SALT];
		let mut nonce = [0u8; NONCE];
		getrandom::fill(&mut salt).map_err(|_| Error::Crypto)?;
		getrandom::fill(&mut nonce).map_err(|_| Error::Crypto)?;
		let key = key(passphrase, &salt)?;
		let cipher = XChaCha20Poly1305::new((&*key).into());
		let body = cipher
			.encrypt(&XNonce::from(nonce), plaintext)
			.map_err(|_| Error::Crypto)?;
		Ok([MAGIC.as_slice(), &salt, &nonce, &body].concat())
	}

	fn open(&self, passphrase: &str, sealed: &[u8]) -> Result<Vec<u8>> {
		let rest = sealed
			.strip_prefix(MAGIC)
			.ok_or_else(|| Error::Invalid("not an SSMW bundle".into()))?;
		if rest.len() < SALT + NONCE + 16 {
			return Err(Error::Invalid("the bundle is damaged".into()));
		}
		let (salt, rest) = rest.split_at(SALT);
		let (nonce, body) = rest.split_at(NONCE);
		let key = key(passphrase, salt)?;
		let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| Error::Crypto)?;
		XChaCha20Poly1305::new((&*key).into())
			.decrypt(&XNonce::from(nonce), body)
			.map_err(|_| Error::Crypto)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn round_trip_and_wrong_passphrase() {
		let b = PassphraseBundle;
		let sealed = b.seal("correct horse", b"{\"servers\":[]}").expect("seal");
		assert!(sealed.starts_with(MAGIC));
		assert_eq!(b.open("correct horse", &sealed).expect("open"), b"{\"servers\":[]}");
		assert!(matches!(b.open("wrong horse", &sealed), Err(Error::Crypto)));
		assert!(matches!(b.open("correct horse", b"garbage"), Err(Error::Invalid(_))));
		assert!(matches!(b.seal("short", b"x"), Err(Error::Invalid(_))));
	}
}
