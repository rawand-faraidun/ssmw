use async_trait::async_trait;
use rusqlite::{Connection, OptionalExtension, params};
use ssmw_application::ports::{ConnectionCatalog, SealedSecret, SharedRegistration};
use ssmw_application::{Error, Result};
use ssmw_domain::connection::{Audience, LoginProfile, ServerGroup, ServerRegistration};
use ssmw_domain::{GroupId, LoginProfileId, Name, RegistrationId, ServerAddress, Timestamp, UserId};

use crate::{SqliteStore, from_json, json, storage};

fn parse_id<T: std::str::FromStr>(text: &str) -> Result<T> {
	text.parse().map_err(|_| Error::Storage(format!("bad id `{text}`")))
}

fn parse_opt_id<T: std::str::FromStr>(text: Option<&str>) -> Result<Option<T>> {
	text.map(parse_id).transpose()
}

fn audience(code: &str) -> Result<Audience> {
	Audience::parse(code).ok_or_else(|| Error::Storage(format!("unknown audience `{code}`")))
}

fn load_logins(c: &Connection, registration: &str) -> Result<Vec<LoginProfile>> {
	let mut stmt = c
		.prepare(
			"SELECT p.id, p.label, p.auth, p.remember_secret, p.default_database,
			        EXISTS (SELECT 1 FROM login_secrets s WHERE s.login_id = p.id)
			 FROM login_profiles p WHERE p.registration_id = ?1 ORDER BY p.sort_order",
		)
		.map_err(storage)?;
	let rows = stmt
		.query_map([registration], |r| {
			Ok((
				r.get::<_, String>(0)?,
				r.get::<_, String>(1)?,
				r.get::<_, String>(2)?,
				r.get::<_, bool>(3)?,
				r.get::<_, Option<String>>(4)?,
				r.get::<_, bool>(5)?,
			))
		})
		.map_err(storage)?
		.collect::<rusqlite::Result<Vec<_>>>()
		.map_err(storage)?;
	rows
		.into_iter()
		.map(|(id, label, auth, remember, db, has_secret)| {
			Ok(LoginProfile {
				id: parse_id(&id)?,
				label: Name::new(&label).map_err(|e| Error::Storage(e.to_string()))?,
				auth: from_json(&auth)?,
				remember_secret: remember,
				has_secret,
				default_database: db,
			})
		})
		.collect()
}

type RegistrationRow = (
	String,
	String,
	String,
	Option<String>,
	String,
	bool,
	String,
	Option<String>,
	String,
);

const REGISTRATION_COLUMNS: &str =
	"id, name, address, group_id, environment, favorite, options, default_login_id, notes";

fn read_registration(r: &rusqlite::Row<'_>) -> rusqlite::Result<RegistrationRow> {
	Ok((
		r.get(0)?,
		r.get(1)?,
		r.get(2)?,
		r.get(3)?,
		r.get(4)?,
		r.get(5)?,
		r.get(6)?,
		r.get(7)?,
		r.get(8)?,
	))
}

fn build_registration(c: &Connection, row: RegistrationRow) -> Result<ServerRegistration> {
	let (id, name, address, group, environment, favorite, options, default_login, notes) = row;
	Ok(ServerRegistration {
		logins: load_logins(c, &id)?,
		id: parse_id(&id)?,
		name: Name::new(&name).map_err(|e| Error::Storage(e.to_string()))?,
		address: ServerAddress::parse(&address).map_err(|e| Error::Storage(e.to_string()))?,
		group: parse_opt_id(group.as_deref())?,
		environment: from_json(&environment)?,
		favorite,
		options: from_json(&options)?,
		default_login: parse_opt_id(default_login.as_deref())?,
		notes,
	})
}

fn owner_of(c: &Connection, table: &str, id: &str) -> Result<Option<String>> {
	c.query_row(&format!("SELECT owner_id FROM {table} WHERE id = ?1"), [id], |r| {
		r.get(0)
	})
	.optional()
	.map_err(storage)
}

/// Whether `login` belongs to a registration owned by `owner`.
fn owns_login(c: &Connection, owner: &str, login: &str) -> Result<bool> {
	c.query_row(
		"SELECT EXISTS (SELECT 1 FROM login_profiles p JOIN server_registrations r ON r.id = p.registration_id
		                WHERE p.id = ?1 AND r.owner_id = ?2)",
		[login, owner],
		|r| r.get(0),
	)
	.map_err(storage)
}

#[async_trait]
impl ConnectionCatalog for SqliteStore {
	async fn list_registrations(&self, owner: UserId) -> Result<Vec<ServerRegistration>> {
		self
			.run(move |c| {
				let mut stmt = c
					.prepare(&format!(
						"SELECT {REGISTRATION_COLUMNS} FROM server_registrations WHERE owner_id = ?1
					 ORDER BY place IS NULL, place, last_used_at IS NULL, last_used_at DESC, name COLLATE NOCASE"
					))
					.map_err(storage)?;
				let rows = stmt
					.query_map([owner.to_string()], read_registration)
					.map_err(storage)?
					.collect::<rusqlite::Result<Vec<_>>>()
					.map_err(storage)?;
				rows.into_iter().map(|row| build_registration(c, row)).collect()
			})
			.await
	}

	async fn get_registration(&self, owner: UserId, id: RegistrationId) -> Result<Option<ServerRegistration>> {
		self
			.run(move |c| {
				let row = c
					.query_row(
						&format!("SELECT {REGISTRATION_COLUMNS} FROM server_registrations WHERE id = ?1 AND owner_id = ?2"),
						[id.to_string(), owner.to_string()],
						read_registration,
					)
					.optional()
					.map_err(storage)?;
				row.map(|row| build_registration(c, row)).transpose()
			})
			.await
	}

	async fn save_registration(&self, owner: UserId, registration: &ServerRegistration, now: Timestamp) -> Result<()> {
		registration.validate().map_err(|e| Error::Invalid(e.to_string()))?;
		let reg = registration.clone();
		self
			.run(move |c| {
				let tx = c.transaction().map_err(storage)?;
				let id = reg.id.to_string();
				let owner = owner.to_string();
				match owner_of(&tx, "server_registrations", &id)? {
					Some(o) if o != owner => return Err(Error::NotFound),
					_ => {}
				}
				if let Some(group) = reg.group
					&& owner_of(&tx, "server_groups", &group.to_string())?.as_deref() != Some(owner.as_str())
				{
					return Err(Error::Invalid("folder does not exist".into()));
				}
				tx.execute(
					"INSERT INTO server_registrations
				   (id, owner_id, name, address, group_id, environment, favorite, options, default_login_id, notes,
				    created_at, updated_at)
				 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
				 ON CONFLICT (id) DO UPDATE SET
				   name = excluded.name, address = excluded.address, group_id = excluded.group_id,
				   environment = excluded.environment, favorite = excluded.favorite, options = excluded.options,
				   default_login_id = excluded.default_login_id, notes = excluded.notes, updated_at = excluded.updated_at",
					params![
						id,
						owner,
						reg.name.as_str(),
						reg.address.to_string(),
						reg.group.map(|g| g.to_string()),
						json(&reg.environment)?,
						reg.favorite,
						json(&reg.options)?,
						reg.default_login.map(|l| l.to_string()),
						reg.notes,
						now.0,
					],
				)
				.map_err(storage)?;

				let keep: Vec<String> = reg.logins.iter().map(|l| l.id.to_string()).collect();
				let existing: Vec<String> = {
					let mut stmt = tx
						.prepare("SELECT id FROM login_profiles WHERE registration_id = ?1")
						.map_err(storage)?;
					stmt
						.query_map([&id], |r| r.get(0))
						.map_err(storage)?
						.collect::<rusqlite::Result<_>>()
						.map_err(storage)?
				};
				for gone in existing.iter().filter(|e| !keep.contains(e)) {
					tx.execute("DELETE FROM login_profiles WHERE id = ?1", [gone])
						.map_err(storage)?;
				}
				for (order, login) in reg.logins.iter().enumerate() {
					let login_id = login.id.to_string();
					// A login id must not be stolen from another registration.
					let other: Option<String> = tx
						.query_row(
							"SELECT registration_id FROM login_profiles WHERE id = ?1",
							[&login_id],
							|r| r.get(0),
						)
						.optional()
						.map_err(storage)?;
					if other.as_deref().is_some_and(|o| o != id) {
						return Err(Error::Conflict("login id belongs to another server".into()));
					}
					tx.execute(
					"INSERT INTO login_profiles (id, registration_id, label, auth, remember_secret, default_database, sort_order)
					 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
					 ON CONFLICT (id) DO UPDATE SET label = excluded.label, auth = excluded.auth,
					   remember_secret = excluded.remember_secret, default_database = excluded.default_database,
					   sort_order = excluded.sort_order",
					params![
						login_id,
						id,
						login.label.as_str(),
						json(&login.auth)?,
						login.remember_secret,
						login.default_database,
						i64::try_from(order).unwrap_or(i64::MAX),
					],
				)
				.map_err(storage)?;
					if !login.remember_secret || !login.auth.can_remember_secret() {
						tx.execute("DELETE FROM login_secrets WHERE login_id = ?1", [&login_id])
							.map_err(storage)?;
					}
				}
				tx.commit().map_err(storage)
			})
			.await
	}

	async fn delete_registration(&self, owner: UserId, id: RegistrationId) -> Result<bool> {
		self
			.run(move |c| {
				c.execute(
					"DELETE FROM server_registrations WHERE id = ?1 AND owner_id = ?2",
					[id.to_string(), owner.to_string()],
				)
				.map(|n| n > 0)
				.map_err(storage)
			})
			.await
	}

	async fn touch_registration(&self, owner: UserId, id: RegistrationId, now: Timestamp) -> Result<()> {
		self
			.run(move |c| {
				c.execute(
					"UPDATE server_registrations SET last_used_at = ?3 WHERE id = ?1 AND owner_id = ?2",
					params![id.to_string(), owner.to_string(), now.0],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn ordered_by_hand(&self, owner: UserId) -> Result<bool> {
		self
			.run(move |c| {
				c.query_row(
					"SELECT EXISTS (SELECT 1 FROM server_registrations WHERE owner_id = ?1 AND place IS NOT NULL)",
					[owner.to_string()],
					|r| r.get(0),
				)
				.map_err(storage)
			})
			.await
	}

	async fn order_registrations(&self, owner: UserId, ids: &[RegistrationId]) -> Result<()> {
		let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
		self
			.run(move |c| {
				let tx = c.transaction().map_err(storage)?;
				let owner = owner.to_string();
				tx.execute(
					"UPDATE server_registrations SET place = NULL WHERE owner_id = ?1",
					[&owner],
				)
				.map_err(storage)?;
				for (place, id) in (0_i64..).zip(&ids) {
					tx.execute(
						"UPDATE server_registrations SET place = ?3 WHERE id = ?1 AND owner_id = ?2",
						params![id, owner, place],
					)
					.map_err(storage)?;
				}
				tx.commit().map_err(storage)
			})
			.await
	}

	async fn share_registration(&self, owner: UserId, id: RegistrationId, with: Option<Audience>) -> Result<bool> {
		self
			.run(move |c| {
				c.execute(
					"UPDATE server_registrations SET shared_with = ?3 WHERE id = ?1 AND owner_id = ?2",
					params![id.to_string(), owner.to_string(), with.map(Audience::code)],
				)
				.map(|n| n > 0)
				.map_err(storage)
			})
			.await
	}

	async fn sharing(&self, owner: UserId) -> Result<Vec<(RegistrationId, Audience)>> {
		self
			.run(move |c| {
				let mut stmt = c
					.prepare("SELECT id, shared_with FROM server_registrations WHERE owner_id = ?1 AND shared_with IS NOT NULL")
					.map_err(storage)?;
				let rows = stmt
					.query_map([owner.to_string()], |r| {
						Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
					})
					.map_err(storage)?
					.collect::<rusqlite::Result<Vec<_>>>()
					.map_err(storage)?;
				rows
					.into_iter()
					.map(|(id, with)| Ok((parse_id(&id)?, audience(&with)?)))
					.collect()
			})
			.await
	}

	async fn shared_registrations(&self, user: UserId) -> Result<Vec<SharedRegistration>> {
		self
			.run(move |c| {
				let columns = REGISTRATION_COLUMNS.replace(", ", ", r.");
				let mut stmt = c
					.prepare(&format!(
						"SELECT r.{columns}, r.owner_id, u.username, r.shared_with,
						        (SELECT role FROM users WHERE id = ?1)
						 FROM server_registrations AS r JOIN users AS u ON u.id = r.owner_id
						 WHERE r.shared_with IS NOT NULL AND r.owner_id <> ?1 AND u.role = 'admin' AND u.disabled = 0
						 ORDER BY r.name COLLATE NOCASE, r.id"
					))
					.map_err(storage)?;
				let rows = stmt
					.query_map([user.to_string()], |r| {
						Ok((
							read_registration(r)?,
							r.get::<_, String>(9)?,
							r.get::<_, String>(10)?,
							r.get::<_, String>(11)?,
							r.get::<_, Option<String>>(12)?,
						))
					})
					.map_err(storage)?
					.collect::<rusqlite::Result<Vec<_>>>()
					.map_err(storage)?;
				rows
					.into_iter()
					.filter_map(|(row, owner, by, with, asker)| Some((row, owner, by, with, asker?)))
					.map(|(row, owner, by, with, asker)| {
						Ok(SharedRegistration {
							owner: parse_id(&owner)?,
							by,
							with: audience(&with)?,
							asker: crate::users::parse_role(&asker)?,
							server: build_registration(c, row)?,
						})
					})
					.collect()
			})
			.await
	}

	async fn list_groups(&self, owner: UserId) -> Result<Vec<ServerGroup>> {
		let rows = self
			.run(move |c| {
				let mut stmt = c
					.prepare(
						"SELECT id, name, parent_id, sort_order FROM server_groups WHERE owner_id = ?1
						 ORDER BY sort_order, name COLLATE NOCASE",
					)
					.map_err(storage)?;
				let rows = stmt
					.query_map([owner.to_string()], |r| {
						Ok((
							r.get::<_, String>(0)?,
							r.get::<_, String>(1)?,
							r.get::<_, Option<String>>(2)?,
							r.get::<_, i32>(3)?,
						))
					})
					.map_err(storage)?
					.collect::<rusqlite::Result<Vec<_>>>()
					.map_err(storage)?;
				Ok(rows)
			})
			.await?;
		rows
			.into_iter()
			.map(|(id, name, parent, sort_order)| {
				Ok(ServerGroup {
					id: parse_id(&id)?,
					name: Name::new(&name).map_err(|e| Error::Storage(e.to_string()))?,
					parent: parse_opt_id(parent.as_deref())?,
					sort_order,
				})
			})
			.collect()
	}

	async fn save_group(&self, owner: UserId, group: &ServerGroup) -> Result<()> {
		let existing = self.list_groups(owner).await?;
		ssmw_domain::connection::validate_group(&existing, group).map_err(|e| Error::Invalid(e.to_string()))?;
		let group = group.clone();
		self
			.run(move |c| {
				let id = group.id.to_string();
				let owner = owner.to_string();
				if owner_of(c, "server_groups", &id)?.is_some_and(|o| o != owner) {
					return Err(Error::NotFound);
				}
				c.execute(
					"INSERT INTO server_groups (id, owner_id, name, parent_id, sort_order) VALUES (?1, ?2, ?3, ?4, ?5)
				 ON CONFLICT (id) DO UPDATE SET name = excluded.name, parent_id = excluded.parent_id,
				   sort_order = excluded.sort_order",
					params![
						id,
						owner,
						group.name.as_str(),
						group.parent.map(|p| p.to_string()),
						group.sort_order
					],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn order_groups(&self, owner: UserId, ids: &[GroupId]) -> Result<()> {
		let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
		self
			.run(move |c| {
				let tx = c.transaction().map_err(storage)?;
				for (place, id) in (0_i64..).zip(&ids) {
					tx.execute(
						"UPDATE server_groups SET sort_order = ?3 WHERE id = ?1 AND owner_id = ?2",
						params![id, owner.to_string(), place],
					)
					.map_err(storage)?;
				}
				tx.commit().map_err(storage)
			})
			.await
	}

	async fn delete_group(&self, owner: UserId, id: GroupId) -> Result<bool> {
		self
			.run(move |c| {
				let tx = c.transaction().map_err(storage)?;
				let id = id.to_string();
				let owner = owner.to_string();
				let parent: Option<Option<String>> = tx
					.query_row(
						"SELECT parent_id FROM server_groups WHERE id = ?1 AND owner_id = ?2",
						[&id, &owner],
						|r| r.get(0),
					)
					.optional()
					.map_err(storage)?;
				let Some(parent) = parent else { return Ok(false) };
				tx.execute(
					"UPDATE server_groups SET parent_id = ?2 WHERE parent_id = ?1",
					params![id, parent],
				)
				.map_err(storage)?;
				tx.execute(
					"UPDATE server_registrations SET group_id = ?2 WHERE group_id = ?1",
					params![id, parent],
				)
				.map_err(storage)?;
				tx.execute("DELETE FROM server_groups WHERE id = ?1", [&id])
					.map_err(storage)?;
				tx.commit().map_err(storage)?;
				Ok(true)
			})
			.await
	}

	async fn store_secret(&self, owner: UserId, login: LoginProfileId, secret: &SealedSecret) -> Result<()> {
		let sealed = secret.0.clone();
		self
			.run(move |c| {
				let login = login.to_string();
				if !owns_login(c, &owner.to_string(), &login)? {
					return Err(Error::NotFound);
				}
				c.execute(
					"INSERT INTO login_secrets (login_id, sealed) VALUES (?1, ?2)
				 ON CONFLICT (login_id) DO UPDATE SET sealed = excluded.sealed",
					params![login, sealed],
				)
				.map_err(storage)?;
				Ok(())
			})
			.await
	}

	async fn load_secret(&self, owner: UserId, login: LoginProfileId) -> Result<Option<SealedSecret>> {
		self
			.run(move |c| {
				let login = login.to_string();
				if !owns_login(c, &owner.to_string(), &login)? {
					return Ok(None);
				}
				c.query_row("SELECT sealed FROM login_secrets WHERE login_id = ?1", [login], |r| {
					r.get::<_, Vec<u8>>(0)
				})
				.optional()
				.map(|v| v.map(SealedSecret))
				.map_err(storage)
			})
			.await
	}

	async fn delete_secret(&self, owner: UserId, login: LoginProfileId) -> Result<()> {
		self
			.run(move |c| {
				let login = login.to_string();
				if owns_login(c, &owner.to_string(), &login)? {
					c.execute("DELETE FROM login_secrets WHERE login_id = ?1", [login])
						.map_err(storage)?;
				}
				Ok(())
			})
			.await
	}
}

#[cfg(test)]
mod tests {
	use ssmw_application::ports::UserStore;
	use ssmw_domain::Id;
	use ssmw_domain::connection::{AuthMethod, ConnectionOptions, EnvironmentKind, EnvironmentTag};
	use ssmw_domain::identity::{Role, User, Username};

	use super::*;

	async fn store_with_users() -> (SqliteStore, UserId, UserId) {
		let store = SqliteStore::open_in_memory().expect("open");
		let mk = |n: u128, name: &str| User {
			id: UserId(Id::from_u128(n)),
			username: Username::new(name).expect("u"),
			display_name: name.into(),
			role: Role::Operator,
			disabled: false,
		};
		let (a, b) = (mk(1, "alice"), mk(2, "bob"));
		store.create(&a, "h", Timestamp(0)).await.expect("a");
		store.create(&b, "h", Timestamp(0)).await.expect("b");
		(store, a.id, b.id)
	}

	fn login(n: u128, label: &str, remember: bool) -> LoginProfile {
		LoginProfile {
			id: LoginProfileId(Id::from_u128(n)),
			label: Name::new(label).expect("n"),
			auth: AuthMethod::SqlServer { user: label.into() },
			remember_secret: remember,
			has_secret: false,
			default_database: Some("master".into()),
		}
	}

	fn registration(n: u128, name: &str, logins: Vec<LoginProfile>) -> ServerRegistration {
		ServerRegistration {
			id: RegistrationId(Id::from_u128(n)),
			name: Name::new(name).expect("n"),
			address: ServerAddress::parse("sql01,1433").expect("addr"),
			group: None,
			environment: EnvironmentTag {
				kind: EnvironmentKind::Production,
				color: None,
			},
			favorite: false,
			options: ConnectionOptions::default(),
			default_login: logins.first().map(|l| l.id),
			logins,
			notes: "n".into(),
		}
	}

	#[tokio::test]
	async fn registration_round_trip_and_owner_scoping() {
		let (store, alice, bob) = store_with_users().await;
		let reg = registration(10, "Prod", vec![login(100, "sa", true), login(101, "reader", false)]);
		store.save_registration(alice, &reg, Timestamp(5)).await.expect("save");

		let loaded = store.get_registration(alice, reg.id).await.expect("get").expect("some");
		assert_eq!(loaded, reg);
		assert!(
			store.get_registration(bob, reg.id).await.expect("get").is_none(),
			"other users can't see it"
		);
		assert!(matches!(
			store.save_registration(bob, &reg, Timestamp(6)).await,
			Err(Error::NotFound)
		));
		assert!(!store.delete_registration(bob, reg.id).await.expect("delete"));
	}

	#[tokio::test]
	async fn secrets_follow_logins() {
		let (store, alice, bob) = store_with_users().await;
		let mut reg = registration(10, "Prod", vec![login(100, "sa", true), login(101, "reader", true)]);
		store.save_registration(alice, &reg, Timestamp(5)).await.expect("save");
		store
			.store_secret(alice, LoginProfileId(Id::from_u128(100)), &SealedSecret(vec![1, 2, 3]))
			.await
			.expect("secret");
		assert!(matches!(
			store
				.store_secret(bob, LoginProfileId(Id::from_u128(100)), &SealedSecret(vec![9]))
				.await,
			Err(Error::NotFound)
		));
		assert_eq!(
			store
				.load_secret(alice, LoginProfileId(Id::from_u128(100)))
				.await
				.expect("load"),
			Some(SealedSecret(vec![1, 2, 3]))
		);
		assert!(
			store
				.load_secret(bob, LoginProfileId(Id::from_u128(100)))
				.await
				.expect("load")
				.is_none()
		);
		let loaded = store.get_registration(alice, reg.id).await.expect("get").expect("some");
		assert!(loaded.logins[0].has_secret && !loaded.logins[1].has_secret);

		// Turning off "remember" drops the secret; removing a login drops it too.
		reg.logins[0].remember_secret = false;
		store.save_registration(alice, &reg, Timestamp(6)).await.expect("save");
		assert!(
			store
				.load_secret(alice, LoginProfileId(Id::from_u128(100)))
				.await
				.expect("load")
				.is_none()
		);
		reg.logins.remove(1);
		store.save_registration(alice, &reg, Timestamp(7)).await.expect("save");
		assert_eq!(
			store
				.get_registration(alice, reg.id)
				.await
				.expect("get")
				.expect("some")
				.logins
				.len(),
			1
		);
	}

	#[tokio::test]
	async fn recent_first_ordering() {
		let (store, alice, _) = store_with_users().await;
		for (n, name) in [(1, "Charlie"), (2, "alpha"), (3, "Bravo")] {
			store
				.save_registration(alice, &registration(n, name, vec![]), Timestamp(0))
				.await
				.expect("save");
		}
		store
			.touch_registration(alice, RegistrationId(Id::from_u128(3)), Timestamp(100))
			.await
			.expect("touch");
		let names: Vec<String> = store
			.list_registrations(alice)
			.await
			.expect("list")
			.into_iter()
			.map(|r| r.name.to_string())
			.collect();
		assert_eq!(names, ["Bravo", "alpha", "Charlie"]);
	}

	#[tokio::test]
	async fn only_administrators_who_may_sign_in_share() {
		use ssmw_application::ports::UserStore as _;
		use ssmw_domain::identity::Role;
		let (store, alice, bob) = store_with_users().await;
		let mut owner = store.get(alice).await.expect("get").expect("alice");
		owner.role = Role::Admin;
		store.update(&owner).await.expect("role");
		let server = registration(1, "Shared", vec![]);
		store
			.save_registration(alice, &server, Timestamp(0))
			.await
			.expect("save");
		let share = async |by: UserId, with| store.share_registration(by, server.id, with).await.expect("share");
		assert!(!share(bob, Some(Audience::Everyone)).await, "not his");
		assert!(share(alice, Some(Audience::Operators)).await);
		assert_eq!(
			store.sharing(alice).await.expect("list"),
			[(server.id, Audience::Operators)]
		);
		// Changing the server leaves it shared.
		store
			.save_registration(alice, &server, Timestamp(1))
			.await
			.expect("save");
		let seen = store.shared_registrations(bob).await.expect("list");
		assert_eq!(seen.len(), 1);
		assert_eq!(
			(seen[0].owner, seen[0].with, &seen[0].server),
			(alice, Audience::Operators, &server)
		);
		let count = async |user| store.shared_registrations(user).await.expect("list").len();
		assert_eq!(count(alice).await, 0, "her own");

		for (role, disabled) in [(Role::Admin, true), (Role::Operator, false)] {
			(owner.role, owner.disabled) = (role, disabled);
			store.update(&owner).await.expect("change");
			assert_eq!(count(bob).await, 0);
		}
	}

	#[tokio::test]
	async fn an_order_by_hand_comes_first_and_can_be_dropped() {
		let (store, alice, bob) = store_with_users().await;
		let id = |n: u128| RegistrationId(Id::from_u128(n));
		for n in 1..=3 {
			let server = registration(n, &format!("Server {n}"), vec![]);
			store
				.save_registration(alice, &server, Timestamp(0))
				.await
				.expect("save");
		}
		let order = async || -> Vec<RegistrationId> {
			let all = store.list_registrations(alice).await.expect("list");
			all.into_iter().map(|r| r.id).collect()
		};
		assert!(!store.ordered_by_hand(alice).await.expect("order"));
		store.order_registrations(alice, &[id(3), id(1)]).await.expect("order");
		assert!(store.ordered_by_hand(alice).await.expect("order"));
		assert_eq!(order().await, [id(3), id(1), id(2)], "the one not named comes last");
		// Using or changing a server doesn't move it.
		store
			.touch_registration(alice, id(2), Timestamp(9))
			.await
			.expect("touch");
		let changed = registration(1, "Renamed", vec![]);
		store
			.save_registration(alice, &changed, Timestamp(9))
			.await
			.expect("save");
		assert_eq!(order().await, [id(3), id(1), id(2)]);
		// Someone else's order touches only their own servers.
		store.order_registrations(bob, &[id(1)]).await.expect("order");
		assert_eq!(order().await, [id(3), id(1), id(2)]);
		store.order_registrations(alice, &[]).await.expect("order");
		assert_eq!(order().await, [id(2), id(1), id(3)]);
	}

	#[tokio::test]
	async fn deleting_a_folder_moves_children_up() {
		let (store, alice, _) = store_with_users().await;
		let g = |n: u128, name: &str, parent: Option<u128>| ServerGroup {
			id: GroupId(Id::from_u128(n)),
			name: Name::new(name).expect("n"),
			parent: parent.map(|p| GroupId(Id::from_u128(p))),
			sort_order: 0,
		};
		store.save_group(alice, &g(1, "Prod", None)).await.expect("g1");
		store.save_group(alice, &g(2, "EU", Some(1))).await.expect("g2");
		store.save_group(alice, &g(3, "Paris", Some(2))).await.expect("g3");
		assert!(
			store.save_group(alice, &g(1, "Prod", Some(3))).await.is_err(),
			"cycle rejected"
		);
		let mut reg = registration(10, "Paris DB", vec![]);
		reg.group = Some(GroupId(Id::from_u128(2)));
		store.save_registration(alice, &reg, Timestamp(0)).await.expect("save");

		assert!(
			store
				.delete_group(alice, GroupId(Id::from_u128(2)))
				.await
				.expect("delete")
		);
		let groups = store.list_groups(alice).await.expect("groups");
		let paris = groups.iter().find(|x| x.name.as_str() == "Paris").expect("paris");
		assert_eq!(paris.parent, Some(GroupId(Id::from_u128(1))));
		let reg = store.get_registration(alice, reg.id).await.expect("get").expect("some");
		assert_eq!(reg.group, Some(GroupId(Id::from_u128(1))));
	}
}
