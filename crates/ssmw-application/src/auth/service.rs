//! `SSMW_AUTH_MODE=oidc`: a sign-in service people have an account at already says who they are. SSMW keeps an account
//! for each of them, known by the service's own name for them, so that another person with the same user name or e-mail
//! address never gets it. What belongs to a sign-in while the person is away is sealed in a cookie of their browser.

use std::fmt::Write as _;
use std::sync::Arc;

use ssmw_domain::identity::{Role, User, Username};
use ssmw_domain::{Secret, UserId};

use super::{Auth, AuthMode, IssuedSession, accounts};
use crate::audit::TARGET as AUDIT;
use crate::ports::{BegunSignIn, Person, SealedSecret, SecretVault, SignInService};
use crate::{Error, Result};

/// How long somebody may take on the page of the service, MFA included.
const PATIENCE_MS: i64 = 10 * 60_000;

/// How long they stay signed in, at most: what changed at the service is seen then.
const LASTS_MS: i64 = 12 * 3_600_000;

/// What the cookie is sealed for: no other sealed value opens as one.
const CONTEXT: &[u8] = b"ssmw sign-in with a service";

/// What the service's groups mean here. All empty: everyone it signs in is a reader, and an administrator of SSMW gives
/// them another role.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceRules {
	/// Groups that may sign in; empty: everyone. Administrators and operators may in any case.
	pub allowed: Vec<String>,
	pub admins: Vec<String>,
	pub operators: Vec<String>,
}

impl ServiceRules {
	/// The groups decide about roles, at every sign-in.
	const fn give_roles(&self) -> bool {
		!self.admins.is_empty() || !self.operators.is_empty()
	}

	/// The role somebody gets; `None`: they may not sign in.
	fn role(&self, belongs_to: &[String]) -> Option<Role> {
		let is_in = |list: &[String]| list.iter().any(|g| belongs_to.contains(g));
		if is_in(&self.admins) {
			Some(Role::Admin)
		} else if is_in(&self.operators) {
			Some(Role::Operator)
		} else if self.allowed.is_empty() || is_in(&self.allowed) {
			Some(Role::Reader)
		} else {
			None
		}
	}
}

/// The service, how it is reached, and what it decides.
#[derive(Clone)]
#[allow(missing_debug_implementations, reason = "holds trait objects")]
pub struct SingleSignOn {
	pub service: Arc<dyn SignInService>,
	pub vault: Arc<dyn SecretVault>,
	pub rules: ServiceRules,
	/// Where people come back to.
	pub back: String,
	/// What the button on the sign-in page calls it.
	pub name: String,
}

/// A sign-in that was begun: where the person goes, and what their browser keeps meanwhile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
	pub url: String,
	pub kept: Secret,
	pub seconds: i64,
}

fn hex(bytes: &[u8]) -> String {
	bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
		let _ = write!(out, "{b:02x}");
		out
	})
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
	if !text.is_ascii() || !text.len().is_multiple_of(2) {
		return None;
	}
	(0..text.len())
		.step_by(2)
		.map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
		.collect()
}

/// A user name out of what the service calls someone.
fn user_name(text: &str) -> String {
	let mut name: String = text
		.trim()
		.to_ascii_lowercase()
		.chars()
		.map(|c| {
			if c.is_ascii_alphanumeric() || "._-+@".contains(c) {
				c
			} else {
				'-'
			}
		})
		// Room for a number behind it.
		.take(60)
		.collect();
	if name.trim_matches('-').is_empty() {
		name = "user".into();
	}
	name
}

impl Auth {
	/// What the sign-in page calls the service.
	pub fn service_name(&self) -> Option<&str> {
		self.service.as_ref().map(|s| s.name.as_str())
	}

	fn service(&self) -> Result<&SingleSignOn> {
		self
			.service
			.as_ref()
			.filter(|_| self.mode == AuthMode::Service)
			.ok_or(Error::NotFound)
	}

	/// Sends somebody to the service.
	pub async fn begin_service(&self) -> Result<Started> {
		let sso = self.service()?;
		let begun = sso.service.begin(&sso.back).await?;
		let until = self.clock.now().0 + PATIENCE_MS;
		let (state, nonce, verifier) = (begun.state.expose(), begun.nonce.expose(), begun.verifier.expose());
		let kept = Secret(format!("{until}\n{state}\n{nonce}\n{verifier}"));
		Ok(Started {
			url: begun.url,
			kept: Secret(hex(&sso.vault.seal(kept.expose(), CONTEXT)?.0)),
			seconds: PATIENCE_MS / 1000,
		})
	}

	/// What the browser kept, when it belongs to the sign-in that comes back with `state`.
	fn begun(&self, sso: &SingleSignOn, kept: &str, state: &str) -> Option<BegunSignIn> {
		let sealed = SealedSecret(from_hex(kept)?);
		let text = Secret(sso.vault.open(&sealed, CONTEXT).ok()?);
		let mut parts = text.expose().split('\n');
		let until: i64 = parts.next()?.parse().ok()?;
		let mut next = || parts.next().map(|p| Secret(p.to_owned()));
		let begun = BegunSignIn {
			url: String::new(),
			state: next()?,
			nonce: next()?,
			verifier: next()?,
		};
		let same = super::constant_time_eq(begun.state.expose().as_bytes(), state.as_bytes());
		(until > self.clock.now().0 && same).then_some(begun)
	}

	/// Somebody came back from the service with `code` and `state`. [`Error::Cancelled`]: this isn't the sign-in their
	/// browser began, or it took too long. [`Error::Forbidden`]: the service knows them, but they may not use this SSMW.
	pub async fn finish_service(&self, kept: &str, state: &str, code: &Secret, client: &str) -> Result<IssuedSession> {
		let sso = self.service()?;
		let begun = self.begun(sso, kept, state).ok_or(Error::Cancelled)?;
		let person = sso.service.finish(&sso.back, code, &begun).await?;
		let result = self.known_account(sso, &person).await;
		let (issuer, subject) = (person.known.issuer.as_str(), person.known.subject.as_str());
		match result {
			Ok(user) => {
				let name = user.username.as_str().to_owned();
				let role = accounts::role_code(user.role);
				let issued = self.issue_for(user, LASTS_MS.min(self.policy.absolute_ms)).await?;
				tracing::info!(target: AUDIT, user = name, client, issuer, subject, role, "signed in");
				Ok(issued)
			}
			Err(error) => {
				let account = person.user_name.as_str();
				tracing::warn!(target: AUDIT, user = "-", account, client, issuer, subject, %error, "sign-in refused");
				Err(error)
			}
		}
	}

	/// The account of somebody the service signed in, made when they come for the first time.
	async fn known_account(&self, sso: &SingleSignOn, person: &Person) -> Result<User> {
		let role = sso.rules.role(&person.belongs_to).ok_or(Error::Forbidden)?;
		let _admins = self.admins.lock().await;
		if let Some(mut user) = self.users.find_known(&person.known).await? {
			if user.disabled {
				return Err(Error::Forbidden);
			}
			if sso.rules.give_roles() && user.role != role {
				let was = accounts::role_code(user.role);
				user.role = role;
				self.users.update(&user).await?;
				// The windows they have open go on with the old role otherwise.
				self.sessions.delete_for_user(user.id).await?;
				tracing::info!(
					target: AUDIT, user = user.username.as_str(), was, role = accounts::role_code(role),
					"role changed by the sign-in service"
				);
			}
			return Ok(user);
		}
		// Read-only mode adds no accounts.
		if self.read_only {
			return Err(Error::Forbidden);
		}
		let wanted = user_name(&person.user_name);
		for n in 1..=999 {
			let name = if n == 1 {
				wanted.clone()
			} else {
				format!("{wanted}-{n}")
			};
			let username = Username::new(&name).map_err(|e| Error::Internal(e.to_string()))?;
			if self.users.find_by_username(&username).await?.is_some() {
				continue;
			}
			let user = User {
				id: UserId(self.ids.new_id()),
				display_name: accounts::display_name(&person.display_name, &username)
					.unwrap_or_else(|_| username.as_str().to_owned()),
				username,
				role,
				disabled: false,
			};
			self.users.create_known(&user, &person.known, self.clock.now()).await?;
			tracing::info!(
				target: AUDIT, user = user.username.as_str(), role = accounts::role_code(role),
				"account created for a person of the sign-in service"
			);
			return Ok(user);
		}
		Err(Error::Conflict("no user name is left for them".into()))
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Mutex;

	use async_trait::async_trait;

	use super::super::tests::{Harness, harness};
	use super::*;
	use crate::ports::{KnownAs, UserStore as _};
	use crate::testing::FakeVault;

	/// Signs in whoever it holds.
	struct Fake(Mutex<Person>);

	#[async_trait]
	impl SignInService for Fake {
		async fn begin(&self, back: &str) -> Result<BegunSignIn> {
			Ok(BegunSignIn {
				url: format!("https://id.example.com/?back={back}"),
				state: Secret("state".into()),
				nonce: Secret("nonce".into()),
				verifier: Secret("verifier".into()),
			})
		}

		async fn finish(&self, _back: &str, code: &Secret, begun: &BegunSignIn) -> Result<Person> {
			assert_eq!((begun.nonce.expose(), begun.verifier.expose()), ("nonce", "verifier"));
			if code.expose() != "code" {
				return Err(Error::Connection("refused".into()));
			}
			Ok(self.0.lock().expect("lock").clone())
		}
	}

	fn person(subject: &str, name: &str, groups: &[&str]) -> Person {
		Person {
			known: KnownAs {
				issuer: "https://id.example.com".into(),
				subject: subject.into(),
			},
			user_name: name.into(),
			display_name: "Ana Example".into(),
			belongs_to: groups.iter().map(|g| (*g).to_owned()).collect(),
		}
	}

	fn with(rules: ServiceRules) -> (Harness, Arc<Fake>) {
		let mut h = harness(AuthMode::Service);
		let fake = Arc::new(Fake(Mutex::new(person("1", "Ana@Example.com", &[]))));
		h.auth = h.auth.with_service(SingleSignOn {
			service: fake.clone(),
			vault: Arc::new(FakeVault),
			rules,
			back: "https://ssmw.example.com/back".into(),
			name: "Example".into(),
		});
		(h, fake)
	}

	async fn sign_in(h: &Harness) -> Result<IssuedSession> {
		let started = h.auth.begin_service().await?;
		h.auth
			.finish_service(started.kept.expose(), "state", &Secret("code".into()), "c")
			.await
	}

	fn list(names: &[&str]) -> Vec<String> {
		names.iter().map(|n| (*n).to_owned()).collect()
	}

	#[tokio::test]
	async fn a_person_keeps_their_account_whatever_they_are_called() {
		let (h, fake) = with(ServiceRules::default());
		let first = sign_in(&h).await.expect("in");
		assert_eq!(first.user.username.as_str(), "ana@example.com");
		assert_eq!(
			(first.user.role, first.user.display_name.as_str()),
			(Role::Reader, "Ana Example")
		);
		*fake.0.lock().expect("lock") = person("1", "ana.new@example.com", &[]);
		assert_eq!(sign_in(&h).await.expect("in").user, first.user);
		// Somebody else with her old address is somebody else.
		*fake.0.lock().expect("lock") = person("2", "ana@example.com", &[]);
		let other = sign_in(&h).await.expect("in").user;
		assert_eq!(other.username.as_str(), "ana@example.com-2");
		assert_ne!(other.id, first.user.id);
		// An administrator gives roles when the groups don't.
		let mut operator = first.user.clone();
		operator.role = Role::Operator;
		h.users.update(&operator).await.expect("role");
		*fake.0.lock().expect("lock") = person("1", "x", &[]);
		assert_eq!(sign_in(&h).await.expect("in").user.role, Role::Operator);
		operator.disabled = true;
		h.users.update(&operator).await.expect("disable");
		assert!(matches!(sign_in(&h).await, Err(Error::Forbidden)));
	}

	#[tokio::test]
	async fn groups_give_roles_and_let_in() {
		let (h, fake) = with(ServiceRules {
			allowed: list(&["staff"]),
			admins: list(&["dba"]),
			operators: list(&["dev", "ops"]),
		});
		assert!(matches!(sign_in(&h).await, Err(Error::Forbidden)), "in no group");
		assert_eq!(h.users.count().await.expect("count"), 0);
		for (groups, role) in [
			(&["staff"][..], Role::Reader),
			(&["ops"][..], Role::Operator),
			(&["dev", "dba"][..], Role::Admin),
			(&["staff"][..], Role::Reader),
		] {
			*fake.0.lock().expect("lock") = person("1", "ana", groups);
			let before = h.sessions.0.lock().expect("lock").len();
			let in_now = sign_in(&h).await.expect("in");
			assert_eq!(in_now.user.role, role);
			// A new role ends what was open with the old one.
			assert_eq!(h.sessions.0.lock().expect("lock").len(), 1, "{before}");
		}
		let me = sign_in(&h).await.expect("in").user;
		assert!(!h.auth.has_password(&me).await.expect("asked"));
	}

	#[tokio::test]
	async fn only_the_browser_that_began_comes_back() {
		let (h, _) = with(ServiceRules::default());
		let started = h.auth.begin_service().await.expect("begun");
		let back =
			async |kept: &str, state: &str, code: &str| h.auth.finish_service(kept, state, &Secret(code.into()), "c").await;
		let kept = started.kept.expose();
		assert!(matches!(back(kept, "other", "code").await, Err(Error::Cancelled)));
		assert!(matches!(back("", "state", "code").await, Err(Error::Cancelled)));
		assert!(matches!(back("zz", "state", "code").await, Err(Error::Cancelled)));
		assert!(matches!(back(kept, "state", "wrong").await, Err(Error::Connection(_))));
		assert!(back(kept, "state", "code").await.is_ok());
		h.clock.advance(PATIENCE_MS);
		assert!(
			matches!(back(kept, "state", "code").await, Err(Error::Cancelled)),
			"too late"
		);
	}

	#[tokio::test]
	async fn administrators_can_still_use_their_password() {
		let (h, fake) = with(ServiceRules::default());
		h.auth
			.bootstrap(Some(("root", "long enough pw")))
			.await
			.expect("bootstrap");
		let root = h.auth.login("root", "long enough pw", "c").await.expect("in").user;
		assert!(h.auth.has_password(&root).await.expect("asked"));
		assert!(
			h.auth
				.create_user(&root, "bob", "", Role::Operator, "long enough pw")
				.await
				.is_err()
		);
		let second = h
			.auth
			.create_user(&root, "second", "", Role::Admin, "long enough pw")
			.await
			.expect("another way in");
		let mut less = second.clone();
		less.role = Role::Operator;
		h.users.update(&less).await.expect("role");
		assert!(matches!(
			h.auth.login("second", "long enough pw", "c").await,
			Err(Error::Unauthorized)
		));
		// The account of a person of the service gets no password, and `root` isn't theirs to take.
		*fake.0.lock().expect("lock") = person("1", "root", &[]);
		let ana = sign_in(&h).await.expect("in").user;
		assert_eq!(ana.username.as_str(), "root-2");
		assert!(h.auth.reset_password(&root, ana.id, "long enough pw").await.is_err());
		assert!(h.auth.login("root-2", "!", "c").await.is_err());
	}

	#[test]
	fn names_become_user_names() {
		for (from, to) in [
			("Ana Example", "ana-example"),
			("CORP\\ana", "corp-ana"),
			("شنە", "user"),
			("", "user"),
		] {
			assert_eq!(user_name(from), to);
			assert!(Username::new(to).is_ok());
		}
		assert_eq!(user_name(&"a".repeat(90)).len(), 60);
	}
}
