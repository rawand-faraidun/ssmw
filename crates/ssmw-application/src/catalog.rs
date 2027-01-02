//! Connection Catalog use cases: Connections Home (saved servers, logins, folders) and their secrets.

use std::sync::Arc;

use ssmw_domain::connection::{Audience, ServerGroup, ServerRegistration, SharedServer};
use ssmw_domain::identity::{Permission, User};
use ssmw_domain::{GroupId, Id, LoginProfileId, RegistrationId, Secret, UserId};

use crate::audit::TARGET as AUDIT;
use crate::ports::{Clock, ConnectionCatalog, IdGenerator, SecretVault};
use crate::{Error, Result};

/// The nil id asks the catalog to assign a fresh one (new server, login or folder).
pub const NEW: Id = Id::from_u128(0);

/// Saved servers and folders of the signed-in user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home {
	pub servers: Vec<ServerRegistration>,
	pub groups: Vec<ServerGroup>,
	/// The servers are in an order chosen by hand, not by last use.
	pub by_hand: bool,
	/// Which of them others may use.
	pub sharing: Vec<(RegistrationId, Audience)>,
	/// Servers others share with the user.
	pub shared: Vec<SharedServer>,
}

/// A server someone connects to: their own, or one that is shared with them.
#[derive(Debug, Clone)]
pub(crate) struct Usable {
	/// Whose secrets open it.
	pub(crate) owner: UserId,
	/// The owner's user name, when it is somebody else's.
	pub(crate) shared_by: Option<String>,
	pub(crate) server: ServerRegistration,
}

pub struct Catalog {
	store: Arc<dyn ConnectionCatalog>,
	vault: Arc<dyn SecretVault>,
	clock: Arc<dyn Clock>,
	ids: Arc<dyn IdGenerator>,
}

impl std::fmt::Debug for Catalog {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Catalog")
	}
}

/// AEAD context binding a sealed secret to its owner and login.
fn context(owner: UserId, login: LoginProfileId) -> Vec<u8> {
	crate::vault_key::context(
		crate::ports::SealedKind::LoginSecret,
		&owner.to_string(),
		&login.to_string(),
	)
}

impl Catalog {
	pub fn new(
		store: Arc<dyn ConnectionCatalog>,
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

	pub async fn home(&self, user: &User) -> Result<Home> {
		Ok(Home {
			servers: self.store.list_registrations(user.id).await?,
			groups: self.store.list_groups(user.id).await?,
			by_hand: self.store.ordered_by_hand(user.id).await?,
			sharing: self.store.sharing(user.id).await?,
			shared: self
				.shared_with(user)
				.await?
				.into_iter()
				.filter_map(|u| {
					Some(SharedServer {
						by: u.shared_by?,
						server: u.server,
					})
				})
				.collect(),
		})
	}

	/// What others share with the user, as others get it.
	pub(crate) async fn shared_with(&self, user: &User) -> Result<Vec<Usable>> {
		let all = self.store.shared_registrations(user.id).await?;
		let theirs = all.into_iter().filter(|s| s.with.includes(s.asker));
		Ok(
			theirs
				.filter_map(|s| {
					Some(Usable {
						owner: s.owner,
						shared_by: Some(s.by),
						server: s.server.for_others()?,
					})
				})
				.collect(),
		)
	}

	/// A server the user may connect to.
	pub(crate) async fn usable(&self, user: &User, id: RegistrationId) -> Result<Usable> {
		if let Some(server) = self.store.get_registration(user.id, id).await? {
			return Ok(Usable {
				owner: user.id,
				shared_by: None,
				server,
			});
		}
		let shared = self.shared_with(user).await?;
		shared.into_iter().find(|u| u.server.id == id).ok_or(Error::NotFound)
	}

	/// Shares one of the user's servers with others, or no longer (audited).
	pub async fn share_server(&self, user: &User, id: RegistrationId, with: Option<Audience>) -> Result<()> {
		let result = self.try_share(user, id, with).await;
		let (by, with) = (user.username.as_str(), with.map_or("nobody", Audience::code));
		match &result {
			Ok(server) => tracing::info!(target: AUDIT, user = by, server, with, "server shared"),
			Err(e) => {
				tracing::warn!(target: AUDIT, user = by, server = %id, with, error = %e, "server shared: refused");
			}
		}
		result.map(drop)
	}

	async fn try_share(&self, user: &User, id: RegistrationId, with: Option<Audience>) -> Result<String> {
		if !user.role.allows(Permission::Administer) {
			return Err(Error::Forbidden);
		}
		let server = self.get(user, id).await?;
		if with.is_some() && server.clone().for_others().is_none() {
			return Err(Error::Invalid(
				"nobody else could connect: save a login with its password in this server first".into(),
			));
		}
		if !self.store.share_registration(user.id, id, with).await? {
			return Err(Error::NotFound);
		}
		Ok(server.name.to_string())
	}

	pub async fn get(&self, user: &User, id: RegistrationId) -> Result<ServerRegistration> {
		self.store.get_registration(user.id, id).await?.ok_or(Error::NotFound)
	}

	/// Creates or updates a server. `secrets` are new passwords for logins (by id after id assignment, so new logins
	/// pass their position: secrets are matched by the login's index in `registration.logins`).
	pub async fn save_server(
		&self,
		user: &User,
		mut registration: ServerRegistration,
		secrets: Vec<(usize, Secret)>,
	) -> Result<ServerRegistration> {
		if registration.id.0 == NEW {
			registration.id = RegistrationId(self.ids.new_id());
		}
		let default_index = registration
			.default_login
			.and_then(|d| registration.logins.iter().position(|l| l.id == d));
		for login in &mut registration.logins {
			if login.id.0 == NEW {
				login.id = LoginProfileId(self.ids.new_id());
			}
		}
		if let Some(i) = default_index {
			registration.default_login = Some(registration.logins[i].id);
		}
		registration.validate().map_err(|e| Error::Invalid(e.to_string()))?;
		// Another way to sign in: what was kept for the old one goes first.
		if let Some(was) = self.store.get_registration(user.id, registration.id).await? {
			for login in &registration.logins {
				let changed = was
					.logins
					.iter()
					.any(|l| l.id == login.id && !l.auth.shares_secret_with(&login.auth));
				if changed {
					self.store.delete_secret(user.id, login.id).await?;
				}
			}
		}
		self
			.store
			.save_registration(user.id, &registration, self.clock.now())
			.await?;
		for (index, secret) in secrets {
			let login = registration
				.logins
				.get(index)
				.ok_or_else(|| Error::Invalid("secret for unknown login".into()))?;
			// Nothing is typed for the ways without a password: a left over one must not take the place of what keeps
			// a person signed in, which goes to Entra.
			if !login.remember_secret || !login.auth.can_remember_secret() || !login.auth.needs_secret() {
				continue;
			}
			let sealed = self.vault.seal(secret.expose(), &context(user.id, login.id))?;
			self.store.store_secret(user.id, login.id, &sealed).await?;
		}
		self.get(user, registration.id).await
	}

	pub async fn delete_server(&self, user: &User, id: RegistrationId) -> Result<()> {
		if self.store.delete_registration(user.id, id).await? {
			Ok(())
		} else {
			Err(Error::NotFound)
		}
	}

	/// Keeps an order chosen by hand; an empty one goes back to the last use.
	pub async fn order_servers(&self, user: &User, ids: &[RegistrationId]) -> Result<()> {
		self.store.order_registrations(user.id, ids).await
	}

	pub async fn order_groups(&self, user: &User, ids: &[GroupId]) -> Result<()> {
		self.store.order_groups(user.id, ids).await
	}

	pub async fn save_group(&self, user: &User, mut group: ServerGroup) -> Result<ServerGroup> {
		if group.id.0 == NEW {
			group.id = GroupId(self.ids.new_id());
		}
		self.store.save_group(user.id, &group).await?;
		Ok(group)
	}

	pub async fn delete_group(&self, user: &User, id: GroupId) -> Result<()> {
		if self.store.delete_group(user.id, id).await? {
			Ok(())
		} else {
			Err(Error::NotFound)
		}
	}

	/// Decrypts the saved secret of a login, if one is stored.
	pub async fn stored_secret(&self, user: &User, login: LoginProfileId) -> Result<Option<Secret>> {
		self.secret_of(user.id, login).await
	}

	/// The same for a login of `owner`, who may be somebody else ([`Self::usable`]).
	pub(crate) async fn secret_of(&self, owner: UserId, login: LoginProfileId) -> Result<Option<Secret>> {
		let Some(sealed) = self.store.load_secret(owner, login).await? else {
			return Ok(None);
		};
		self
			.vault
			.open(&sealed, &context(owner, login))
			.map(|s| Some(Secret(s)))
	}

	/// Keeps a secret of a login that is saved already.
	pub(crate) async fn keep_secret(&self, user: &User, login: LoginProfileId, secret: &Secret) -> Result<()> {
		let sealed = self.vault.seal(secret.expose(), &context(user.id, login))?;
		self.store.store_secret(user.id, login, &sealed).await
	}

	pub(crate) async fn touch(&self, user: &User, id: RegistrationId) -> Result<()> {
		self.store.touch_registration(user.id, id, self.clock.now()).await
	}
}
