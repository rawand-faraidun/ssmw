//! Argon2id password hashing (OWASP parameters: 19 MiB, t = 2, p = 1), run on the blocking pool.

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use ssmw_application::ports::PasswordHasher;
use ssmw_application::{Error, Result};
use zeroize::Zeroizing;

/// Argon2id hasher.
#[derive(Debug, Clone)]
pub struct Argon2Hasher {
	params: Params,
}

impl Default for Argon2Hasher {
	fn default() -> Self {
		Self {
			params: Params::new(19 * 1024, 2, 1, None).expect("valid argon2 params"),
		}
	}
}

impl Argon2Hasher {
	fn argon(&self) -> Argon2<'static> {
		Argon2::new(Algorithm::Argon2id, Version::V0x13, self.params.clone())
	}

	fn hash_blocking(&self, password: &str) -> Result<String> {
		self
			.argon()
			.hash_password(password.as_bytes())
			.map(|h| h.to_string())
			.map_err(|_| Error::Crypto)
	}

	fn verify_blocking(&self, password: &str, hash: &str) -> Result<bool> {
		let parsed = PasswordHash::new(hash).map_err(|_| Error::Crypto)?;
		Ok(self.argon().verify_password(password.as_bytes(), &parsed).is_ok())
	}
}

#[async_trait::async_trait]
impl PasswordHasher for Argon2Hasher {
	async fn hash(&self, password: &str) -> Result<String> {
		let (this, password) = (self.clone(), Zeroizing::new(password.to_owned()));
		tokio::task::spawn_blocking(move || this.hash_blocking(&password))
			.await
			.map_err(|e| Error::Internal(e.to_string()))?
	}

	async fn verify(&self, password: &str, hash: &str) -> Result<bool> {
		let (this, password, hash) = (self.clone(), Zeroizing::new(password.to_owned()), hash.to_owned());
		tokio::task::spawn_blocking(move || this.verify_blocking(&password, &hash))
			.await
			.map_err(|e| Error::Internal(e.to_string()))?
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn hash_and_verify() {
		let h = Argon2Hasher::default();
		let hash = h.hash("correct horse").await.expect("hash");
		assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
		assert!(h.verify("correct horse", &hash).await.expect("verify"));
		assert!(!h.verify("wrong", &hash).await.expect("verify"));
		assert_ne!(hash, h.hash("correct horse").await.expect("hash"), "salted");
		assert!(h.verify("x", "not a hash").await.is_err());
	}
}
