//! Identity & Access: SSMW's own users and roles (not SQL Server logins).

use serde::{Deserialize, Serialize};

use crate::{ApiTokenId, Timestamp, UserId};

/// What an SSMW user may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Role {
	/// Connect read-only (`ApplicationIntent=ReadOnly`), run only statements that read, no administrative actions.
	Reader,
	/// Connect and run anything SQL Server allows.
	Operator,
	/// Operator + manage SSMW users and shared connections.
	Admin,
}

/// What a call needs from the user making it. Every use case names one, and [`Role::allows`] is the only place
/// that decides — so a new call can't forget its check, and the whole policy reads as one table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
	/// Look at a server: the tree, properties, definitions, size reports.
	Browse,
	/// Run T-SQL in query windows that only reads (each batch passes `ssmw_tsql::readonly`).
	Read,
	/// Run any T-SQL in query windows.
	Query,
	/// See and steer how the server runs: backups, sessions, jobs, logs, configuration, its file system.
	Operate,
	/// Manage SSMW itself (users, shared connections).
	Administer,
}

impl Role {
	/// The role → permission table.
	pub const fn allows(self, permission: Permission) -> bool {
		match permission {
			Permission::Browse | Permission::Read => true,
			Permission::Query | Permission::Operate => matches!(self, Self::Operator | Self::Admin),
			Permission::Administer => matches!(self, Self::Admin),
		}
	}

	pub const fn can_write(self) -> bool {
		self.allows(Permission::Query)
	}

	/// May open query windows — readers too, for statements that only read. Not a write permission: that is
	/// [`Self::can_write`].
	pub const fn can_open_query_windows(self) -> bool {
		self.allows(Permission::Read)
	}

	pub const fn can_administer_ssmw(self) -> bool {
		self.allows(Permission::Administer)
	}
}

/// A login name for SSMW: 1–64 chars of `[a-z0-9._+@-]` (an e-mail address from a sign-in proxy fits),
/// case-insensitive (stored lower-case).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Username(String);

/// The user name is not acceptable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("user names are 1–64 characters of a–z, 0–9, '.', '_', '-', '+' or '@'")]
pub struct InvalidUsername;

impl Username {
	pub fn new(text: &str) -> Result<Self, InvalidUsername> {
		let lower = text.trim().to_ascii_lowercase();
		let valid = (1..=64).contains(&lower.len())
			&& lower
				.bytes()
				.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'@'));
		if valid { Ok(Self(lower)) } else { Err(InvalidUsername) }
	}

	pub fn as_str(&self) -> &str {
		&self.0
	}
}

impl TryFrom<String> for Username {
	type Error = InvalidUsername;

	fn try_from(value: String) -> Result<Self, Self::Error> {
		Self::new(&value)
	}
}

impl From<Username> for String {
	fn from(value: Username) -> Self {
		value.0
	}
}

/// An SSMW user account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
	pub id: UserId,
	pub username: Username,
	pub display_name: String,
	pub role: Role,
	pub disabled: bool,
}

/// A token a program signs in with as its user (the token itself is shown once, when it is made).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiToken {
	pub id: ApiTokenId,
	/// What the user calls it.
	pub name: String,
	/// It acts as a reader, whatever the role of its user.
	pub reads_only: bool,
	pub created_at: Timestamp,
	pub expires_at: Timestamp,
	pub last_used_at: Option<Timestamp>,
}

impl ApiToken {
	pub const MAX_NAME_CHARS: usize = 64;
	/// Days a token can last.
	pub const MAX_DAYS: u16 = 366;
	/// Tokens one user can have.
	pub const MOST: usize = 20;
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_permission_table() {
		use Permission::{Administer, Browse, Operate, Query};
		let table = [
			(Role::Reader, [true, false, false, false]),
			(Role::Operator, [true, true, true, false]),
			(Role::Admin, [true, true, true, true]),
		];
		for (role, expected) in table {
			let got = [Browse, Query, Operate, Administer].map(|p| role.allows(p));
			assert_eq!(got, expected, "{role:?}");
		}
	}

	#[test]
	fn usernames() {
		assert_eq!(
			Username::new(" Rawand.F ").map(|u| u.as_str().to_owned()),
			Ok("rawand.f".into())
		);
		assert_eq!(Username::new(""), Err(InvalidUsername));
		assert_eq!(Username::new("a b"), Err(InvalidUsername));
		assert_eq!(
			Username::new("Ana+ops@Example.com").map(|u| u.as_str().to_owned()),
			Ok("ana+ops@example.com".to_owned())
		);
		assert_eq!(Username::new(&"a".repeat(65)), Err(InvalidUsername));
	}

	#[test]
	fn roles() {
		assert!(!Role::Reader.can_write());
		assert!(Role::Operator.can_write() && !Role::Operator.can_administer_ssmw());
		assert!(Role::Admin.can_administer_ssmw());
		assert!(Role::Reader < Role::Admin);
	}
}
