//! API tokens: a program signs in as the user who made the token, for the API (`/api/v1`) and nothing else.

use ssmw_domain::identity::{ApiToken, Role, User};
use ssmw_domain::{ApiTokenId, Secret, Timestamp};

use super::{Auth, AuthMode, TOUCH_EVERY_MS, hash_token};
use crate::audit::TARGET as AUDIT;
use crate::{Error, Result};

/// How every token starts, so that people and scanners know one when they see it.
const PREFIX: &str = "ssmw_";

const DAY_MS: i64 = 86_400_000;

/// A token just made: the only time it is seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewToken {
	pub token: ApiToken,
	pub text: Secret,
}

impl Auth {
	fn tokens_possible(&self) -> Result<()> {
		if self.mode == AuthMode::None {
			return Err(Error::Invalid(
				"API tokens need sign-in on (SSMW_AUTH_MODE=local, oidc or proxy)".into(),
			));
		}
		Ok(())
	}

	/// The user's own tokens.
	pub async fn api_tokens(&self, user: &User) -> Result<Vec<ApiToken>> {
		self.tokens_possible()?;
		self.tokens.tokens(user.id).await
	}

	/// Makes a token for the user who asks (audited).
	pub async fn create_api_token(&self, user: &User, name: &str, days: u16, reads_only: bool) -> Result<NewToken> {
		let result = self.try_create_api_token(user, name, days, reads_only).await;
		let by = user.username.as_str();
		match &result {
			Ok(made) => {
				let (id, name) = (made.token.id, made.token.name.as_str());
				tracing::info!(target: AUDIT, user = by, token = %id, name, days, reads_only, "API token created");
			}
			Err(e) => tracing::warn!(target: AUDIT, user = by, days, reads_only, error = %e, "API token created: refused"),
		}
		result
	}

	async fn try_create_api_token(&self, user: &User, name: &str, days: u16, reads_only: bool) -> Result<NewToken> {
		self.tokens_possible()?;
		let user = self.current(user).await?;
		let name = name.trim();
		let length = name.chars().count();
		if length == 0 || length > ApiToken::MAX_NAME_CHARS || name.chars().any(char::is_control) {
			return Err(Error::Invalid(format!(
				"a token needs a name of at most {} characters",
				ApiToken::MAX_NAME_CHARS
			)));
		}
		if days == 0 || days > ApiToken::MAX_DAYS {
			return Err(Error::Invalid(format!(
				"a token lasts 1 to {} days",
				ApiToken::MAX_DAYS
			)));
		}
		if self.tokens.tokens(user.id).await?.len() >= ApiToken::MOST {
			return Err(Error::Conflict(format!(
				"you have {} tokens already: delete one first",
				ApiToken::MOST
			)));
		}
		let text = Secret(format!("{PREFIX}{}", self.random_token()));
		let now = self.clock.now();
		let token = ApiToken {
			id: ApiTokenId(self.ids.new_id()),
			name: name.to_owned(),
			reads_only,
			created_at: now,
			expires_at: Timestamp(now.0 + i64::from(days) * DAY_MS),
			last_used_at: None,
		};
		self
			.tokens
			.add_token(user.id, &token, &hash_token(text.expose()))
			.await?;
		Ok(NewToken { token, text })
	}

	/// Deletes one of the user's own tokens (audited).
	pub async fn delete_api_token(&self, user: &User, id: ApiTokenId) -> Result<()> {
		self.tokens_possible()?;
		if !self.tokens.remove_token(user.id, id).await? {
			return Err(Error::NotFound);
		}
		tracing::info!(target: AUDIT, user = user.username.as_str(), token = %id, "API token deleted");
		Ok(())
	}

	/// Who a program acts as; `None`: no such token, or it is over, or its user can't sign in any more.
	pub async fn authenticate_api(&self, text: &str) -> Result<Option<User>> {
		if self.mode == AuthMode::None || !text.starts_with(PREFIX) || text.len() > 128 {
			return Ok(None);
		}
		let Some((user, token)) = self.tokens.find_token(&hash_token(text)).await? else {
			return Ok(None);
		};
		let now = self.clock.now();
		if token.expires_at <= now {
			return Ok(None);
		}
		let Some(mut user) = self.users.get(user).await?.filter(|u| !u.disabled) else {
			return Ok(None);
		};
		if token.last_used_at.is_none_or(|used| now.0 - used.0 >= TOUCH_EVERY_MS) {
			self.tokens.token_used(token.id, now).await?;
		}
		if token.reads_only {
			user.role = Role::Reader;
		}
		Ok(Some(self.acting(user)))
	}
}

#[cfg(test)]
mod tests {
	use super::super::tests::{admin, harness};
	use super::*;
	use crate::ports::UserStore as _;

	#[tokio::test]
	async fn a_token_acts_as_its_user_until_it_ends() {
		let h = harness(AuthMode::Local);
		let ana = admin(&h).await.user;
		let made = h
			.auth
			.create_api_token(&ana, " nightly ", 2, false)
			.await
			.expect("made");
		assert_eq!(made.token.name, "nightly");
		assert!(made.text.expose().starts_with("ssmw_") && made.text.expose().len() == 69);
		let who = async |text: &str| h.auth.authenticate_api(text).await.expect("asked");
		assert_eq!(who(made.text.expose()).await, Some(ana.clone()));
		assert_eq!(who("ssmw_0000").await, None);
		assert_eq!(who("").await, None);
		// A session is no token, and a token is no session.
		assert!(
			h.auth
				.authenticate(Some(made.text.expose()))
				.await
				.expect("asked")
				.is_none()
		);

		let reads = h.auth.create_api_token(&ana, "reports", 366, true).await.expect("made");
		assert_eq!(who(reads.text.expose()).await.map(|u| u.role), Some(Role::Reader));
		assert!(
			h.auth
				.api_tokens(&ana)
				.await
				.expect("list")
				.iter()
				.all(|t| t.last_used_at.is_some())
		);

		h.clock.advance(2 * DAY_MS);
		assert_eq!(who(made.text.expose()).await, None, "over");
		assert!(who(reads.text.expose()).await.is_some());
		let mut gone = ana.clone();
		gone.disabled = true;
		h.users.update(&gone).await.expect("disable");
		assert_eq!(who(reads.text.expose()).await, None, "disabled");
	}

	#[tokio::test]
	async fn tokens_have_limits_and_belong_to_their_user() {
		let h = harness(AuthMode::Local);
		let ana = admin(&h).await.user;
		for (name, days) in [("", 1), ("x", 0), ("x", 367), ("a\nb", 1)] {
			assert!(
				h.auth.create_api_token(&ana, name, days, true).await.is_err(),
				"{name} {days}"
			);
		}
		let mut last = None;
		for n in 0..ApiToken::MOST {
			last = Some(
				h.auth
					.create_api_token(&ana, &format!("t{n}"), 1, true)
					.await
					.expect("made"),
			);
		}
		assert!(matches!(
			h.auth.create_api_token(&ana, "more", 1, true).await,
			Err(Error::Conflict(_))
		));
		let last = last.expect("one").token.id;
		let bob = h
			.auth
			.create_user(&ana, "bob", "", Role::Operator, "long enough pw")
			.await
			.expect("bob");
		assert!(matches!(
			h.auth.delete_api_token(&bob, last).await,
			Err(Error::NotFound)
		));
		h.auth.delete_api_token(&ana, last).await.expect("deleted");

		// A new password from an administrator ends what was made with the old one.
		let made = h.auth.create_api_token(&bob, "b", 1, true).await.expect("made");
		h.auth
			.reset_password(&ana, bob.id, "another long pw")
			.await
			.expect("reset");
		assert_eq!(h.auth.authenticate_api(made.text.expose()).await.expect("asked"), None);
	}

	#[tokio::test]
	async fn without_sign_in_there_are_no_tokens() {
		let h = harness(AuthMode::None);
		h.auth.bootstrap(None).await.expect("bootstrap");
		let me = h.auth.authenticate(None).await.expect("asked").expect("local");
		assert!(h.auth.create_api_token(&me, "x", 1, true).await.is_err());
		assert!(h.auth.authenticate_api("ssmw_x").await.expect("asked").is_none());
	}
}
