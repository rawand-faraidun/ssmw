use async_trait::async_trait;
use ssmw_domain::identity::{ApiToken, User, Username};
use ssmw_domain::{ApiTokenId, Timestamp, UserId};

use super::TokenHash;
use crate::Result;

/// A user as stored, including the password hash (PHC string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredUser {
	pub user: User,
	pub password_hash: String,
}

/// How a sign-in service knows a person: its own address and a name it never gives to anybody else. Never an e-mail
/// address, which can change hands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownAs {
	pub issuer: String,
	pub subject: String,
}

/// SSMW accounts.
#[async_trait]
pub trait UserStore: Send + Sync {
	async fn count(&self) -> Result<u64>;
	/// Fails with [`crate::Error::Conflict`] when the user name is taken.
	async fn create(&self, user: &User, password_hash: &str, now: Timestamp) -> Result<()>;
	/// An account for a person a sign-in service knows; it has no password.
	async fn create_known(&self, user: &User, known: &KnownAs, now: Timestamp) -> Result<()>;
	async fn find_known(&self, known: &KnownAs) -> Result<Option<User>>;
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

/// Tokens programs sign in with, by the hash of each.
#[async_trait]
pub trait TokenStore: Send + Sync {
	async fn add_token(&self, user: UserId, token: &ApiToken, hash: &TokenHash) -> Result<()>;
	/// The user's tokens, the newest first.
	async fn tokens(&self, user: UserId) -> Result<Vec<ApiToken>>;
	async fn find_token(&self, hash: &TokenHash) -> Result<Option<(UserId, ApiToken)>>;
	async fn token_used(&self, id: ApiTokenId, now: Timestamp) -> Result<()>;
	/// `false`: the user has no such token.
	async fn remove_token(&self, user: UserId, id: ApiTokenId) -> Result<bool>;
	async fn remove_tokens(&self, user: UserId) -> Result<()>;
}
