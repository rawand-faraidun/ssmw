//! SSMW accounts: administrators list, create, change, rename and delete users and reset their passwords; everyone
//! changes their own password. A reset, a role change and disabling end every session of that user (their open windows
//! sign out within the socket's next session check); changing your own password ends every other session of yours.
//! There is always an enabled administrator who can sign in: nobody can disable, demote or delete the last one, nor
//! themselves.
//!
//! The administrator asking is read again from the store on every call: a socket opened before they were demoted or
//! disabled still carries their old role, and must not use it to give it back to themselves. Every call is audited,
//! refusals included (never a password).

use ssmw_domain::UserId;
use ssmw_domain::identity::{Permission, Role, User, Username};

use super::{Auth, AuthMode, MAX_PASSWORD_CHARS, NO_PASSWORD, check_password, hash_token, is_builtin, lock};
use crate::audit::TARGET as AUDIT;
use crate::{Error, Result};

/// What an administrator changes about a user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserChange {
	pub display_name: String,
	pub role: Role,
	pub disabled: bool,
}

const MAX_DISPLAY_NAME_CHARS: usize = 100;

pub(super) fn display_name(name: &str, username: &Username) -> Result<String> {
	let name = name.trim();
	if name.chars().count() > MAX_DISPLAY_NAME_CHARS {
		return Err(Error::Invalid(format!(
			"the display name can have at most {MAX_DISPLAY_NAME_CHARS} characters"
		)));
	}
	if name.chars().any(|c| c.is_control() || is_format(c)) {
		return Err(Error::Invalid(
			"the display name can't contain control or direction characters".into(),
		));
	}
	Ok(if name.is_empty() {
		username.as_str().to_owned()
	} else {
		name.to_owned()
	})
}

/// Invisible formatting characters (Unicode `Cf`: direction overrides, zero-width marks) that could make one name look
/// like another's.
const fn is_format(c: char) -> bool {
	matches!(
		c,
		'\u{ad}'
			| '\u{600}'..='\u{605}'
			| '\u{61c}'
			| '\u{6dd}'
			| '\u{70f}'
			| '\u{180e}'
			| '\u{200b}'..='\u{200f}'
			| '\u{202a}'..='\u{202e}'
			| '\u{2060}'..='\u{2064}'
			| '\u{2066}'..='\u{206f}'
			| '\u{feff}'
			| '\u{fff9}'..='\u{fffb}'
			| '\u{e0001}'
			| '\u{e0020}'..='\u{e007f}'
	)
}

fn username(text: &str) -> Result<Username> {
	Username::new(text).map_err(|e| Error::Invalid(e.to_string()))
}

/// An enabled administrator who can sign in (the built-in user of `SSMW_AUTH_MODE=none` has no password).
fn is_active_admin(user: &User) -> bool {
	matches!(user.role, Role::Admin) && !user.disabled && !is_builtin(user)
}

/// The audit trail of an account action, success or refusal.
fn audit<T>(action: &str, actor: &User, target: &str, change: &str, result: &Result<T>) {
	let by = actor.username.as_str();
	match result {
		Ok(_) => tracing::info!(target: AUDIT, user = by, account = target, change, "{action}"),
		Err(e) => tracing::warn!(target: AUDIT, user = by, account = target, change, error = %e, "{action}: refused"),
	}
}

impl Auth {
	/// Account management needs SSMW's own sign-in, and an administrator, as stored now (not as when their socket
	/// opened). Returns them.
	async fn administer(&self, actor: &User) -> Result<User> {
		// In read-only mode nobody manages accounts, whatever the store says about them.
		if self.read_only || !actor.role.allows(Permission::Administer) {
			return Err(Error::Forbidden);
		}
		if self.mode == AuthMode::None {
			return Err(Error::Invalid(
				"accounts are managed only with sign-in on (SSMW_AUTH_MODE=local, oidc or proxy)".into(),
			));
		}
		match self.users.get(actor.id).await? {
			Some(now) if !now.disabled && now.role.allows(Permission::Administer) => Ok(now),
			_ => Err(Error::Forbidden),
		}
	}

	/// `actor` as the store has them now (as they act: see read-only mode), for a check that mustn't trust a role
	/// an open socket saw up to 30 s ago. With sign-in off, the built-in user as is.
	pub async fn current(&self, actor: &User) -> Result<User> {
		if self.mode == AuthMode::None {
			return Ok(self.acting(actor.clone()));
		}
		match self.users.get(actor.id).await? {
			Some(now) if !now.disabled => Ok(self.acting(now)),
			_ => Err(Error::Unauthorized),
		}
	}

	/// Whether they can sign in with a password: not whom a proxy or a sign-in service signs in.
	pub async fn has_password(&self, user: &User) -> Result<bool> {
		let stored = self.users.find_by_username(&user.username).await?;
		Ok(self.mode.has_sign_in() && stored.is_some_and(|s| s.user.id == user.id && s.password_hash != NO_PASSWORD))
	}

	async fn existing(&self, id: UserId) -> Result<User> {
		self.users.get(id).await?.ok_or(Error::NotFound)
	}

	/// Whether an enabled administrator other than `id` exists.
	async fn other_admin(&self, id: UserId) -> Result<bool> {
		Ok(
			self
				.users
				.list()
				.await?
				.iter()
				.any(|u| u.id != id && is_active_admin(u)),
		)
	}

	/// Every account, by user name.
	pub async fn users(&self, actor: &User) -> Result<Vec<User>> {
		self.administer(actor).await?;
		self.users.list().await
	}

	pub async fn create_user(&self, actor: &User, name: &str, display: &str, role: Role, password: &str) -> Result<User> {
		let result = self.try_create_user(actor, name, display, role, password).await;
		audit("account created", actor, name, role_code(role), &result);
		result
	}

	async fn try_create_user(&self, actor: &User, name: &str, display: &str, role: Role, password: &str) -> Result<User> {
		self.administer(actor).await?;
		if self.mode == AuthMode::Service && role != Role::Admin {
			return Err(Error::Invalid(
				"people come from the sign-in service; here you add administrators who can also sign in with a password".into(),
			));
		}
		self.new_user(name, display, role, password).await
	}

	async fn new_user(&self, name: &str, display: &str, role: Role, password: &str) -> Result<User> {
		let username = username(name)?;
		let display_name = display_name(display, &username)?;
		let hash = self.new_hash(password).await?;
		let user = User {
			id: UserId(self.ids.new_id()),
			display_name,
			username,
			role,
			disabled: false,
		};
		self.users.create(&user, &hash, self.clock.now()).await?;
		Ok(user)
	}

	/// Changes a user's display name, role or whether they can sign in.
	pub async fn change_user(&self, actor: &User, id: UserId, change: UserChange) -> Result<User> {
		let what = format!(
			"role {}{}",
			role_code(change.role),
			if change.disabled { ", disabled" } else { "" }
		);
		let result = self.try_change_user(actor, id, change).await;
		audit("account changed", actor, &id.to_string(), &what, &result);
		result
	}

	async fn try_change_user(&self, actor: &User, id: UserId, change: UserChange) -> Result<User> {
		let actor = self.administer(actor).await?;
		// One change to the administrators at a time: two admins demoting each other at once both see the other.
		let _admins = self.admins.lock().await;
		let before = self.existing(id).await?;
		let mut after = before.clone();
		after.display_name = display_name(&change.display_name, &before.username)?;
		after.role = change.role;
		after.disabled = change.disabled;
		let loses_admin = is_active_admin(&before) && !is_active_admin(&after);
		if loses_admin && id == actor.id {
			return Err(Error::Invalid(
				"you can't disable yourself or take away your own administrator role".into(),
			));
		}
		if loses_admin && !self.other_admin(id).await? {
			return Err(Error::Conflict("SSMW needs at least one enabled administrator".into()));
		}
		self.users.update(&after).await?;
		// Sessions carry the role they started with: a new role, or no access at all, starts with a new sign-in.
		if before.role != after.role || after.disabled && !before.disabled {
			self.sessions.delete_for_user(id).await?;
		}
		Ok(after)
	}

	/// Gives a user another sign-in name (sessions stay).
	pub async fn rename_user(&self, actor: &User, id: UserId, name: &str) -> Result<User> {
		let result = self.try_rename_user(actor, id, name).await;
		audit("account renamed", actor, &id.to_string(), name, &result);
		result
	}

	async fn try_rename_user(&self, actor: &User, id: UserId, name: &str) -> Result<User> {
		self.administer(actor).await?;
		let mut user = self.existing(id).await?;
		let username = username(name)?;
		// The proxy goes on sending the old name: they would be someone else at their next request.
		if self.mode == AuthMode::Proxy && id == actor.id && username != user.username {
			return Err(Error::Invalid(
				"behind a sign-in proxy your user name is the one it sends: you can't rename yourself".into(),
			));
		}
		self.users.rename(id, &username).await?;
		if user.display_name == user.username.as_str() {
			user.display_name = username.as_str().to_owned();
			user.username = username;
			self.users.update(&user).await?;
		} else {
			user.username = username;
		}
		Ok(user)
	}

	/// Deletes a user with everything they own (saved servers, scripts, history), ending their sessions.
	pub async fn delete_user(&self, actor: &User, id: UserId) -> Result<()> {
		let result = self.try_delete_user(actor, id).await;
		audit("account deleted", actor, &id.to_string(), "", &result);
		result
	}

	async fn try_delete_user(&self, actor: &User, id: UserId) -> Result<()> {
		self.administer(actor).await?;
		let _admins = self.admins.lock().await;
		if id == actor.id {
			return Err(Error::Invalid("you can't delete yourself".into()));
		}
		let user = self.existing(id).await?;
		if is_active_admin(&user) && !self.other_admin(id).await? {
			return Err(Error::Conflict("SSMW needs at least one enabled administrator".into()));
		}
		self.sessions.delete_for_user(id).await?;
		self.users.remove(id).await
	}

	/// Sets another user's password (they have forgotten theirs) and ends their sessions.
	pub async fn reset_password(&self, actor: &User, id: UserId, password: &str) -> Result<()> {
		let result = self.try_reset_password(actor, id, password).await;
		audit("account password reset", actor, &id.to_string(), "", &result);
		result
	}

	async fn try_reset_password(&self, actor: &User, id: UserId, password: &str) -> Result<()> {
		self.administer(actor).await?;
		if !self.mode.has_sign_in() {
			return Err(Error::Invalid(
				"behind a sign-in proxy SSMW accounts have no passwords: the proxy signs people in".into(),
			));
		}
		if id == actor.id {
			return Err(Error::Invalid("change your own password with your current one".into()));
		}
		let user = self.existing(id).await?;
		if self.mode == AuthMode::Service && !self.has_password(&user).await? {
			return Err(Error::Invalid(
				"the sign-in service signs them in: they have no password here".into(),
			));
		}
		check_password(password)?;
		let hash = self.hasher.hash(password).await?;
		self.users.set_password_hash(id, &hash).await?;
		self.sessions.delete_for_user(id).await?;
		// Whoever had their password may have made tokens with it.
		self.tokens.remove_tokens(id).await?;
		// They can sign in with the new password at once, even if they had locked themselves out guessing.
		lock(&self.limiter)?.success(&format!("user:{}", user.username.as_str()));
		Ok(())
	}

	/// Changes the signed-in user's own password, given the current one. Every other session of theirs ends; `token`'s
	/// (the one asking) stays, so the page that asked keeps working.
	pub async fn change_password(&self, actor: &User, token: &str, current: &str, new: &str) -> Result<()> {
		let result = self.try_change_password(actor, token, current, new).await;
		audit("own password change", actor, actor.username.as_str(), "", &result);
		result
	}

	async fn try_change_password(&self, actor: &User, token: &str, current: &str, new: &str) -> Result<()> {
		if !self.mode.has_sign_in() {
			return Err(Error::Invalid(
				"passwords are used only with sign-in on (SSMW_AUTH_MODE=local or oidc)".into(),
			));
		}
		if self.read_only {
			return Err(Error::Invalid(
				"SSMW is read-only (SSMW_READ_ONLY): passwords change when it is off again".into(),
			));
		}
		let now = self.clock.now();
		let key = format!("password:{}", actor.id);
		if let Some(ms) = lock(&self.limiter)?.retry_after(&key, now) {
			return Err(Error::Invalid(format!(
				"too many attempts; try again in {} s",
				(ms + 999) / 1000
			)));
		}
		let stored = self
			.users
			.find_by_username(&actor.username)
			.await?
			.filter(|s| s.user.id == actor.id && !s.user.disabled)
			.ok_or(Error::Unauthorized)?;
		let ok = current.len() <= MAX_PASSWORD_CHARS * 4
			&& self
				.hasher
				.verify(current, &stored.password_hash)
				.await
				.unwrap_or(false);
		if !ok {
			lock(&self.limiter)?.failure(&key, now);
			return Err(Error::Invalid("the current password is wrong".into()));
		}
		lock(&self.limiter)?.success(&key);
		check_password(new)?;
		if new == current {
			return Err(Error::Invalid("the new password is the same as the current one".into()));
		}
		let hash = self.hasher.hash(new).await?;
		self.users.set_password_hash(actor.id, &hash).await?;
		self.sessions.delete_others(actor.id, &hash_token(token)).await
	}

	/// `ssmw admin create-user`, run on the SSMW host (whoever can run it there owns the data directory anyway): no
	/// signed-in administrator needed. Audited as `console`.
	pub async fn console_create_user(&self, name: &str, display: &str, role: Role, password: &str) -> Result<User> {
		let result = self.console_create(name, display, role, password).await;
		console_audit("account created", name, role_code(role), &result);
		result
	}

	/// `ssmw admin reset-password`: a new password for a locked-out user, from the SSMW host; `enable` also lets a
	/// disabled account sign in again. Their sessions end.
	pub async fn console_reset_password(&self, name: &str, password: &str, enable: bool) -> Result<User> {
		let result = self.console_reset(name, password, enable).await;
		let change = match &result {
			Ok((_, true)) => "enabled again",
			Ok((user, false)) if user.disabled => "still disabled",
			_ => "",
		};
		let result = result.map(|(user, _)| user);
		console_audit("account password reset", name, change, &result);
		result
	}

	async fn console_create(&self, name: &str, display: &str, role: Role, password: &str) -> Result<User> {
		// The first administrator comes from setup, which also adopts what was saved while sign-in was off.
		if self.needs_setup().await? {
			return Err(Error::Invalid(
				"SSMW has no account yet: start it with SSMW_AUTH_MODE=local and SSMW_ADMIN_USER / SSMW_ADMIN_PASSWORD, \
				 or open the setup link from its log"
					.into(),
			));
		}
		self.new_user(name, display, role, password).await
	}

	/// The user with their new password, and whether they were enabled again.
	async fn console_reset(&self, name: &str, password: &str, enable: bool) -> Result<(User, bool)> {
		let username = username(name)?;
		let mut user = self
			.users
			.find_by_username(&username)
			.await?
			.ok_or(Error::NotFound)?
			.user;
		if is_builtin(&user) {
			return Err(Error::Invalid(
				"the built-in user of SSMW_AUTH_MODE=none has no password; with sign-in on, setup takes it over".into(),
			));
		}
		check_password(password)?;
		let hash = self.hasher.hash(password).await?;
		self.users.set_password_hash(user.id, &hash).await?;
		let enabled = enable && user.disabled;
		if enabled {
			user.disabled = false;
			self.users.update(&user).await?;
		}
		self.sessions.delete_for_user(user.id).await?;
		self.tokens.remove_tokens(user.id).await?;
		Ok((user, enabled))
	}
}

/// The audit trail of an account action from the command line.
fn console_audit<T>(action: &str, target: &str, change: &str, result: &Result<T>) {
	let user = "console";
	match result {
		Ok(_) => tracing::info!(target: AUDIT, user, account = target, change, "{action}"),
		Err(e) => tracing::warn!(target: AUDIT, user, account = target, change, error = %e, "{action}: refused"),
	}
}

pub(super) const fn role_code(role: Role) -> &'static str {
	match role {
		Role::Reader => "reader",
		Role::Operator => "operator",
		Role::Admin => "admin",
	}
}
