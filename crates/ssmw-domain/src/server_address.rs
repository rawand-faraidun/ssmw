use std::fmt;

use serde::{Deserialize, Serialize};

/// Where a SQL Server instance lives, as typed in a connect dialog.
///
/// Accepted forms (same as SSMS / `sqlcmd`):
/// `host`, `host,port`, `host\instance`, `tcp:host,port`, `.`, `(local)`, `localhost`; and, where SSMW runs on the
/// user's own Windows computer, `(localdb)\name` and named pipes (`np:host`, `np:host\instance`,
/// `\\host\pipe\sql\query`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerAddress {
	host: String,
	target: Target,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Target {
	/// Default instance on the default port (1433).
	Default,
	Port(u16),
	/// Named instance, resolved through the SQL Server Browser service (UDP 1434).
	Instance(String),
	/// A SQL Server Express `LocalDB` of the user, started when it is asked for.
	LocalDb(String),
	/// The whole path of a named pipe: `\\host\pipe\sql\query`.
	Pipe(String),
}

/// Why a server address could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ServerAddressError {
	#[error("server name is empty")]
	Empty,
	#[error("port must be a number between 1 and 65535")]
	InvalidPort,
	#[error("instance name is empty")]
	EmptyInstance,
	#[error("instance name is longer than 16 characters")]
	InstanceTooLong,
	#[error("unsupported protocol prefix `{0}` (only `tcp:` and `np:` are supported)")]
	UnsupportedProtocol(String),
	#[error("server name contains invalid characters")]
	InvalidHost,
	#[error("not a named pipe: it looks like `\\\\host\\pipe\\sql\\query`")]
	InvalidPipe,
}

/// What stands before the instance of a `LocalDB`.
const LOCAL_DB: &str = "(localdb)";

impl ServerAddress {
	/// Default SQL Server TCP port.
	pub const DEFAULT_PORT: u16 = 1433;

	/// Parses an address as typed by a user.
	pub fn parse(input: &str) -> Result<Self, ServerAddressError> {
		let mut text = input.trim();
		if text.is_empty() {
			return Err(ServerAddressError::Empty);
		}
		if let Some(name) = local_db(text) {
			return name;
		}
		if text.starts_with(r"\\") {
			return pipe(text);
		}
		if let Some((prefix, rest)) = text.split_once(':') {
			match prefix.to_ascii_lowercase().as_str() {
				"tcp" => text = rest.trim(),
				"np" => return pipe_of(rest.trim()),
				"lpc" | "admin" => return Err(ServerAddressError::UnsupportedProtocol(prefix.to_owned())),
				_ => {}
			}
		}
		// `host:port` / `[v6]:port` (common outside the SQL Server world); SQL Server's own form is `host,port`.
		if !text.contains([',', '\\'])
			&& let Some((host, port)) = text.rsplit_once(':')
			&& !port.is_empty()
			&& port.bytes().all(|b| b.is_ascii_digit())
			&& (!host.contains(':') || (host.starts_with('[') && host.ends_with(']')))
		{
			let port: u16 = port.parse().map_err(|_| ServerAddressError::InvalidPort)?;
			if port == 0 {
				return Err(ServerAddressError::InvalidPort);
			}
			let host = normalize_host(host.trim())?;
			return Ok(Self {
				host,
				target: Target::Port(port),
			});
		}

		let (host, target) = if let Some((host, port)) = text.rsplit_once(',') {
			let port: u16 = port.trim().parse().map_err(|_| ServerAddressError::InvalidPort)?;
			if port == 0 {
				return Err(ServerAddressError::InvalidPort);
			}
			(host, Target::Port(port))
		} else if let Some((host, instance)) = text.split_once('\\') {
			let instance = instance.trim();
			if instance.is_empty() {
				return Err(ServerAddressError::EmptyInstance);
			}
			if instance.chars().count() > 16 {
				return Err(ServerAddressError::InstanceTooLong);
			}
			(host, Target::Instance(instance.to_owned()))
		} else {
			(text, Target::Default)
		};

		let host = normalize_host(host.trim())?;
		Ok(Self { host, target })
	}

	/// Builds an address from separate fields (connect dialog): `port` and `instance` are mutually exclusive.
	pub fn from_parts(host: &str, port: Option<u16>, instance: Option<&str>) -> Result<Self, ServerAddressError> {
		match (port, instance.map(str::trim).filter(|i| !i.is_empty())) {
			(Some(0), _) => Err(ServerAddressError::InvalidPort),
			(Some(port), _) => Self::parse(&format!("{},{port}", host.trim())),
			(None, Some(instance)) => Self::parse(&format!("{}\\{instance}", host.trim())),
			(None, None) => Self::parse(host),
		}
	}

	/// Host name or IP address to connect to. `(localdb)` for a `LocalDB`.
	pub fn host(&self) -> &str {
		&self.host
	}

	/// Explicit TCP port, if one was given.
	pub fn port(&self) -> Option<u16> {
		match self.target {
			Target::Port(port) => Some(port),
			_ => None,
		}
	}

	/// Named instance, if one was given.
	pub fn instance(&self) -> Option<&str> {
		match &self.target {
			Target::Instance(name) => Some(name),
			_ => None,
		}
	}

	/// The name of the user's `LocalDB`, if it is one.
	pub fn local_db(&self) -> Option<&str> {
		match &self.target {
			Target::LocalDb(name) => Some(name),
			_ => None,
		}
	}

	/// The path of the named pipe, if it is one.
	pub fn pipe(&self) -> Option<&str> {
		match &self.target {
			Target::Pipe(path) => Some(path),
			_ => None,
		}
	}

	/// What belongs into the field for the host when port and instance have fields of their own.
	pub fn host_field(&self) -> String {
		match &self.target {
			Target::LocalDb(_) | Target::Pipe(_) => self.to_string(),
			_ => self.host.clone(),
		}
	}
}

/// `(localdb)\name`; `None` when it is something else.
fn local_db(text: &str) -> Option<Result<ServerAddress, ServerAddressError>> {
	let rest = text
		.get(..LOCAL_DB.len())
		.filter(|start| start.eq_ignore_ascii_case(LOCAL_DB))
		.map(|_| &text[LOCAL_DB.len()..])?;
	let Some(name) = rest.strip_prefix(['\\', '/']).map(str::trim).filter(|n| !n.is_empty()) else {
		return Some(Err(ServerAddressError::EmptyInstance));
	};
	// `.\name` is one that is shared between the users of the computer.
	if name.chars().count() > 128 || name.chars().any(|c| c.is_control() || ",;'\"/:".contains(c)) {
		return Some(Err(ServerAddressError::InvalidHost));
	}
	Some(Ok(ServerAddress {
		host: LOCAL_DB.to_owned(),
		target: Target::LocalDb(name.to_owned()),
	}))
}

/// `\\host\pipe\…`
fn pipe(text: &str) -> Result<ServerAddress, ServerAddressError> {
	let mut parts = text.trim_start_matches('\\').splitn(3, '\\');
	let (host, pipe, name) = (parts.next(), parts.next(), parts.next());
	let named = pipe.is_some_and(|p| p.eq_ignore_ascii_case("pipe")) && name.is_some_and(|n| !n.is_empty());
	if !text.starts_with(r"\\") || text.starts_with(r"\\\") || !named || text.chars().any(char::is_control) {
		return Err(ServerAddressError::InvalidPipe);
	}
	Ok(ServerAddress {
		host: normalize_host(host.unwrap_or_default())?,
		target: Target::Pipe(text.to_owned()),
	})
}

/// What follows `np:`: a path, or a server whose pipe has the usual name.
fn pipe_of(text: &str) -> Result<ServerAddress, ServerAddressError> {
	if text.starts_with(r"\\") {
		return pipe(text);
	}
	let (host, instance) = text.split_once('\\').unwrap_or((text, ""));
	let host = normalize_host(host.trim())?;
	let server = if host.eq_ignore_ascii_case("localhost") {
		"."
	} else {
		&host
	};
	let path = match instance.trim() {
		"" => format!(r"\\{server}\pipe\sql\query"),
		name if name.chars().count() > 16 => return Err(ServerAddressError::InstanceTooLong),
		name => format!(r"\\{server}\pipe\MSSQL${name}\sql\query"),
	};
	pipe(&path)
}

fn normalize_host(host: &str) -> Result<String, ServerAddressError> {
	if host.is_empty() {
		return Err(ServerAddressError::Empty);
	}
	if host == "." || host.eq_ignore_ascii_case("(local)") {
		return Ok("localhost".to_owned());
	}
	let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
	let valid = !bare.is_empty()
		&& bare
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'));
	if !valid {
		return Err(ServerAddressError::InvalidHost);
	}
	Ok(bare.to_owned())
}

impl TryFrom<String> for ServerAddress {
	type Error = ServerAddressError;

	fn try_from(value: String) -> Result<Self, Self::Error> {
		Self::parse(&value)
	}
}

impl From<ServerAddress> for String {
	fn from(value: ServerAddress) -> Self {
		value.to_string()
	}
}

impl fmt::Display for ServerAddress {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let host = if self.host.contains(':') {
			format!("[{}]", self.host)
		} else {
			self.host.clone()
		};
		match &self.target {
			Target::Default => f.write_str(&host),
			Target::Port(port) => write!(f, "{host},{port}"),
			Target::Instance(name) | Target::LocalDb(name) => write!(f, "{host}\\{name}"),
			Target::Pipe(path) => f.write_str(path),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn parse(s: &str) -> ServerAddress {
		ServerAddress::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
	}

	#[test]
	fn plain_host_uses_default_instance() {
		let a = parse("sql-prod-01");
		assert_eq!(a.host(), "sql-prod-01");
		assert_eq!(a.port(), None);
		assert_eq!(a.instance(), None);
	}

	#[test]
	fn host_with_port() {
		let a = parse(" db.example.com , 14330 ");
		assert_eq!(a.host(), "db.example.com");
		assert_eq!(a.port(), Some(14330));
		assert_eq!(a.to_string(), "db.example.com,14330");
	}

	#[test]
	fn named_instance() {
		let a = parse(r"WINBOX\SQLEXPRESS");
		assert_eq!(a.host(), "WINBOX");
		assert_eq!(a.instance(), Some("SQLEXPRESS"));
		assert_eq!(a.to_string(), r"WINBOX\SQLEXPRESS");
	}

	#[test]
	fn local_aliases() {
		assert_eq!(parse(".").host(), "localhost");
		assert_eq!(parse("(local)").host(), "localhost");
		assert_eq!(parse(r".\SQL2022").instance(), Some("SQL2022"));
	}

	#[test]
	fn tcp_prefix_is_accepted() {
		let a = parse("tcp:10.0.0.5,1433");
		assert_eq!(a.host(), "10.0.0.5");
		assert_eq!(a.port(), Some(1433));
	}

	#[test]
	fn ipv6_in_brackets() {
		let a = parse("[::1],1433");
		assert_eq!(a.host(), "::1");
		assert_eq!(a.to_string(), "[::1],1433");
	}

	#[test]
	fn colon_port_and_parts() {
		let a = parse("localhost:1433");
		assert_eq!((a.host(), a.port()), ("localhost", Some(1433)));
		let a = parse("[::1]:14333");
		assert_eq!((a.host(), a.port()), ("::1", Some(14333)));
		assert_eq!(parse("tcp:db:1500").port(), Some(1500));
		let a = ServerAddress::from_parts("db.example", Some(1500), None).expect("parts");
		assert_eq!(a.to_string(), "db.example,1500");
		let a = ServerAddress::from_parts("box", None, Some("SQLEXPRESS")).expect("parts");
		assert_eq!(a.instance(), Some("SQLEXPRESS"));
		assert_eq!(
			ServerAddress::from_parts("box", Some(0), None),
			Err(ServerAddressError::InvalidPort)
		);
	}

	#[test]
	fn local_db_by_its_name() {
		let a = parse(r"(LocalDB)\MSSQLLocalDB");
		assert_eq!(a.local_db(), Some("MSSQLLocalDB"));
		assert_eq!((a.port(), a.instance(), a.pipe()), (None, None, None));
		assert_eq!(a.to_string(), r"(localdb)\MSSQLLocalDB");
		assert_eq!(a.host_field(), a.to_string());
		assert_eq!(parse(&a.to_string()), a);
		assert_eq!(parse(r"(localdb)\.\shared").local_db(), Some(r".\shared"));
		assert_eq!(
			ServerAddress::parse("(localdb)"),
			Err(ServerAddressError::EmptyInstance)
		);
		assert_eq!(
			ServerAddress::from_parts(r"(localdb)\x", Some(1433), None),
			Err(ServerAddressError::InvalidHost)
		);
	}

	#[test]
	fn named_pipes() {
		let a = parse(r"\\db01\pipe\sql\query");
		assert_eq!((a.host(), a.pipe()), ("db01", Some(r"\\db01\pipe\sql\query")));
		assert_eq!(parse(&a.to_string()), a);
		assert_eq!(parse("np:db01"), a);
		let own = parse(r"np:.\SQLEXPRESS");
		assert_eq!(
			(own.host(), own.pipe()),
			("localhost", Some(r"\\.\pipe\MSSQL$SQLEXPRESS\sql\query"))
		);
		assert_eq!(parse(r"np:\\.\pipe\LOCALDB#1A2B\tsql\query").host(), "localhost");
		for bad in [
			r"\\db01",
			r"\\db01\share\file",
			r"\\\db01\pipe\x",
			r"\\db01\pipe\",
			"np:db 01",
		] {
			assert!(ServerAddress::parse(bad).is_err(), "{bad}");
		}
	}

	#[test]
	fn rejects_bad_input() {
		assert_eq!(ServerAddress::parse("  "), Err(ServerAddressError::Empty));
		assert_eq!(ServerAddress::parse("host,0"), Err(ServerAddressError::InvalidPort));
		assert_eq!(ServerAddress::parse("host,99999"), Err(ServerAddressError::InvalidPort));
		assert_eq!(ServerAddress::parse(r"host\"), Err(ServerAddressError::EmptyInstance));
		assert_eq!(
			ServerAddress::parse(r"host\abcdefghijklmnopq"),
			Err(ServerAddressError::InstanceTooLong)
		);
		assert_eq!(
			ServerAddress::parse("lpc:host"),
			Err(ServerAddressError::UnsupportedProtocol("lpc".into()))
		);
		assert_eq!(ServerAddress::parse("ho st"), Err(ServerAddressError::InvalidHost));
	}
}
