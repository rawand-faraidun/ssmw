//! Crypto adapter: credential vault (XChaCha20-Poly1305) and password hashing (Argon2id).

mod bundle;
mod password;
mod system;
mod vault;

pub use bundle::PassphraseBundle;
pub use password::Argon2Hasher;
pub use system::{OsIds, SystemClock};
pub use vault::{KeySource, Vault, write_key_file};
