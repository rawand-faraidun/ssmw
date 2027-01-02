//! Moving saved connections in and out: SSMW JSON (no secrets), passphrase-encrypted bundles (with secrets) and SSMS
//! `.regsrvr` files.

mod regsrvr;

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use ssmw_domain::connection::{
	AuthMethod, ConnectionOptions, EnvironmentTag, LoginProfile, ServerGroup, ServerRegistration,
};
use ssmw_domain::connection_string;
use ssmw_domain::identity::User;
use ssmw_domain::{GroupId, LoginProfileId, Name, RegistrationId, Secret, ServerAddress};

use crate::audit::TARGET as AUDIT;
use crate::catalog::{Catalog, NEW};
use crate::ports::BundleCipher;
use crate::{Error, Result};

const FORMAT: &str = "ssmw-connections";
const VERSION: u32 = 1;
const BUNDLE_MAGIC: &[u8] = b"SSMWB1";

#[derive(Debug, Serialize, Deserialize)]
struct Document {
	format: String,
	version: u32,
	groups: Vec<ServerGroup>,
	servers: Vec<ExportedServer>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ExportedServer {
	server: ServerRegistration,
	/// Only in encrypted bundles.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	secrets: Vec<(LoginProfileId, String)>,
}

/// A file for the browser to download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
	pub file_name: String,
	pub bytes: Vec<u8>,
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportSummary {
	pub servers: u32,
	pub groups: u32,
	pub warnings: Vec<String>,
}

pub struct Transfer {
	catalog: Arc<Catalog>,
	cipher: Arc<dyn BundleCipher>,
	/// SSMW signs in to SQL Server as the user of the computer.
	own_user: bool,
}

impl std::fmt::Debug for Transfer {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Transfer")
	}
}

impl Transfer {
	pub fn new(catalog: Arc<Catalog>, cipher: Arc<dyn BundleCipher>) -> Self {
		Self {
			catalog,
			cipher,
			own_user: false,
		}
	}

	/// This SSMW belongs to the user of the computer: servers with Windows authentication work as they are.
	#[must_use]
	pub fn for_own_user(mut self, yes: bool) -> Self {
		self.own_user = yes;
		self
	}

	/// Exports every saved server and folder. With a passphrase the file is an encrypted bundle that also carries
	/// saved passwords; without one it is plain JSON and contains no secrets.
	pub async fn export(&self, user: &User, passphrase: Option<Secret>) -> Result<Exported> {
		let with_passwords = passphrase.is_some();
		let result = self.try_export(user, passphrase).await;
		let name = user.username.as_str();
		match &result {
			Ok(_) => tracing::info!(target: AUDIT, user = name, with_passwords, "saved servers exported"),
			Err(e) => tracing::warn!(target: AUDIT, user = name, with_passwords, error = %e, "saved servers export: refused"),
		}
		result
	}

	async fn try_export(&self, user: &User, passphrase: Option<Secret>) -> Result<Exported> {
		let home = self.catalog.home(user).await?;
		let mut servers = Vec::with_capacity(home.servers.len());
		for server in home.servers {
			let mut secrets = Vec::new();
			if passphrase.is_some() {
				for login in server
					.logins
					.iter()
					// Being signed in to Microsoft Entra stays here: whoever opens the file signs in themselves.
					.filter(|l| l.has_secret && l.auth.needs_secret())
				{
					if let Some(s) = self.catalog.stored_secret(user, login.id).await? {
						secrets.push((login.id, s.into_inner()));
					}
				}
			}
			servers.push(ExportedServer { server, secrets });
		}
		let doc = Document {
			format: FORMAT.into(),
			version: VERSION,
			groups: home.groups,
			servers,
		};
		let json = serde_json::to_vec_pretty(&doc).map_err(|e| Error::Internal(e.to_string()))?;
		Ok(match passphrase {
			Some(p) => Exported {
				file_name: "ssmw-connections.ssmwbundle".into(),
				bytes: self.cipher.seal(p.expose(), &json)?,
			},
			None => Exported {
				file_name: "ssmw-connections.json".into(),
				bytes: json,
			},
		})
	}

	/// Imports a file as new servers and folders (existing ones are never overwritten; folders with the same name
	/// and parent are reused).
	pub async fn import(&self, user: &User, bytes: &[u8], passphrase: Option<Secret>) -> Result<ImportSummary> {
		let with_passwords = passphrase.is_some();
		let result = self.try_import(user, bytes, passphrase).await;
		let name = user.username.as_str();
		match &result {
			Ok(done) => tracing::info!(
				target: AUDIT,
				user = name,
				with_passwords,
				servers = done.servers,
				groups = done.groups,
				"saved servers imported"
			),
			Err(e) => tracing::warn!(target: AUDIT, user = name, with_passwords, error = %e, "saved servers import: refused"),
		}
		result
	}

	async fn try_import(&self, user: &User, bytes: &[u8], passphrase: Option<Secret>) -> Result<ImportSummary> {
		let body = bytes.strip_prefix(b"\xEF\xBB\xBF".as_slice()).unwrap_or(bytes);
		let first = body.iter().find(|b| !b.is_ascii_whitespace()).copied();
		if body.starts_with(BUNDLE_MAGIC) {
			let passphrase = passphrase.ok_or_else(|| Error::Invalid("this bundle needs its passphrase".into()))?;
			let json = self.cipher.open(passphrase.expose(), body).map_err(|e| match e {
				Error::Crypto => Error::Invalid("wrong passphrase or damaged bundle".into()),
				other => other,
			})?;
			self.import_document(user, &json).await
		} else if first == Some(b'{') {
			self.import_document(user, body).await
		} else if first == Some(b'<') {
			let text = String::from_utf8_lossy(body);
			self.import_regsrvr(user, &text).await
		} else {
			Err(Error::Invalid(
				"unrecognised file: expected SSMW JSON, an SSMW bundle or an SSMS .regsrvr file".into(),
			))
		}
	}

	async fn import_document(&self, user: &User, json: &[u8]) -> Result<ImportSummary> {
		let doc: Document = serde_json::from_slice(json).map_err(|e| Error::Invalid(format!("not an SSMW export: {e}")))?;
		if doc.format != FORMAT || doc.version > VERSION {
			return Err(Error::Invalid("unsupported SSMW export version".into()));
		}
		let mut summary = ImportSummary::default();
		let mut folders = Folders::load(self, user).await?;
		let paths: HashMap<GroupId, Vec<String>> = doc
			.groups
			.iter()
			.map(|g| (g.id, group_path(&doc.groups, g.id)))
			.collect();
		for path in paths.values() {
			summary.groups += folders.ensure(self, user, path).await?;
		}
		for exported in doc.servers {
			let mut server = exported.server;
			let group = match server.group.and_then(|g| paths.get(&g)) {
				Some(path) => Some(folders.ensure_id(self, user, path, &mut summary.groups).await?),
				None => None,
			};
			let secrets: Vec<(usize, Secret)> = exported
				.secrets
				.into_iter()
				.filter_map(|(id, s)| server.logins.iter().position(|l| l.id == id).map(|i| (i, Secret(s))))
				.collect();
			let default_index = server
				.default_login
				.and_then(|d| server.logins.iter().position(|l| l.id == d));
			server.id = RegistrationId(NEW);
			server.group = group;
			for login in &mut server.logins {
				login.id = LoginProfileId(NEW);
				login.has_secret = false;
			}
			server.default_login = default_index.map(|_| LoginProfileId(NEW));
			self.catalog.save_server(user, server, secrets).await?;
			summary.servers += 1;
		}
		Ok(summary)
	}

	async fn import_regsrvr(&self, user: &User, xml: &str) -> Result<ImportSummary> {
		let items = regsrvr::parse(xml)?;
		let mut summary = ImportSummary::default();
		let mut folders = Folders::load(self, user).await?;
		for group in items.iter().filter(|i| i.is_group) {
			let mut path = group.parent.clone();
			path.push(group.name.clone());
			summary.groups += folders.ensure(self, user, &path).await?;
		}
		let mut windows_logins = 0;
		for item in items.iter().filter(|i| !i.is_group) {
			let parsed = connection_string::interpret(&item.connection_string);
			let address_text = if item.server_name.is_empty() {
				parsed.server.clone().unwrap_or_default()
			} else {
				item.server_name.clone()
			};
			let Ok(address) = ServerAddress::parse(&address_text) else {
				summary.warnings.push(format!(
					"skipped “{}”: unreadable server name `{address_text}`",
					item.name
				));
				continue;
			};
			if parsed.auth == AuthMethod::WindowsUser {
				windows_logins += 1;
			}
			let label = Name::new(&parsed.auth.display_user())
				.or_else(|_| Name::new("login"))
				.map_err(|e| Error::Internal(e.to_string()))?;
			let group = if item.parent.is_empty() {
				None
			} else {
				Some(folders.ensure_id(self, user, &item.parent, &mut summary.groups).await?)
			};
			let server = ServerRegistration {
				id: RegistrationId(NEW),
				name: Name::new(&item.name)
					.or_else(|_| Name::new(address.host()))
					.map_err(|e| Error::Internal(e.to_string()))?,
				address,
				group,
				environment: EnvironmentTag::default(),
				favorite: false,
				options: ConnectionOptions { ..parsed.options },
				logins: vec![LoginProfile {
					id: LoginProfileId(NEW),
					label,
					auth: parsed.auth,
					remember_secret: false,
					has_secret: false,
					default_database: parsed.database,
				}],
				default_login: Some(LoginProfileId(NEW)),
				notes: item.description.clone(),
			};
			self.catalog.save_server(user, server, Vec::new()).await?;
			summary.servers += 1;
		}
		summary
			.warnings
			.push("SSMS stores passwords encrypted for its Windows user; enter them when you first connect.".into());
		if windows_logins > 0 && !self.own_user {
			summary.warnings.push(format!(
				"{windows_logins} server(s) used Windows authentication, which only works in SSMW on the user's own computer; \
				 edit them to sign in another way."
			));
		}
		Ok(summary)
	}
}

fn group_path(groups: &[ServerGroup], id: GroupId) -> Vec<String> {
	let mut path = Vec::new();
	let mut cursor = Some(id);
	while let Some(current) = cursor {
		let Some(g) = groups.iter().find(|g| g.id == current) else {
			break;
		};
		path.push(g.name.to_string());
		cursor = g.parent;
		if path.len() > ssmw_domain::connection::MAX_GROUP_DEPTH {
			break;
		}
	}
	path.reverse();
	path
}

/// The user's folders by path, creating missing ones.
struct Folders {
	by_path: HashMap<Vec<String>, GroupId>,
}

impl Folders {
	async fn load(transfer: &Transfer, user: &User) -> Result<Self> {
		let groups = transfer.catalog.home(user).await?.groups;
		let by_path = groups.iter().map(|g| (group_path(&groups, g.id), g.id)).collect();
		Ok(Self { by_path })
	}

	/// Creates the folders along `path`; returns how many were new.
	async fn ensure(&mut self, transfer: &Transfer, user: &User, path: &[String]) -> Result<u32> {
		let mut created = 0;
		self.ensure_id(transfer, user, path, &mut created).await?;
		Ok(created)
	}

	async fn ensure_id(
		&mut self,
		transfer: &Transfer,
		user: &User,
		path: &[String],
		created: &mut u32,
	) -> Result<GroupId> {
		let mut parent: Option<GroupId> = None;
		for depth in 1..=path.len() {
			let prefix = path[..depth].to_vec();
			if let Some(id) = self.by_path.get(&prefix) {
				parent = Some(*id);
				continue;
			}
			let name = Name::new(&prefix[depth - 1]).map_err(|e| Error::Invalid(format!("folder name: {e}")))?;
			let group = transfer
				.catalog
				.save_group(
					user,
					ServerGroup {
						id: GroupId(NEW),
						name,
						parent,
						sort_order: 0,
					},
				)
				.await?;
			*created += 1;
			self.by_path.insert(prefix, group.id);
			parent = Some(group.id);
		}
		parent.ok_or_else(|| Error::Invalid("empty folder path".into()))
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::identity::{Role, Username};
	use ssmw_domain::{Id, UserId};

	use super::*;
	use crate::testing::{FakeVault, MemCatalog, SeqIds, TestClock};

	/// Reversible "encryption" keyed by the passphrase, enough to test the flow.
	struct XorBundle;

	impl BundleCipher for XorBundle {
		fn seal(&self, passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
			let k = u8::try_from(passphrase.len()).unwrap_or(u8::MAX);
			Ok([BUNDLE_MAGIC, &plaintext.iter().map(|b| b ^ k).collect::<Vec<_>>()].concat())
		}

		fn open(&self, passphrase: &str, sealed: &[u8]) -> Result<Vec<u8>> {
			let body = sealed.strip_prefix(BUNDLE_MAGIC).ok_or(Error::Crypto)?;
			let k = u8::try_from(passphrase.len()).unwrap_or(u8::MAX);
			let plain: Vec<u8> = body.iter().map(|b| b ^ k).collect();
			if plain.first() == Some(&b'{') {
				Ok(plain)
			} else {
				Err(Error::Crypto)
			}
		}
	}

	fn user(n: u128) -> User {
		User {
			id: UserId(Id::from_u128(n)),
			username: Username::new(&format!("u{n}")).expect("u"),
			display_name: "U".into(),
			role: Role::Operator,
			disabled: false,
		}
	}

	fn setup() -> (Arc<Catalog>, Transfer) {
		let catalog = Arc::new(Catalog::new(
			Arc::new(MemCatalog::default()),
			Arc::new(FakeVault),
			Arc::new(TestClock::default()),
			Arc::new(SeqIds::default()),
		));
		let transfer = Transfer::new(Arc::clone(&catalog), Arc::new(XorBundle));
		(catalog, transfer)
	}

	async fn seed(catalog: &Catalog, owner: &User) {
		let group = catalog
			.save_group(
				owner,
				ServerGroup {
					id: GroupId(NEW),
					name: Name::new("Prod").expect("n"),
					parent: None,
					sort_order: 0,
				},
			)
			.await
			.expect("g");
		let server = ServerRegistration {
			id: RegistrationId(NEW),
			name: Name::new("Orders").expect("n"),
			address: ServerAddress::parse("sql01").expect("a"),
			group: Some(group.id),
			environment: EnvironmentTag::default(),
			favorite: true,
			options: ConnectionOptions::default(),
			logins: vec![LoginProfile {
				id: LoginProfileId(NEW),
				label: Name::new("sa").expect("n"),
				auth: AuthMethod::SqlServer { user: "sa".into() },
				remember_secret: true,
				has_secret: false,
				default_database: None,
			}],
			default_login: Some(LoginProfileId(NEW)),
			notes: String::new(),
		};
		catalog
			.save_server(owner, server, vec![(0, Secret("pw".into()))])
			.await
			.expect("server");
	}

	#[tokio::test]
	async fn json_export_has_no_secrets_and_imports_elsewhere() {
		let (catalog, transfer) = setup();
		let (alice, bob) = (user(1), user(2));
		seed(&catalog, &alice).await;
		let file = transfer.export(&alice, None).await.expect("export");
		assert_eq!(file.file_name, "ssmw-connections.json");
		assert!(!String::from_utf8_lossy(&file.bytes).contains("\"pw\""));

		let summary = transfer.import(&bob, &file.bytes, None).await.expect("import");
		assert_eq!((summary.servers, summary.groups), (1, 1));
		let home = catalog.home(&bob).await.expect("home");
		assert_eq!(home.servers[0].name.as_str(), "Orders");
		assert_eq!(home.servers[0].group, Some(home.groups[0].id));
		assert!(!home.servers[0].logins[0].has_secret);
		// Importing again reuses the folder.
		let again = transfer.import(&bob, &file.bytes, None).await.expect("again");
		assert_eq!(again.groups, 0);
	}

	#[tokio::test]
	async fn bundle_carries_secrets_and_needs_the_passphrase() {
		let (catalog, transfer) = setup();
		let (alice, bob) = (user(1), user(2));
		seed(&catalog, &alice).await;
		let file = transfer
			.export(&alice, Some(Secret("correct horse".into())))
			.await
			.expect("export");
		assert!(file.bytes.starts_with(BUNDLE_MAGIC));
		assert!(transfer.import(&bob, &file.bytes, None).await.is_err());
		assert!(
			transfer
				.import(&bob, &file.bytes, Some(Secret("wrong".into())))
				.await
				.is_err()
		);
		transfer
			.import(&bob, &file.bytes, Some(Secret("correct horse".into())))
			.await
			.expect("import");
		let login = catalog.home(&bob).await.expect("home").servers[0].logins[0].clone();
		assert!(login.has_secret);
		assert_eq!(
			catalog.stored_secret(&bob, login.id).await.expect("secret"),
			Some(Secret("pw".into()))
		);
	}

	#[tokio::test]
	async fn imports_ssms_regsrvr() {
		let (catalog, transfer) = setup();
		let alice = user(1);
		let xml = r#"<model><RegisteredServers:ServerGroup xmlns:RegisteredServers="x"><RegisteredServers:Parent><Uri>/RegisteredServersStore/ServerGroup/DatabaseEngineServerGroup</Uri></RegisteredServers:Parent><RegisteredServers:Name>Prod</RegisteredServers:Name></RegisteredServers:ServerGroup><RegisteredServers:RegisteredServer xmlns:RegisteredServers="x"><RegisteredServers:Parent><Uri>/RegisteredServersStore/ServerGroup/DatabaseEngineServerGroup/ServerGroup/Prod</Uri></RegisteredServers:Parent><RegisteredServers:Name>Orders</RegisteredServers:Name><RegisteredServers:ServerName>sql01,1433</RegisteredServers:ServerName><RegisteredServers:ConnectionStringWithEncryptedPassword>data source=sql01,1433;user id=app;initial catalog=Orders</RegisteredServers:ConnectionStringWithEncryptedPassword></RegisteredServers:RegisteredServer></model>"#;
		let summary = transfer.import(&alice, xml.as_bytes(), None).await.expect("import");
		assert_eq!((summary.servers, summary.groups), (1, 1));
		let home = catalog.home(&alice).await.expect("home");
		let server = &home.servers[0];
		assert_eq!(server.address.to_string(), "sql01,1433");
		assert_eq!(server.logins[0].auth, AuthMethod::SqlServer { user: "app".into() });
		assert_eq!(server.logins[0].default_database.as_deref(), Some("Orders"));
		assert_eq!(server.group, Some(home.groups[0].id));
	}

	#[tokio::test]
	async fn rejects_unknown_files() {
		let (_, transfer) = setup();
		assert!(matches!(
			transfer.import(&user(1), b"hello", None).await,
			Err(Error::Invalid(_))
		));
	}
}
