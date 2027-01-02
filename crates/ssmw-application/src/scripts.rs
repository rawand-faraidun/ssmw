//! Saved scripts: each user's scripts folder kept by SSMW, so a script written in one browser opens in another.
//! Texts are sealed by the vault like the query history (scripts can contain passwords); only their paths, sizes
//! and times are stored in the clear.

use std::sync::Arc;

use ssmw_domain::identity::Permission;
use ssmw_domain::scripts::{
	MAX_SCRIPT_TEXT, MAX_SCRIPTS, MAX_SCRIPTS_BYTES, SavedScript, ScriptInfo, ScriptPath, Template,
};
use ssmw_domain::{Id, UserId};

use crate::ports::{Clock, IdGenerator, ScriptQuota, ScriptStore, SecretVault, StoredScript};
use crate::scope::CallScope;
use crate::{Error, Result};

/// Vault context binding a script's text to its owner and id, so sealed texts can't be swapped between rows.
fn context(user: UserId, id: Id) -> Vec<u8> {
	crate::vault_key::context(
		crate::ports::SealedKind::SavedScript,
		&user.to_string(),
		&id.to_string(),
	)
}

/// The folder whose scripts are the user's snippets.
pub const SNIPPETS: &str = "Snippets";
/// Most snippets offered.
pub const MAX_SNIPPETS: usize = 200;
/// Largest snippet offered (bytes).
pub const MAX_SNIPPET_TEXT: usize = 16 * 1024;

pub struct Scripts {
	store: Arc<dyn ScriptStore>,
	vault: Arc<dyn SecretVault>,
	clock: Arc<dyn Clock>,
	ids: Arc<dyn IdGenerator>,
}

impl std::fmt::Debug for Scripts {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Scripts")
	}
}

impl Scripts {
	pub fn new(
		store: Arc<dyn ScriptStore>,
		vault: Arc<dyn SecretVault>,
		clock: Arc<dyn Clock>,
		ids: Arc<dyn IdGenerator>,
	) -> Self {
		Self {
			store,
			vault,
			clock,
			ids,
		}
	}

	/// Scripts are for query windows: whoever has them (readers too) has a scripts folder.
	fn user(scope: &CallScope<'_>) -> Result<UserId> {
		scope.require(Permission::Read)?;
		Ok(scope.workspace.user.id)
	}

	/// The user's scripts, by path.
	pub async fn list(&self, scope: &CallScope<'_>) -> Result<Vec<ScriptInfo>> {
		let user = Self::user(scope)?;
		self.store.list(user).await
	}

	/// One script with its text.
	pub async fn open(&self, scope: &CallScope<'_>, id: Id) -> Result<SavedScript> {
		let user = Self::user(scope)?;
		let stored = self.store.get(user, id).await?.ok_or(Error::NotFound)?;
		let text = self.vault.open(&stored.sealed_text, &context(user, id))?;
		Ok(SavedScript {
			info: stored.info,
			text,
		})
	}

	/// The user's snippets: scripts in their `Snippets` folder (and the folders under it), for the editor's completion
	/// list. At most [`MAX_SNIPPETS`], each up to [`MAX_SNIPPET_TEXT`] bytes (bigger ones are left out).
	pub async fn snippets(&self, scope: &CallScope<'_>) -> Result<Vec<Template>> {
		let user = Self::user(scope)?;
		let mut out = Vec::new();
		for info in self.store.list(user).await? {
			let top = info.path.as_str().split('/').next().unwrap_or_default();
			if info.path.folder().is_empty()
				|| !top.eq_ignore_ascii_case(SNIPPETS)
				|| info.size as usize > MAX_SNIPPET_TEXT
				|| out.len() == MAX_SNIPPETS
			{
				continue;
			}
			let Some(stored) = self.store.get(user, info.id).await? else {
				continue;
			};
			out.push(Template {
				folder: info.path.folder().to_owned(),
				name: info.path.name().trim_end_matches(".sql").to_owned(),
				text: self.vault.open(&stored.sealed_text, &context(user, info.id))?,
			});
		}
		Ok(out)
	}

	/// Saves `text` at `path`. A script already there is replaced only with `replace` (a window saving the script it
	/// opened); otherwise the save is refused so a different script isn't overwritten by accident.
	pub async fn save(&self, scope: &CallScope<'_>, path: ScriptPath, text: &str, replace: bool) -> Result<ScriptInfo> {
		let user = Self::user(scope)?;
		if text.len() > MAX_SCRIPT_TEXT {
			return Err(Error::Invalid(format!(
				"the script is larger than {} KiB",
				MAX_SCRIPT_TEXT / 1024
			)));
		}
		let existing = self.store.find(user, &path).await?;
		let id = match &existing {
			Some(found) if replace => found.id,
			Some(found) => return Err(Error::Conflict(format!("a script named {} already exists", found.path))),
			None => self.ids.new_id(),
		};
		let info = ScriptInfo {
			id,
			// The stored spelling of an existing script is kept unless the caller changed its case.
			path,
			size: u32::try_from(text.len()).unwrap_or(u32::MAX),
			updated_at: self.clock.now(),
		};
		let sealed_text = self.vault.seal(text, &context(user, id))?;
		let script = StoredScript {
			info: info.clone(),
			sealed_text,
		};
		if !self.store.put(user, &script, ScriptQuota::default()).await? {
			return Err(Error::Invalid(format!(
				"your Scripts folder is full (at most {MAX_SCRIPTS} scripts, {} MiB in all); delete some first",
				MAX_SCRIPTS_BYTES / (1024 * 1024)
			)));
		}
		Ok(info)
	}

	/// Moves a script to another path (into another folder, or a new name).
	pub async fn rename(&self, scope: &CallScope<'_>, id: Id, path: &ScriptPath) -> Result<()> {
		let user = Self::user(scope)?;
		self.store.rename(user, id, path, self.clock.now()).await
	}

	pub async fn delete(&self, scope: &CallScope<'_>, id: Id) -> Result<()> {
		let user = Self::user(scope)?;
		self.store.delete(user, id).await
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use ssmw_domain::identity::Role;
	use ssmw_domain::scripts::ScriptPath;
	use tokio_util::sync::CancellationToken;

	use super::Scripts;
	use crate::Error;
	use crate::scope::CallScope;
	use crate::scope::testing::tab;
	use crate::testing::{FakeVault, MemScripts, SeqIds, TestClock};

	fn scripts(store: Arc<MemScripts>) -> Scripts {
		Scripts::new(
			store,
			Arc::new(FakeVault),
			Arc::new(TestClock::default()),
			Arc::new(SeqIds::default()),
		)
	}

	fn workspace_user(w: &crate::connections::Workspace) -> ssmw_domain::UserId {
		w.user.id
	}

	fn path(p: &str) -> ScriptPath {
		ScriptPath::new(p).expect("valid path")
	}

	#[tokio::test]
	async fn save_open_rename_delete() {
		let store = Arc::new(MemScripts::default());
		let lib = scripts(store.clone());
		let (workspace, _) = tab(Role::Operator).await;
		let cancel = CancellationToken::new();
		let s = CallScope::new(&workspace, &cancel);

		let saved = lib
			.save(&s, path("Daily/blocking"), "EXEC sp_who2;", false)
			.await
			.expect("save");
		assert_eq!(saved.path.as_str(), "Daily/blocking.sql");
		assert_eq!(saved.size, 13);
		// Sealed with the owner and id as context.
		let raw = store.0.lock().expect("lock")[0].1.sealed_text.0.clone();
		assert!(raw.starts_with(format!("saved_script|{}|{}", workspace.user.id, saved.id).as_bytes()));

		// The same path (any case) is refused unless replacing, and then keeps the id.
		let again = lib.save(&s, path("daily/BLOCKING.sql"), "SELECT 1;", false).await;
		assert!(matches!(again, Err(Error::Conflict(_))), "{again:?}");
		let replaced = lib
			.save(&s, path("Daily/blocking"), "SELECT 2;", true)
			.await
			.expect("replace");
		assert_eq!(replaced.id, saved.id);
		assert_eq!(lib.open(&s, saved.id).await.expect("open").text, "SELECT 2;");

		lib.save(&s, path("other"), "SELECT 3;", false).await.expect("second");
		let taken = lib.rename(&s, saved.id, &path("OTHER.sql")).await;
		assert!(matches!(taken, Err(Error::Conflict(_))), "{taken:?}");
		lib
			.rename(&s, saved.id, &path("Weekly/blocking"))
			.await
			.expect("rename");
		let listed: Vec<String> = lib
			.list(&s)
			.await
			.expect("list")
			.into_iter()
			.map(|i| i.path.into())
			.collect();
		assert_eq!(listed, ["other.sql", "Weekly/blocking.sql"]);

		lib.delete(&s, saved.id).await.expect("delete");
		assert!(matches!(lib.open(&s, saved.id).await, Err(Error::NotFound)));
		assert!(matches!(lib.delete(&s, saved.id).await, Err(Error::NotFound)));
	}

	#[tokio::test]
	async fn snippets_are_the_scripts_in_the_snippets_folder() {
		let store = Arc::new(MemScripts::default());
		let lib = scripts(store.clone());
		let (workspace, _) = tab(Role::Operator).await;
		let cancel = CancellationToken::new();
		let s = CallScope::new(&workspace, &cancel);
		lib
			.save(&s, path("Snippets/topten"), "SELECT TOP (10) * FROM ", false)
			.await
			.expect("save");
		lib
			.save(&s, path("snippets/Admin/who"), "EXEC sp_who2;", false)
			.await
			.expect("save");
		lib
			.save(&s, path("Daily/blocking"), "EXEC sp_who2;", false)
			.await
			.expect("save");
		lib
			.save(&s, path("Snippets.sql"), "SELECT 1;", false)
			.await
			.expect("save");
		let mut found = lib
			.snippets(&s)
			.await
			.expect("snippets")
			.into_iter()
			.map(|t| (t.folder, t.name, t.text))
			.collect::<Vec<_>>();
		found.sort();
		assert_eq!(
			found,
			[
				(
					"Snippets".to_owned(),
					"topten".to_owned(),
					"SELECT TOP (10) * FROM ".to_owned()
				),
				(
					"snippets/Admin".to_owned(),
					"who".to_owned(),
					"EXEC sp_who2;".to_owned()
				),
			]
		);
		let (viewer, _) = tab(Role::Reader).await;
		let v = CallScope::new(&viewer, &cancel);
		assert!(lib.snippets(&v).await.is_ok(), "readers have snippets too");
	}

	#[tokio::test]
	async fn scripts_are_private_and_limited() {
		let store = Arc::new(MemScripts::default());
		let lib = scripts(store.clone());
		let cancel = CancellationToken::new();
		let (mine, _) = tab(Role::Operator).await;
		let theirs = crate::connections::Workspace::new(ssmw_domain::identity::User {
			id: ssmw_domain::UserId(ssmw_domain::Id::from_u128(2)),
			username: ssmw_domain::identity::Username::new("u2").expect("u"),
			display_name: "U2".into(),
			role: Role::Admin,
			disabled: false,
		});
		let me = CallScope::new(&mine, &cancel);
		let them = CallScope::new(&theirs, &cancel);
		let saved = lib.save(&me, path("secret"), "SELECT 1;", false).await.expect("save");
		assert!(matches!(lib.open(&them, saved.id).await, Err(Error::NotFound)));
		assert_eq!(lib.list(&them).await.expect("list"), []);
		assert!(matches!(lib.delete(&them, saved.id).await, Err(Error::NotFound)));

		let big = "x".repeat(ssmw_domain::scripts::MAX_SCRIPT_TEXT + 1);
		assert!(matches!(
			lib.save(&me, path("big"), &big, false).await,
			Err(Error::Invalid(_))
		));

		// A full folder refuses new scripts (another user's fills nothing of mine).
		store.0.lock().expect("lock").push((
			workspace_user(&mine),
			crate::ports::StoredScript {
				info: ssmw_domain::scripts::ScriptInfo {
					id: ssmw_domain::Id::from_u128(500),
					path: path("huge"),
					size: u32::try_from(ssmw_domain::scripts::MAX_SCRIPTS_BYTES).expect("fits"),
					updated_at: ssmw_domain::Timestamp(0),
				},
				sealed_text: crate::ports::SealedSecret(Vec::new()),
			},
		));
		let full = lib.save(&me, path("one more"), "SELECT 1;", false).await;
		assert!(
			matches!(full, Err(Error::Invalid(ref m)) if m.contains("full")),
			"{full:?}"
		);
		lib
			.save(&them, path("one more"), "SELECT 1;", false)
			.await
			.expect("theirs is empty");

		// Readers have query windows, and scripts of their own.
		let (reader, _) = tab(Role::Reader).await;
		let r = CallScope::new(&reader, &cancel);
		assert!(lib.list(&r).await.is_ok());
	}
}
