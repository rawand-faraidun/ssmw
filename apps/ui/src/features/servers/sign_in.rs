//! The ways to sign in to a server that the forms of the servers page offer.

use leptos::prelude::*;
use ssmw_domain::connection::{AuthMethod, OwnUser};

/// The values of the list.
pub(super) const SQL: &str = "sql";
pub(super) const OWN_USER: &str = "own-user";
pub(super) const ENTRA_TOKEN: &str = "entra-token";
/// One the forms have no fields for, saved by an import or another SSMW: kept as it is.
pub(super) const OTHER: &str = "other";

/// What a new login starts with: where SSMW runs on the user's own Windows, their account, as in SSMS.
pub(super) const fn usual(own: Option<OwnUser>) -> &'static str {
	match own {
		Some(OwnUser::Windows) => OWN_USER,
		_ => SQL,
	}
}

/// The entry for an account, and its user.
pub(super) fn method_of(auth: &AuthMethod, own: Option<OwnUser>) -> (&'static str, String) {
	match auth {
		AuthMethod::SqlServer { user } => (SQL, user.clone()),
		AuthMethod::EntraAccessToken => (ENTRA_TOKEN, String::new()),
		AuthMethod::WindowsUser if own.is_some() => (OWN_USER, String::new()),
		other => (OTHER, other.display_user()),
	}
}

pub(super) fn auth_of(method: &str, user: &str) -> AuthMethod {
	match method {
		OWN_USER => AuthMethod::WindowsUser,
		ENTRA_TOKEN => AuthMethod::EntraAccessToken,
		_ => AuthMethod::SqlServer {
			user: user.trim().to_owned(),
		},
	}
}

/// Whether the name is typed.
pub(super) fn has_name(method: &str) -> bool {
	method == SQL
}

/// Whether a password or a token is typed.
pub(super) fn has_secret(method: &str) -> bool {
	matches!(method, SQL | ENTRA_TOKEN)
}

/// The entries of the list.
pub(super) fn options(own: Option<OwnUser>) -> impl IntoView {
	view! {
		<option value=SQL>{t!("SQL Server login")}</option>
		{own
			.map(|own| {
				view! {
					<option value=OWN_USER>
						{match own {
							OwnUser::Windows => t!("Windows account"),
							OwnUser::Kerberos => t!("Windows account (Kerberos ticket)"),
						}}
					</option>
				}
			})}
		<option value=ENTRA_TOKEN>{t!("Microsoft Entra access token")}</option>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_own_account_only_where_it_works() {
		let saved = AuthMethod::WindowsUser;
		assert_eq!(method_of(&saved, Some(OwnUser::Windows)).0, OWN_USER);
		assert_eq!(method_of(&saved, None).0, OTHER);
		assert_eq!(auth_of(OWN_USER, "ignored"), saved);
		assert_eq!(auth_of(SQL, " sa "), AuthMethod::SqlServer { user: "sa".into() });
		assert_eq!((usual(Some(OwnUser::Windows)), usual(None)), (OWN_USER, SQL));
		assert_eq!(usual(Some(OwnUser::Kerberos)), SQL);
	}
}
