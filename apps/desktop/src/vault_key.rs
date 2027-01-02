//! The key to the saved passwords: in the system's keychain, or in a file where there is none.

use std::path::Path;

use keyring_core::{Entry, Error};
use ssmw_host::{DATABASE_FILE, KEY_FILE, VaultKey, new_vault_key};

const PLACE: &str = if cfg!(target_os = "macos") {
	"the macOS Keychain"
} else if cfg!(windows) {
	"Windows Credential Manager"
} else {
	"the system's keyring"
};

/// What the keychain lists it under. Never change these: the saved passwords need this entry.
const SERVICE: &str = "SSMW";
const NAME: &str = "Key for saved passwords";

/// Finds the key of the data in `data_dir`, or makes one for new data.
pub(crate) fn find(data_dir: &Path) -> Result<VaultKey, String> {
	// Data that started with a key file keeps it: the keychain may come and go (a Linux session without a keyring).
	if data_dir.join(KEY_FILE).exists() {
		return Ok(VaultKey::File);
	}
	let entry = open_keychain().and_then(|()| Entry::new(SERVICE, NAME));
	find_in(data_dir, entry.as_ref().map_err(ToString::to_string))
}

fn find_in(data_dir: &Path, entry: Result<&Entry, String>) -> Result<VaultKey, String> {
	let has_data = data_dir.join(DATABASE_FILE).exists();
	let given = |text: String| VaultKey::Given {
		text: text.into(),
		place: PLACE,
	};
	let trouble = match entry.map(|entry| (entry, entry.get_password())) {
		Ok((_, Ok(text))) => return Ok(given(text)),
		Ok((_, Err(Error::NoEntry))) if has_data => {
			return Err(format!(
				"The key to your saved passwords is no longer in {PLACE} (\"{SERVICE}\"). Restore it from a backup of the \
				 computer, or move {} away to start again without the saved servers.",
				data_dir.display()
			));
		}
		Ok((entry, Err(Error::NoEntry))) => {
			let text = new_vault_key()?;
			// Read back: some keyrings take an entry and lose it.
			match entry.set_password(&text).and_then(|()| entry.get_password()) {
				Ok(kept) if kept == *text => return Ok(given(kept)),
				Ok(_) => "it did not keep the key".to_owned(),
				Err(err) => err.to_string(),
			}
		}
		Ok((_, Err(err))) => err.to_string(),
		Err(why) => why,
	};
	if has_data {
		return Err(format!(
			"The key to your saved passwords is in {PLACE}, which can't be read: {trouble}"
		));
	}
	tracing::warn!("{PLACE} can't be used ({trouble}): the key to the saved passwords is kept in a file");
	Ok(VaultKey::File)
}

#[cfg(target_os = "macos")]
fn open_keychain() -> Result<(), Error> {
	keyring_core::set_default_store(apple_native_keyring_store::keychain::Store::new()?);
	Ok(())
}

#[cfg(windows)]
fn open_keychain() -> Result<(), Error> {
	keyring_core::set_default_store(windows_native_keyring_store::Store::new()?);
	Ok(())
}

#[cfg(target_os = "linux")]
fn open_keychain() -> Result<(), Error> {
	keyring_core::set_default_store(zbus_secret_service_keyring_store::Store::new()?);
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn folder(name: &str) -> std::path::PathBuf {
		let dir = std::env::temp_dir().join(format!("ssmw-vault-key-{name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(&dir).expect("folder");
		dir
	}

	fn entry(name: &str) -> Entry {
		let store = keyring_core::mock::Store::new().expect("store");
		Entry::new_in_store(&(store as std::sync::Arc<_>), SERVICE, name).expect("entry")
	}

	fn text(key: &VaultKey) -> &str {
		match key {
			VaultKey::Given { text, .. } => text,
			VaultKey::File => panic!("not from the keychain"),
		}
	}

	#[test]
	fn makes_a_key_once_and_finds_it_again() {
		let dir = folder("once");
		let entry = entry("once");
		let first = find_in(&dir, Ok(&entry)).expect("made");
		std::fs::write(dir.join(DATABASE_FILE), "").expect("data");
		let second = find_in(&dir, Ok(&entry)).expect("found");
		assert_eq!(text(&first), text(&second));

		// Gone from the keychain: another key would open nothing, so none is made.
		entry.delete_credential().expect("deleted");
		let gone = find_in(&dir, Ok(&entry)).expect_err("missing");
		assert!(gone.contains("no longer in"), "{gone}");
		let _ = std::fs::remove_dir_all(&dir);
	}

	#[test]
	fn without_a_keychain_new_data_gets_a_key_file_and_old_data_says_what_is_wrong() {
		let dir = folder("none");
		let none = || Err("no keyring here".to_owned());
		assert!(matches!(find_in(&dir, none()), Ok(VaultKey::File)));
		std::fs::write(dir.join(DATABASE_FILE), "").expect("data");
		let refused = find_in(&dir, none()).expect_err("needs its key");
		assert!(refused.contains("can't be read"), "{refused}");
		std::fs::write(dir.join(KEY_FILE), "").expect("key file");
		assert!(matches!(find(&dir), Ok(VaultKey::File)));
		let _ = std::fs::remove_dir_all(&dir);
	}
}
