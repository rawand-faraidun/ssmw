use async_trait::async_trait;
use ssmw_domain::connection::{Audience, ServerGroup, ServerRegistration};
use ssmw_domain::identity::Role;
use ssmw_domain::{GroupId, LoginProfileId, RegistrationId, Timestamp, UserId};

use super::SealedSecret;
use crate::Result;

/// A server that is shared, as its owner has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedRegistration {
	pub owner: UserId,
	/// The owner's user name.
	pub by: String,
	pub with: Audience,
	/// The role of the user who asks as their account has it: with a token that only reads they act as less, and still
	/// find what is shared with them.
	pub asker: Role,
	pub server: ServerRegistration,
}

/// Persistence of saved servers, their logins, folders and encrypted secrets — always scoped to an owner.
#[async_trait]
pub trait ConnectionCatalog: Send + Sync {
	/// All registrations of `owner`: in the order chosen by hand, the others after them, most recently used first.
	async fn list_registrations(&self, owner: UserId) -> Result<Vec<ServerRegistration>>;
	async fn get_registration(&self, owner: UserId, id: RegistrationId) -> Result<Option<ServerRegistration>>;
	/// Inserts or replaces a registration and its logins. Secrets of removed logins are deleted. `has_secret` on the
	/// given logins is ignored (the catalog computes it).
	async fn save_registration(&self, owner: UserId, registration: &ServerRegistration, now: Timestamp) -> Result<()>;
	async fn delete_registration(&self, owner: UserId, id: RegistrationId) -> Result<bool>;
	/// Records a successful connect (drives "recent" ordering).
	async fn touch_registration(&self, owner: UserId, id: RegistrationId, now: Timestamp) -> Result<()>;

	/// Whether some of them have an order chosen by hand.
	async fn ordered_by_hand(&self, owner: UserId) -> Result<bool>;
	/// Keeps this order. The ones not in `ids` come after them by last use, so an empty list goes back to that.
	async fn order_registrations(&self, owner: UserId, ids: &[RegistrationId]) -> Result<()>;

	/// Shares a server with others, or no longer. `false`: `owner` has no such server.
	async fn share_registration(&self, owner: UserId, id: RegistrationId, with: Option<Audience>) -> Result<bool>;
	/// What `owner` shares.
	async fn sharing(&self, owner: UserId) -> Result<Vec<(RegistrationId, Audience)>>;
	/// What others share with `user`, by name: only of those who are administrators now and may sign in.
	async fn shared_registrations(&self, user: UserId) -> Result<Vec<SharedRegistration>>;

	async fn list_groups(&self, owner: UserId) -> Result<Vec<ServerGroup>>;
	async fn save_group(&self, owner: UserId, group: &ServerGroup) -> Result<()>;
	/// Keeps the order of folders beside each other.
	async fn order_groups(&self, owner: UserId, ids: &[GroupId]) -> Result<()>;
	/// Deletes a folder; its subfolders and servers move to the folder's parent.
	async fn delete_group(&self, owner: UserId, id: GroupId) -> Result<bool>;

	async fn store_secret(&self, owner: UserId, login: LoginProfileId, secret: &SealedSecret) -> Result<()>;
	async fn load_secret(&self, owner: UserId, login: LoginProfileId) -> Result<Option<SealedSecret>>;
	async fn delete_secret(&self, owner: UserId, login: LoginProfileId) -> Result<()>;
}
