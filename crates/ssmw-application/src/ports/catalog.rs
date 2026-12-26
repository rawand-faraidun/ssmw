use async_trait::async_trait;
use ssmw_domain::connection::{ServerGroup, ServerRegistration};
use ssmw_domain::{GroupId, LoginProfileId, RegistrationId, Timestamp, UserId};

use super::SealedSecret;
use crate::Result;

/// Persistence of saved servers, their logins, folders and encrypted secrets — always scoped to an owner.
#[async_trait]
pub trait ConnectionCatalog: Send + Sync {
	/// All registrations of `owner`, most recently used first.
	async fn list_registrations(&self, owner: UserId) -> Result<Vec<ServerRegistration>>;
	async fn get_registration(&self, owner: UserId, id: RegistrationId) -> Result<Option<ServerRegistration>>;
	/// Inserts or replaces a registration and its logins. Secrets of removed logins are deleted. `has_secret` on the
	/// given logins is ignored (the catalog computes it).
	async fn save_registration(&self, owner: UserId, registration: &ServerRegistration, now: Timestamp) -> Result<()>;
	async fn delete_registration(&self, owner: UserId, id: RegistrationId) -> Result<bool>;
	/// Records a successful connect (drives "recent" ordering).
	async fn touch_registration(&self, owner: UserId, id: RegistrationId, now: Timestamp) -> Result<()>;

	async fn list_groups(&self, owner: UserId) -> Result<Vec<ServerGroup>>;
	async fn save_group(&self, owner: UserId, group: &ServerGroup) -> Result<()>;
	/// Deletes a folder; its subfolders and servers move to the folder's parent.
	async fn delete_group(&self, owner: UserId, id: GroupId) -> Result<bool>;

	async fn store_secret(&self, owner: UserId, login: LoginProfileId, secret: &SealedSecret) -> Result<()>;
	async fn load_secret(&self, owner: UserId, login: LoginProfileId) -> Result<Option<SealedSecret>>;
	async fn delete_secret(&self, owner: UserId, login: LoginProfileId) -> Result<()>;
}
