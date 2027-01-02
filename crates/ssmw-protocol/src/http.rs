//! Bodies of the few plain-HTTP endpoints (`/api/auth/*`). Same postcard encoding as WebSocket frames, sent as
//! `application/x-postcard`; errors are an [`ApiError`](crate::ApiError) body with a matching HTTP status.

use serde::{Deserialize, Serialize};
use ssmw_domain::identity::User;

/// Content type of postcard bodies.
pub const CONTENT_TYPE: &str = "application/x-postcard";

/// The page that sends somebody to the sign-in service.
pub const SERVICE_START: &str = "/api/auth/oidc/start";

/// Where the service sends them back to.
pub const SERVICE_BACK: &str = "/api/auth/oidc/callback";

/// Why a sign-in with the service failed: the `signin` value of the address they land on. The log says more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInProblem {
	/// They, or the service, said no there.
	Denied,
	/// The service knows them, but they may not use this SSMW.
	NotAllowed,
	/// It took too long, or was begun in another browser.
	Expired,
	/// The service can't be reached, or its answer is refused.
	Failed,
}

impl SignInProblem {
	pub const fn code(self) -> &'static str {
		match self {
			Self::Denied => "denied",
			Self::NotAllowed => "not-allowed",
			Self::Expired => "expired",
			Self::Failed => "failed",
		}
	}

	pub fn parse(code: &str) -> Option<Self> {
		[Self::Denied, Self::NotAllowed, Self::Expired, Self::Failed]
			.into_iter()
			.find(|p| p.code() == code)
	}
}

/// How the server authenticates its users.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthMode {
	Local,
	None,
	/// A reverse proxy signs people in; SSMW has no sign-in page or passwords.
	Proxy,
	/// A service people have an account at signs them in ([`SERVICE_START`]); administrators can have a password too.
	Oidc,
}

/// `GET /api/auth/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatus {
	pub mode: AuthMode,
	/// No account exists yet; the browser shows first-run setup.
	pub setup_required: bool,
	/// The signed-in user, if the session cookie is valid.
	pub user: Option<User>,
	/// What the sign-in service is called ([`AuthMode::Oidc`]).
	pub service: Option<String>,
	/// Whether the signed-in user has a password here, which they can change.
	pub has_password: bool,
	/// `SSMW_READ_ONLY`: everyone is a reader (the user's role says so already); the page says why.
	pub read_only: bool,
}

/// `POST /api/auth/login`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
	pub username: String,
	pub password: String,
}

/// `POST /api/auth/password`: the signed-in user changes their own password (`204`). Every other session of theirs
/// ends; the asking one stays, so this tab's open windows and SQL Server connections go on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordChange {
	pub current: ssmw_domain::Secret,
	pub new: ssmw_domain::Secret,
}

/// `POST /api/auth/setup` (first run).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupRequest {
	pub token: String,
	pub username: String,
	pub password: String,
}
