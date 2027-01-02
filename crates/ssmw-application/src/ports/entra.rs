//! Talking to Microsoft Entra ID, which gives the tokens SQL Server takes in place of a password.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use async_trait::async_trait;
use ssmw_domain::entra::{Cloud, Prompt};
use ssmw_domain::{Secret, UserId};

use crate::Result;

/// Which directory of which Azure.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EntraPlace {
	pub cloud: Cloud,
	/// [`ssmw_domain::entra::is_directory`].
	pub directory: String,
}

/// Who signs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntraLogin {
	/// A person, who did it in front of `owner`'s SSMW.
	Person {
		owner: UserId,
		place: EntraPlace,
		/// Their account, as far as it was said.
		account: String,
	},
	/// A program (service principal) with its secret.
	Program {
		place: EntraPlace,
		client_id: String,
		secret: Secret,
	},
	/// The computer SSMW runs on (managed identity).
	Machine { cloud: Cloud, client_id: Option<String> },
}

/// What Entra gave.
#[derive(Debug, Clone)]
pub struct EntraToken {
	pub access: Secret,
	pub lasts: Duration,
	/// Gets the next one, for people.
	pub refresh: Option<Secret>,
}

/// How a person signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntraWay {
	/// In the browser of the computer SSMW runs on.
	Browser,
	/// With a code, in any browser.
	Code,
}

/// A person is signing in: what to show them, and what comes of it. Dropped, it is over.
pub struct StartedSignIn {
	pub prompt: Prompt,
	pub token: Pin<Box<dyn Future<Output = Result<EntraToken>> + Send>>,
}

impl std::fmt::Debug for StartedSignIn {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("StartedSignIn")
	}
}

/// Microsoft Entra ID. Errors say what Entra said, without anything secret.
#[async_trait]
pub trait EntraService: Send + Sync {
	async fn program(&self, place: &EntraPlace, client_id: &str, secret: &Secret) -> Result<EntraToken>;
	async fn machine(&self, cloud: Cloud, client_id: Option<&str>) -> Result<EntraToken>;
	/// The next token of a person. [`crate::Error::EntraSignIn`]: they have to sign in again.
	async fn refresh(&self, place: &EntraPlace, refresh: &Secret) -> Result<EntraToken>;
	async fn start(&self, place: &EntraPlace, account: &str, way: EntraWay) -> Result<StartedSignIn>;
}
