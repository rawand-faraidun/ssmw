//! Connection Catalog: saved servers ("registrations"), their logins, connection options, folders and tags.

use serde::{Deserialize, Serialize};

use crate::identity::Role;
use crate::{GroupId, LoginProfileId, Name, RegistrationId, ServerAddress};

/// A saved server, shown as a tile in Connections Home. It may carry several saved logins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerRegistration {
	pub id: RegistrationId,
	pub name: Name,
	pub address: ServerAddress,
	pub group: Option<GroupId>,
	pub environment: EnvironmentTag,
	pub favorite: bool,
	pub options: ConnectionOptions,
	pub logins: Vec<LoginProfile>,
	/// Login used by a plain click; must be one of `logins`.
	pub default_login: Option<LoginProfileId>,
	pub notes: String,
}

/// Who else uses a server that an administrator shares, with the logins kept in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Audience {
	/// Operators and administrators.
	Operators,
	/// Readers too.
	Everyone,
}

impl Audience {
	pub const fn includes(self, role: Role) -> bool {
		match self {
			Self::Operators => role.can_write(),
			Self::Everyone => true,
		}
	}

	pub const fn code(self) -> &'static str {
		match self {
			Self::Operators => "operators",
			Self::Everyone => "everyone",
		}
	}

	pub fn parse(code: &str) -> Option<Self> {
		[Self::Operators, Self::Everyone].into_iter().find(|a| a.code() == code)
	}
}

/// A server somebody else shares: only the logins that need nothing more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedServer {
	pub server: ServerRegistration,
	/// Whose it is.
	pub by: String,
}

impl ServerRegistration {
	/// The server as others get it: without a place in a folder, and only with logins that work by themselves. A
	/// person's own sign-in to Microsoft Entra is nobody else's. `None`: no login is left.
	#[must_use]
	pub fn for_others(mut self) -> Option<Self> {
		self
			.logins
			.retain(|l| !matches!(l.auth, AuthMethod::EntraInteractive { .. }) && (l.has_secret || !l.auth.needs_secret()));
		if self
			.default_login
			.is_some_and(|d| self.logins.iter().all(|l| l.id != d))
		{
			self.default_login = None;
		}
		self.group = None;
		self.favorite = false;
		(!self.logins.is_empty()).then_some(self)
	}
}

/// Why a registration is invalid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistrationError {
	#[error("the default login is not one of this server's logins")]
	UnknownDefaultLogin,
	#[error("two logins have the same label `{0}`")]
	DuplicateLoginLabel(String),
	#[error("notes are longer than {0} characters")]
	NotesTooLong(usize),
}

impl ServerRegistration {
	pub const MAX_NOTES_CHARS: usize = 4_000;

	/// Checks the invariants that span fields.
	pub fn validate(&self) -> Result<(), RegistrationError> {
		if let Some(default) = self.default_login
			&& !self.logins.iter().any(|l| l.id == default)
		{
			return Err(RegistrationError::UnknownDefaultLogin);
		}
		let mut labels: Vec<String> = self.logins.iter().map(|l| l.label.as_str().to_lowercase()).collect();
		labels.sort_unstable();
		if let Some(w) = labels.windows(2).find(|w| w[0] == w[1]) {
			return Err(RegistrationError::DuplicateLoginLabel(w[0].clone()));
		}
		if self.notes.chars().count() > Self::MAX_NOTES_CHARS {
			return Err(RegistrationError::NotesTooLong(Self::MAX_NOTES_CHARS));
		}
		Ok(())
	}

	/// The login a one-click connect uses: the default, otherwise the first one.
	pub fn quick_login(&self) -> Option<&LoginProfile> {
		self
			.default_login
			.and_then(|id| self.logins.iter().find(|l| l.id == id))
			.or_else(|| self.logins.first())
	}
}

/// One saved way to log in to a server (e.g. `sa`, `app_reader`, Entra MFA).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginProfile {
	pub id: LoginProfileId,
	pub label: Name,
	pub auth: AuthMethod,
	/// Whether SSMW keeps the secret (encrypted). Otherwise it is asked for on every connect.
	pub remember_secret: bool,
	/// Set by the catalog when an encrypted secret is stored; never the secret itself.
	pub has_secret: bool,
	/// Database to connect to; `None` uses the login's default database.
	pub default_database: Option<String>,
}

/// How SSMW authenticates to SQL Server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthMethod {
	/// SQL Server authentication (login + password).
	SqlServer { user: String },
	/// Windows authentication with explicit credentials (`DOMAIN\user` + password).
	Windows { user: String },
	/// Microsoft Entra ID with user name and password.
	EntraPassword { user: String },
	/// The user signs in to Microsoft Entra ID themselves (with MFA): in the browser, or anywhere with a code.
	EntraInteractive {
		user_hint: Option<String>,
		tenant: Option<String>,
	},
	/// Microsoft Entra ID service principal (client secret).
	EntraServicePrincipal { client_id: String, tenant: String },
	/// Managed identity of the machine SSMW runs on (Azure only).
	EntraManagedIdentity { client_id: Option<String> },
	/// A pasted access token (never remembered).
	EntraAccessToken,
	/// Windows authentication as whoever is signed in to the computer SSMW runs on, where that is the user's own
	/// ([`OwnUser`]).
	WindowsUser,
}

/// How SQL Server recognizes the user of the computer SSMW runs on. Only where SSMW is that user's own program, or was
/// told to: a server that many people use signs everybody in as one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OwnUser {
	/// The Windows account. Local databases and named pipes can be reached too.
	Windows,
	/// The Kerberos ticket the user got (`kinit`), on macOS and Linux.
	Kerberos,
	/// The account a shared SSMW was given (a Kerberos keytab): everybody who uses it signs in as that.
	Service,
}

/// The ways to sign in to SQL Server that not every SSMW has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offers {
	/// As the user of the computer SSMW runs on.
	pub own_user: Option<OwnUser>,
	/// As the computer itself, with its managed identity.
	pub managed_identity: bool,
}

impl AuthMethod {
	/// Whether this method needs a secret (password, client secret, token).
	pub const fn needs_secret(&self) -> bool {
		!matches!(
			self,
			Self::EntraInteractive { .. } | Self::EntraManagedIdentity { .. } | Self::WindowsUser
		)
	}

	/// Whether something secret of this method may be remembered: what the user typed, or that they are signed in to
	/// Microsoft Entra.
	pub const fn can_remember_secret(&self) -> bool {
		matches!(self, Self::EntraInteractive { .. }) || (self.needs_secret() && !matches!(self, Self::EntraAccessToken))
	}

	/// Whether a secret kept for `self` is of use to `other` as well. It must never go where it wasn't meant for: a
	/// password to Microsoft Entra, or what Entra gave to a SQL Server.
	pub fn shares_secret_with(&self, other: &Self) -> bool {
		if matches!(self, Self::EntraInteractive { .. }) {
			return self == other;
		}
		std::mem::discriminant(self) == std::mem::discriminant(other)
	}

	/// The user name shown on tiles and status bars.
	pub fn display_user(&self) -> String {
		match self {
			Self::SqlServer { user } | Self::Windows { user } | Self::EntraPassword { user } => user.clone(),
			Self::EntraInteractive { user_hint, .. } => user_hint.clone().unwrap_or_else(|| "Entra (MFA)".to_owned()),
			Self::EntraServicePrincipal { client_id, .. } => format!("app {client_id}"),
			Self::EntraManagedIdentity { client_id } => client_id
				.as_ref()
				.map_or_else(|| "managed identity".to_owned(), |id| format!("managed identity {id}")),
			Self::EntraAccessToken => "access token".to_owned(),
			Self::WindowsUser => "Windows account".to_owned(),
		}
	}
}

/// TLS for the connection to SQL Server (same meaning as the `Encrypt` keyword).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EncryptMode {
	/// Encrypt only if the server requires it.
	Optional,
	/// Encrypt after pre-login (TDS 7.x). Default, as in current Microsoft drivers.
	#[default]
	Mandatory,
	/// Encrypt everything including pre-login (TDS 8.0, SQL Server 2022+ / Azure SQL).
	Strict,
}

/// `ApplicationIntent` keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ApplicationIntent {
	#[default]
	ReadWrite,
	ReadOnly,
}

/// Everything in the connect dialog's "Connection properties" besides the login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionOptions {
	pub encrypt: EncryptMode,
	/// Skip certificate validation. The UI shows a warning when this is on.
	pub trust_server_certificate: bool,
	/// Expected name in the server certificate when it differs from the host.
	pub host_name_in_certificate: Option<String>,
	pub connect_timeout_secs: u16,
	/// 0 = no timeout.
	pub command_timeout_secs: u32,
	pub application_name: String,
	pub application_intent: ApplicationIntent,
	pub multi_subnet_failover: bool,
	/// TDS packet size; `None` = server default.
	pub packet_size: Option<u16>,
}

impl Default for ConnectionOptions {
	fn default() -> Self {
		Self {
			encrypt: EncryptMode::Mandatory,
			trust_server_certificate: false,
			host_name_in_certificate: None,
			connect_timeout_secs: 15,
			command_timeout_secs: 0,
			application_name: "SSMW".to_owned(),
			application_intent: ApplicationIntent::ReadWrite,
			multi_subnet_failover: false,
			packet_size: None,
		}
	}
}

/// What kind of environment a server belongs to; drives the tile stripe and the status bar color, and how careful
/// SSMW is with destructive actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EnvironmentKind {
	Production,
	Staging,
	Test,
	Development,
	#[default]
	Unspecified,
}

/// An `#rrggbb` color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
	/// Parses `#rrggbb` (case-insensitive).
	pub fn parse_hex(text: &str) -> Option<Self> {
		let hex = text.strip_prefix('#')?;
		if hex.len() != 6 || !hex.is_ascii() {
			return None;
		}
		let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
		Some(Self(byte(0)?, byte(2)?, byte(4)?))
	}

	pub fn to_hex(self) -> String {
		format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
	}
}

/// Environment of a server plus an optional custom color (SSMS "use custom color").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EnvironmentTag {
	pub kind: EnvironmentKind,
	pub color: Option<Rgb>,
}

impl EnvironmentTag {
	/// Destructive statements and admin actions ask for confirmation on production servers.
	pub const fn requires_confirmation(self) -> bool {
		matches!(self.kind, EnvironmentKind::Production)
	}
}

/// How far a connection got before it failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ConnectStage {
	/// Finding the server and talking to it.
	Reach,
	/// Encrypting the connection.
	Encrypt,
	/// The server's certificate isn't one this machine trusts: trusting it anyway is the user's call.
	Certificate,
	/// The server refused the login (or the database).
	SignIn,
}

/// Whether a saved server answers (Connections Home's status dot).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reachability {
	/// A TCP connection was accepted after this many milliseconds.
	Up { millis: u32 },
	/// No answer, refused, or not resolvable.
	Down { reason: String },
	/// Not checked: a named instance without a port (its port comes from the SQL Server Browser at connect time).
	Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerGroup {
	pub id: GroupId,
	pub name: Name,
	pub parent: Option<GroupId>,
	pub sort_order: i32,
}

/// Why a folder change is invalid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GroupError {
	#[error("a folder cannot be moved into itself or one of its subfolders")]
	Cycle,
	#[error("parent folder does not exist")]
	UnknownParent,
	#[error("folders can be nested at most {0} levels deep")]
	TooDeep(usize),
	#[error("a folder named `{0}` already exists here")]
	DuplicateName(String),
}

/// Maximum folder nesting depth.
pub const MAX_GROUP_DEPTH: usize = 8;

/// Validates the folder tree after inserting or moving `candidate` (which may replace an existing folder with the
/// same id).
pub fn validate_group(groups: &[ServerGroup], candidate: &ServerGroup) -> Result<(), GroupError> {
	let parent_of = |id: GroupId| -> Option<Option<GroupId>> {
		if id == candidate.id {
			return Some(candidate.parent);
		}
		groups.iter().find(|g| g.id == id).map(|g| g.parent)
	};
	if let Some(parent) = candidate.parent
		&& parent_of(parent).is_none()
	{
		return Err(GroupError::UnknownParent);
	}
	let mut depth = 1;
	let mut cursor = candidate.parent;
	while let Some(id) = cursor {
		if id == candidate.id {
			return Err(GroupError::Cycle);
		}
		depth += 1;
		if depth > MAX_GROUP_DEPTH {
			return Err(GroupError::TooDeep(MAX_GROUP_DEPTH));
		}
		cursor = parent_of(id).flatten();
	}
	let lower = candidate.name.as_str().to_lowercase();
	if groups
		.iter()
		.any(|g| g.id != candidate.id && g.parent == candidate.parent && g.name.as_str().to_lowercase() == lower)
	{
		return Err(GroupError::DuplicateName(candidate.name.to_string()));
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Id;

	fn name(s: &str) -> Name {
		Name::new(s).expect("name")
	}

	fn login(id: u128, label: &str) -> LoginProfile {
		LoginProfile {
			id: LoginProfileId(Id::from_u128(id)),
			label: name(label),
			auth: AuthMethod::SqlServer { user: label.into() },
			remember_secret: true,
			has_secret: true,
			default_database: None,
		}
	}

	fn registration(logins: Vec<LoginProfile>, default: Option<u128>) -> ServerRegistration {
		ServerRegistration {
			id: RegistrationId(Id::from_u128(1)),
			name: name("Prod"),
			address: ServerAddress::parse("sql-prod-01").expect("address"),
			group: None,
			environment: EnvironmentTag {
				kind: EnvironmentKind::Production,
				color: None,
			},
			favorite: true,
			options: ConnectionOptions::default(),
			logins,
			default_login: default.map(|d| LoginProfileId(Id::from_u128(d))),
			notes: String::new(),
		}
	}

	#[test]
	fn quick_login_prefers_default_then_first() {
		let r = registration(vec![login(10, "sa"), login(11, "reader")], Some(11));
		assert_eq!(r.quick_login().map(|l| l.label.as_str()), Some("reader"));
		let r = registration(vec![login(10, "sa"), login(11, "reader")], None);
		assert_eq!(r.quick_login().map(|l| l.label.as_str()), Some("sa"));
		assert!(registration(vec![], None).quick_login().is_none());
	}

	#[test]
	fn validates_logins() {
		assert_eq!(
			registration(vec![login(10, "sa")], Some(99)).validate(),
			Err(RegistrationError::UnknownDefaultLogin)
		);
		assert_eq!(
			registration(vec![login(10, "SA"), login(11, "sa")], None).validate(),
			Err(RegistrationError::DuplicateLoginLabel("sa".into()))
		);
		assert_eq!(
			registration(vec![login(10, "sa"), login(11, "reader")], Some(10)).validate(),
			Ok(())
		);
	}

	#[test]
	fn auth_secret_rules() {
		assert!(AuthMethod::SqlServer { user: "sa".into() }.can_remember_secret());
		assert!(AuthMethod::EntraAccessToken.needs_secret());
		assert!(!AuthMethod::EntraAccessToken.can_remember_secret());
		assert!(!AuthMethod::WindowsUser.needs_secret());
		let entra = |hint: &str| AuthMethod::EntraInteractive {
			user_hint: Some(hint.to_owned()),
			tenant: None,
		};
		assert!(entra("a@b.c").can_remember_secret());
		let sql = |user: &str| AuthMethod::SqlServer { user: user.to_owned() };
		assert!(sql("sa").shares_secret_with(&sql("app")));
		assert!(!sql("sa").shares_secret_with(&entra("a@b.c")));
		assert!(!entra("a@b.c").shares_secret_with(&entra("d@b.c")));
		assert!(
			!AuthMethod::EntraInteractive {
				user_hint: None,
				tenant: None
			}
			.needs_secret()
		);
	}

	#[test]
	fn colors() {
		assert_eq!(Rgb::parse_hex("#C0FFEE"), Some(Rgb(0xc0, 0xff, 0xee)));
		assert_eq!(Rgb(1, 2, 3).to_hex(), "#010203");
		assert_eq!(Rgb::parse_hex("c0ffee"), None);
		assert_eq!(Rgb::parse_hex("#c0ffe"), None);
		assert_eq!(Rgb::parse_hex("#ééé"), None);
	}

	fn group(id: u128, label: &str, parent: Option<u128>) -> ServerGroup {
		ServerGroup {
			id: GroupId(Id::from_u128(id)),
			name: name(label),
			parent: parent.map(|p| GroupId(Id::from_u128(p))),
			sort_order: 0,
		}
	}

	#[test]
	fn folder_tree_rules() {
		let tree = vec![
			group(1, "Production", None),
			group(2, "EU", Some(1)),
			group(3, "Paris", Some(2)),
		];
		assert_eq!(validate_group(&tree, &group(4, "US", Some(1))), Ok(()));
		assert_eq!(
			validate_group(&tree, &group(1, "Production", Some(3))),
			Err(GroupError::Cycle)
		);
		assert_eq!(
			validate_group(&tree, &group(4, "x", Some(99))),
			Err(GroupError::UnknownParent)
		);
		assert_eq!(
			validate_group(&tree, &group(5, "eu", Some(1))),
			Err(GroupError::DuplicateName("eu".into()))
		);
		let mut deep = vec![group(100, "l1", None)];
		for i in 1..MAX_GROUP_DEPTH {
			deep.push(group(100 + i as u128, &format!("l{}", i + 1), Some(99 + i as u128)));
		}
		let too_deep = group(500, "deeper", Some(99 + MAX_GROUP_DEPTH as u128));
		assert_eq!(
			validate_group(&deep, &too_deep),
			Err(GroupError::TooDeep(MAX_GROUP_DEPTH))
		);
	}
}
