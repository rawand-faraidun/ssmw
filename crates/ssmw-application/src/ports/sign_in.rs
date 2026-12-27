//! A sign-in service people have an account at already (OIDC).

use async_trait::async_trait;
use ssmw_domain::Secret;

use super::KnownAs;
use crate::Result;

/// A sign-in that was begun: what the browser brings back is worth nothing without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BegunSignIn {
	/// The page of the service where the person goes.
	pub url: String,
	/// Comes back with them, so that nobody else's sign-in is taken for theirs.
	pub state: Secret,
	/// Comes back in the token.
	pub nonce: Secret,
	/// Proves that whoever has the code began the sign-in (PKCE).
	pub verifier: Secret,
}

/// What the service says about who signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
	pub known: KnownAs,
	/// A name to sign in with, as the service has it; may be empty.
	pub user_name: String,
	pub display_name: String,
	/// Their groups or roles there.
	pub belongs_to: Vec<String>,
}

#[async_trait]
pub trait SignInService: Send + Sync {
	/// `back`: the address of SSMW the person comes back to.
	async fn begin(&self, back: &str) -> Result<BegunSignIn>;
	/// Trades the code the person came back with for who they are, checked.
	async fn finish(&self, back: &str, code: &Secret, begun: &BegunSignIn) -> Result<Person>;
}
