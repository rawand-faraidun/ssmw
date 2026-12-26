use async_trait::async_trait;
use ssmw_domain::identity::{User, Username};
use ssmw_domain::{Timestamp, UserId};

use crate::Result;

/// A user as stored, including the password hash (PHC string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredUser {
	pub user: User,
	pub password_hash: String,
}

/// SSMW accounts.
#[async_trait]
pub trait UserStore: Send + Sync {
	async fn count(&self) -> Result<u64>;
	/// Fails with [`crate::Error::Conflict`] when the user name is taken.
	async fn create(&self, user: &User, password_hash: &str, now: Timestamp) -> Result<()>;
	async fn find_by_username(&self, username: &Username) -> Result<Option<StoredUser>>;
	async fn get(&self, id: UserId) -> Result<Option<User>>;
	async fn list(&self) -> Result<Vec<User>>;
	async fn update(&self, user: &User) -> Result<()>;
	async fn set_password_hash(&self, id: UserId, password_hash: &str) -> Result<()>;
	/// Fails with [`crate::Error::Conflict`] when the name is taken.
	async fn rename(&self, id: UserId, username: &Username) -> Result<()>;
	/// Removes the user and everything they own (saved servers, sessions, history…). Fails with
	/// [`crate::Error::NotFound`] when there is no such user.
	async fn remove(&self, id: UserId) -> Result<()>;
}
