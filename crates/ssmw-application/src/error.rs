/// Errors use cases return. Adapters map their own failures into these at the boundary; messages must be safe to
/// show to users (no secrets, no connection strings).
#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("not found")]
	NotFound,
	#[error("{0}")]
	Invalid(String),
	#[error("{0}")]
	Conflict(String),
	#[error("not allowed")]
	Forbidden,
	#[error("sign-in required")]
	Unauthorized,
	#[error("storage error: {0}")]
	Storage(String),
	#[error("cryptography error")]
	Crypto,
	/// SQL Server returned an error (number and message are shown to the user, as SSMS does).
	#[error("Msg {number}, Level {class}: {message}")]
	Sql {
		number: u32,
		class: u8,
		line: Option<u32>,
		message: String,
	},
	/// The server could not be reached or the login failed.
	#[error("{0}")]
	Connection(String),
	/// A new connection failed: how far it got, and why.
	#[error("{message}")]
	Connect {
		stage: ssmw_domain::connection::ConnectStage,
		message: String,
	},
	/// Nobody is signed in to Microsoft Entra for this login (any more).
	#[error("{}", ssmw_domain::entra::SIGN_IN_NEEDED)]
	EntraSignIn,
	/// The user cancelled the operation.
	#[error("cancelled")]
	Cancelled,
	/// SSMW gave up waiting (its own deadline for metadata calls; the server stops the work when told).
	#[error("{0}")]
	Timeout(String),
	/// The target is outside `SSMW_ALLOWED_TARGETS`.
	#[error("{0}")]
	TargetNotAllowed(String),
	#[error("internal error: {0}")]
	Internal(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
