//! SQL Server adapter built on Microsoft `mssql-tds`: opens connections (enforcing the target policy), runs
//! buffered metadata queries, and reads server facts. Streaming execution arrives with query windows (M2).

mod convert;
mod explorer;
mod files;
mod session;

use std::net::IpAddr;

use async_trait::async_trait;
use mssql_tds::connection::client_context::{ClientContext, TdsAuthenticationMethod};
use mssql_tds::connection_provider::tds_connection_provider::TdsConnectionProvider;
use mssql_tds::core::EncryptionSetting;
use ssmw_application::ports::{ConnectRequest, SqlCredential, SqlSession, SqlSessionFactory};
use ssmw_application::targets::TargetPolicy;
use ssmw_application::{Error, Result};
use ssmw_domain::ServerAddress;
use ssmw_domain::connection::{ApplicationIntent, ConnectStage, EncryptMode, OwnUser};

pub use crate::explorer::MssqlBrowser;
pub use crate::session::MssqlSession;

/// Opens SQL Server connections.
#[derive(Debug, Clone, Default)]
pub struct MssqlFactory {
	policy: TargetPolicy,
	/// Host that `localhost` / loopback addresses are sent to (e.g. `host.docker.internal` when SSMW runs in a
	/// container, where loopback would be the container itself).
	loopback_alias: Option<String>,
	/// SSMW is the program of the user of this computer: it may sign in as them.
	own_user: Option<OwnUser>,
}

/// How SQL Server recognizes the user of this computer.
pub const fn own_user() -> OwnUser {
	if cfg!(windows) {
		OwnUser::Windows
	} else {
		OwnUser::Kerberos
	}
}

/// Whether this process runs inside a container (Docker or Podman).
pub fn in_container() -> bool {
	std::path::Path::new("/.dockerenv").exists() || std::path::Path::new("/run/.containerenv").exists()
}

fn is_loopback(host: &str) -> bool {
	host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl MssqlFactory {
	pub const fn new(policy: TargetPolicy, loopback_alias: Option<String>) -> Self {
		Self {
			policy,
			loopback_alias,
			own_user: None,
		}
	}

	/// Signs in as the user of this computer when a server asks for that, and reaches what only they can: their
	/// `LocalDB`s, named pipes, a local server without TCP. Never for an SSMW that several people use: it would sign
	/// everybody in as the account it runs under.
	#[must_use]
	pub const fn for_own_user(mut self) -> Self {
		self.own_user = Some(own_user());
		self
	}

	/// Signs in as the account this SSMW was given (Kerberos), for everybody who uses it.
	#[must_use]
	pub const fn for_service_account(mut self) -> Self {
		self.own_user = Some(OwnUser::Service);
		self
	}

	/// The host actually dialled for an address.
	fn dial_host<'a>(&'a self, address: &'a ServerAddress) -> &'a str {
		match &self.loopback_alias {
			Some(alias) if is_loopback(address.host()) => alias,
			_ => address.host(),
		}
	}

	/// Resolves the host once and checks every address against the policy; the connection then goes to a checked
	/// address so DNS can't be swapped in between (rebinding).
	async fn resolve(&self, address: &ServerAddress) -> Result<IpAddr> {
		let host = self.dial_host(address);
		let ips: Vec<IpAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
			vec![ip]
		} else {
			let port = address.port().unwrap_or(ServerAddress::DEFAULT_PORT);
			tokio::net::lookup_host((host, port))
				.await
				.map_err(|e| Error::Connection(format!("cannot resolve `{host}`: {e}")))?
				.map(|sa| sa.ip())
				.collect()
		};
		self.policy.check(host, &ips)?;
		Ok(pick(&ips))
	}
}

impl MssqlFactory {
	/// Where the driver connects to, checked against the policy, and whether that is this machine's stand-in.
	async fn source(&self, request: &ConnectRequest) -> Result<(String, bool)> {
		let address = &request.address;
		let on_windows = matches!(self.own_user, Some(OwnUser::Windows));
		if (address.local_db().is_some() || address.pipe().is_some()) && !on_windows {
			return Err(Error::Invalid(
				"LocalDB and named pipes can only be reached by SSMW on the user's own Windows computer".into(),
			));
		}
		if let Some(name) = address.local_db() {
			self
				.policy
				.check("localhost", &[IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)])?;
			return Ok((format!(r"(localdb)\{name}"), false));
		}
		let ip = self.resolve(address).await?;
		if let Some(path) = address.pipe() {
			return Ok((format!("np:{path}"), false));
		}
		let dial = self.dial_host(address);
		let aliased = dial != address.host();
		// As it was typed, the driver also tries shared memory and named pipes: a local SQL Server often has no TCP.
		if on_windows && is_loopback(dial) && address.port().is_none() {
			let instance = address.instance().map(|i| format!("\\{i}")).unwrap_or_default();
			return Ok((format!("{dial}{instance}"), aliased));
		}
		// Kerberos knows servers by name.
		if matches!(request.credential, SqlCredential::OwnUser) {
			return Ok((endpoint(dial, address), aliased));
		}
		Ok((data_source(ip, dial, address), aliased))
	}
}

/// The address to connect to. IPv4 is preferred because the driver's data-source syntax has no IPv6 form
/// (`localhost` often resolves to `::1` first inside containers).
fn pick(ips: &[IpAddr]) -> IpAddr {
	ips.iter().copied().find(IpAddr::is_ipv4).unwrap_or(ips[0])
}

/// Explains the most common surprise: inside a container (without a loopback alias) `localhost` is the container.
fn loopback_hint(address: &ServerAddress, aliased: bool, err: Error) -> Error {
	let host = address.host();
	let hint = if is_loopback(host) && !aliased && in_container() {
		format!(
			". SSMW runs in a container, where `{host}` is the container itself — use `host.docker.internal` to reach a \
			 SQL Server on your machine, or the container name if both share a Docker network"
		)
	} else if aliased {
		format!(
			" (`{host}` was sent to your machine through the container's loopback alias; on Linux run the container with \
			 `--add-host=host.docker.internal:host-gateway`)"
		)
	} else {
		return err;
	};
	match err {
		// Further on, the right server was found.
		Error::Connect {
			stage: ConnectStage::Reach,
			message,
		} => Error::Connect {
			stage: ConnectStage::Reach,
			message: format!("{message}{hint}"),
		},
		other => other,
	}
}

fn data_source(ip: IpAddr, dial_host: &str, address: &ServerAddress) -> String {
	let host = match ip {
		IpAddr::V4(v4) => v4.to_string(),
		// No IPv6 literal syntax in the driver: hand it the name and let it resolve (the policy already checked
		// every address the name resolves to).
		IpAddr::V6(_) => dial_host.to_owned(),
	};
	endpoint(&host, address)
}

fn endpoint(host: &str, address: &ServerAddress) -> String {
	match (address.instance(), address.port()) {
		(Some(instance), _) => format!("{host}\\{instance}"),
		(None, port) => format!("tcp:{host},{}", port.unwrap_or(ServerAddress::DEFAULT_PORT)),
	}
}

fn context(request: &ConnectRequest) -> Result<ClientContext> {
	let mut ctx = ClientContext::default();
	// Like SSMS: no language in the login, so the login's default language (date format, first weekday, messages)
	// applies instead of the driver's `us_english`.
	ctx.language = String::new();
	let o = &request.options;
	ctx.application_name.clone_from(&o.application_name);
	ctx.connect_timeout = u32::from(o.connect_timeout_secs);
	ctx.multi_subnet_failover = Some(o.multi_subnet_failover);
	if let Some(size) = o.packet_size {
		ctx.packet_size = size;
	}
	if matches!(o.application_intent, ApplicationIntent::ReadOnly) {
		ctx.application_intent = mssql_tds::message::login_options::ApplicationIntent::ReadOnly;
	}
	ctx.encryption_options.mode = match o.encrypt {
		EncryptMode::Optional => EncryptionSetting::PreferOff,
		EncryptMode::Mandatory => EncryptionSetting::Required,
		EncryptMode::Strict => EncryptionSetting::Strict,
	};
	ctx.encryption_options.trust_server_certificate = o.trust_server_certificate;
	// We connect to a resolved IP; validate the certificate against the name the user typed.
	let host = request.address.host();
	ctx.encryption_options.host_name_in_cert = o
		.host_name_in_certificate
		.clone()
		.or_else(|| (host.parse::<IpAddr>().is_err() && request.address.local_db().is_none()).then(|| host.to_owned()));
	if let Some(db) = &request.database {
		ctx.database.clone_from(db);
	}
	match &request.credential {
		SqlCredential::SqlServer { user, password } => {
			ctx.tds_authentication_method = TdsAuthenticationMethod::Password;
			ctx.user_name.clone_from(user);
			ctx.password.clone_from(password);
		}
		SqlCredential::AccessToken(token) => {
			ctx.tds_authentication_method = TdsAuthenticationMethod::AccessToken;
			ctx.access_token = Some(token.clone());
		}
		// `ssmw_application::entra::WithTokens` stands before this factory.
		SqlCredential::Entra(_) => return Err(Error::Internal("a sign-in without its token".into())),
		SqlCredential::OwnUser => ctx.tds_authentication_method = TdsAuthenticationMethod::SSPI,
		SqlCredential::Windows { .. } => {
			return Err(Error::Invalid(
				"SSMW can't sign in with the name and password of a Windows user; \
				 use SQL Server or Microsoft Entra authentication"
					.into(),
			));
		}
	}
	Ok(ctx)
}

#[async_trait]
impl SqlSessionFactory for MssqlFactory {
	async fn open(&self, request: ConnectRequest) -> Result<Box<dyn SqlSession>> {
		if matches!(request.credential, SqlCredential::OwnUser) && self.own_user.is_none() {
			return Err(Error::Invalid(
				"SSMW signs in with a Windows account only on that user's own computer, as the desktop app, or with one \
				 of its own (SSMW_KERBEROS); use SQL Server or Microsoft Entra authentication"
					.into(),
			));
		}
		let (source, aliased) = self.source(&request).await?;
		let ctx = context(&request)?;
		tracing::debug!(server = %request.address, %source, "connecting to SQL Server");
		let client = TdsConnectionProvider {}
			.create_client(ctx, &source, None)
			.await
			.map_err(|e| loopback_hint(&request.address, aliased, convert::connect_error(&e)))?;
		Ok(Box::new(MssqlSession::new(client)))
	}

	async fn reach(&self, address: &ServerAddress) -> Result<Option<std::time::Duration>> {
		if address.local_db().is_some() || address.pipe().is_some() {
			return Ok(None);
		}
		// Without TCP it may still be there.
		if matches!(self.own_user, Some(OwnUser::Windows)) && is_loopback(address.host()) && address.port().is_none() {
			return Ok(None);
		}
		let port = match (address.instance(), address.port()) {
			(Some(_), None) => return Ok(None),
			(_, port) => port.unwrap_or(ServerAddress::DEFAULT_PORT),
		};
		let ip = self.resolve(address).await?;
		let started = std::time::Instant::now();
		match tokio::time::timeout(REACH_TIMEOUT, tokio::net::TcpStream::connect((ip, port))).await {
			Ok(Ok(_)) => Ok(Some(started.elapsed())),
			Ok(Err(e)) => Err(Error::Connection(format!("{ip}:{port}: {e}"))),
			Err(_) => Err(Error::Connection(format!(
				"{ip}:{port} did not answer within {} s",
				REACH_TIMEOUT.as_secs()
			))),
		}
	}
}

/// How long a reachability check waits for the TCP handshake.
const REACH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

#[cfg(test)]
mod tests {
	use ssmw_domain::connection::ConnectionOptions;

	use super::*;

	fn request(addr: &str, credential: SqlCredential) -> ConnectRequest {
		ConnectRequest {
			address: ServerAddress::parse(addr).expect("addr"),
			options: ConnectionOptions::default(),
			credential,
			database: Some("master".into()),
		}
	}

	#[test]
	fn data_sources() {
		let a = ServerAddress::parse("db.example,14330").expect("a");
		assert_eq!(
			data_source("10.1.2.3".parse().expect("ip"), a.host(), &a),
			"tcp:10.1.2.3,14330"
		);
		let a = ServerAddress::parse(r"host\SQLEXPRESS").expect("a");
		assert_eq!(
			data_source("10.1.2.3".parse().expect("ip"), a.host(), &a),
			r"10.1.2.3\SQLEXPRESS"
		);
		let a = ServerAddress::parse("v6only.example").expect("a");
		assert_eq!(
			data_source("2001:db8::1".parse().expect("ip"), a.host(), &a),
			"tcp:v6only.example,1433"
		);
	}

	#[test]
	fn loopback_alias_only_applies_to_loopback() {
		let f = MssqlFactory::new(TargetPolicy::default(), Some("host.docker.internal".into()));
		for local in ["localhost", "127.0.0.1", "[::1]"] {
			let a = ServerAddress::parse(local).expect("a");
			assert_eq!(f.dial_host(&a), "host.docker.internal", "{local}");
		}
		let a = ServerAddress::parse("sql01").expect("a");
		assert_eq!(f.dial_host(&a), "sql01");
		let plain = MssqlFactory::default();
		assert_eq!(
			plain.dial_host(&ServerAddress::parse("localhost").expect("a")),
			"localhost"
		);
	}

	#[test]
	fn prefers_ipv4() {
		let ips: Vec<IpAddr> = vec!["::1".parse().expect("v6"), "127.0.0.1".parse().expect("v4")];
		assert_eq!(pick(&ips), "127.0.0.1".parse::<IpAddr>().expect("v4"));
		let only6: Vec<IpAddr> = vec!["::1".parse().expect("v6")];
		assert_eq!(pick(&only6), only6[0]);
	}

	#[test]
	fn certificate_name_defaults_to_the_typed_host() {
		let sa = SqlCredential::SqlServer {
			user: "sa".into(),
			password: "x".into(),
		};
		let ctx = context(&request("sql01.corp.example", sa.clone())).expect("ctx");
		assert_eq!(
			ctx.encryption_options.host_name_in_cert.as_deref(),
			Some("sql01.corp.example")
		);
		assert!(matches!(ctx.encryption_options.mode, EncryptionSetting::Required));
		let ctx = context(&request("10.0.0.1", sa)).expect("ctx");
		assert_eq!(ctx.encryption_options.host_name_in_cert, None);
	}

	#[test]
	fn windows_credentials_are_refused_clearly() {
		let w = SqlCredential::Windows {
			user: r"CORP\me".into(),
			password: "x".into(),
		};
		assert!(matches!(context(&request("h", w)), Err(Error::Invalid(_))));
	}

	#[tokio::test]
	async fn only_the_users_own_ssmw_signs_in_as_them() {
		let shared = MssqlFactory::default();
		let err = shared
			.open(request("localhost", SqlCredential::OwnUser))
			.await
			.err()
			.expect("refused");
		assert!(matches!(err, Error::Invalid(_)), "{err}");
		let sa = || SqlCredential::SqlServer {
			user: "sa".into(),
			password: "x".into(),
		};
		for local in [r"(localdb)\MSSQLLocalDB", r"\\.\pipe\sql\query", "np:db01"] {
			let err = shared.open(request(local, sa())).await.err().expect("refused");
			assert!(matches!(err, Error::Invalid(_)), "{local}: {err}");
		}
		let ctx = context(&request("db01.corp.example", SqlCredential::OwnUser)).expect("ctx");
		assert!(ctx.integrated_security());
	}

	#[tokio::test]
	async fn an_own_ssmw_reaches_what_its_user_can() {
		let on = |own_user| MssqlFactory {
			own_user: Some(own_user),
			..MssqlFactory::default()
		};
		let source = async |factory: &MssqlFactory, address: &str, credential| {
			let (source, _) = factory.source(&request(address, credential)).await.expect(address);
			source
		};
		let windows = on(OwnUser::Windows);
		for (address, expected) in [
			(r"(localdb)\MSSQLLocalDB", r"(localdb)\MSSQLLocalDB"),
			(r"np:.\SQLEXPRESS", r"np:\\.\pipe\MSSQL$SQLEXPRESS\sql\query"),
			// No `tcp:`: shared memory is tried too.
			(".", "localhost"),
			(r".\SQLEXPRESS", r"localhost\SQLEXPRESS"),
			("localhost,1433", "tcp:localhost,1433"),
		] {
			assert_eq!(source(&windows, address, SqlCredential::OwnUser).await, expected);
		}
		// By name, for the ticket; with a password by the address that was checked.
		let kerberos = on(OwnUser::Kerberos);
		assert_eq!(
			source(&kerberos, "localhost", SqlCredential::OwnUser).await,
			"tcp:localhost,1433"
		);
		let sa = SqlCredential::SqlServer {
			user: "sa".into(),
			password: "x".into(),
		};
		assert_eq!(source(&kerberos, "localhost", sa).await, "tcp:127.0.0.1,1433");
		// A policy holds for local databases too.
		let elsewhere = MssqlFactory {
			policy: TargetPolicy::parse("10.0.0.0/8").expect("policy"),
			..on(OwnUser::Windows)
		};
		let refused = elsewhere.source(&request(r"(localdb)\x", SqlCredential::OwnUser)).await;
		assert!(matches!(refused, Err(Error::TargetNotAllowed(_))));
	}

	#[tokio::test]
	async fn metadata_addresses_are_refused_before_connecting() {
		let f = MssqlFactory::default();
		let sa = SqlCredential::SqlServer {
			user: "sa".into(),
			password: "x".into(),
		};
		let err = f.open(request("169.254.169.254", sa)).await.err().expect("refused");
		assert!(matches!(err, Error::TargetNotAllowed(_)), "{err}");
	}
}
