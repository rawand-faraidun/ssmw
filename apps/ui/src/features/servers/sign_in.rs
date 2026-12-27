//! The ways to sign in to a server that the forms of the servers page offer.

use leptos::prelude::*;
use ssmw_domain::connection::{AuthMethod, Offers, OwnUser};

/// The values of the list.
pub(super) const SQL: &str = "sql";
pub(super) const OWN_USER: &str = "own-user";
pub(super) const ENTRA_USER: &str = "entra-user";
pub(super) const ENTRA_APP: &str = "entra-app";
pub(super) const ENTRA_MACHINE: &str = "entra-machine";
pub(super) const ENTRA_TOKEN: &str = "entra-token";
/// One the forms have no fields for, saved by an import or another SSMW: kept as it is.
pub(super) const OTHER: &str = "other";

/// What a new login starts with: where SSMW runs on the user's own Windows, their account, as in SSMS.
pub(super) const fn usual(offers: Offers) -> &'static str {
	match offers.own_user {
		Some(OwnUser::Windows) => OWN_USER,
		_ => SQL,
	}
}

/// The entry for an account, its name and its directory.
pub(super) fn method_of(auth: &AuthMethod, offers: Offers) -> (&'static str, String, String) {
	let (method, name, directory) = match auth {
		AuthMethod::SqlServer { user } => (SQL, user.clone(), None),
		AuthMethod::EntraAccessToken => (ENTRA_TOKEN, String::new(), None),
		AuthMethod::WindowsUser if offers.own_user.is_some() => (OWN_USER, String::new(), None),
		AuthMethod::EntraInteractive { user_hint, tenant } => {
			(ENTRA_USER, user_hint.clone().unwrap_or_default(), tenant.clone())
		}
		AuthMethod::EntraServicePrincipal { client_id, tenant } => (ENTRA_APP, client_id.clone(), Some(tenant.clone())),
		AuthMethod::EntraManagedIdentity { client_id } if offers.managed_identity => {
			(ENTRA_MACHINE, client_id.clone().unwrap_or_default(), None)
		}
		other => (OTHER, other.display_user(), None),
	};
	(method, name, directory.unwrap_or_default())
}

pub(super) fn auth_of(method: &str, name: &str, directory: &str) -> AuthMethod {
	let name = name.trim().to_owned();
	let directory = directory.trim().to_owned();
	let given = |text: String| Some(text).filter(|t| !t.is_empty());
	match method {
		OWN_USER => AuthMethod::WindowsUser,
		ENTRA_TOKEN => AuthMethod::EntraAccessToken,
		ENTRA_USER => AuthMethod::EntraInteractive {
			user_hint: given(name),
			tenant: given(directory),
		},
		ENTRA_APP => AuthMethod::EntraServicePrincipal {
			client_id: name,
			tenant: directory,
		},
		ENTRA_MACHINE => AuthMethod::EntraManagedIdentity { client_id: given(name) },
		_ => AuthMethod::SqlServer { user: name },
	}
}

/// Whether the name can be typed.
pub(super) fn has_name(method: &str) -> bool {
	matches!(method, SQL | ENTRA_USER | ENTRA_APP | ENTRA_MACHINE)
}

/// What the name is.
pub(super) fn name_label(method: &str) -> &'static str {
	match method {
		ENTRA_USER => t!("Account"),
		ENTRA_APP | ENTRA_MACHINE => t!("Client ID"),
		_ => t!("Login"),
	}
}

pub(super) fn name_hint(method: &str) -> &'static str {
	match method {
		OWN_USER => t!("No name needed"),
		ENTRA_USER => t!("name@company.com, or empty to choose"),
		ENTRA_APP => t!("The application's GUID"),
		ENTRA_MACHINE => t!("Empty: the computer's own"),
		_ => t!("Login name"),
	}
}

/// What is missing before this login can be saved.
pub(super) fn missing(method: &str, name: &str, directory: &str) -> Option<&'static str> {
	match method {
		SQL if name.trim().is_empty() => Some(t!("every login needs a user name")),
		ENTRA_APP if name.trim().is_empty() => Some(t!("a service principal needs its client ID")),
		ENTRA_APP if directory.trim().is_empty() => Some(t!("a service principal needs its directory (tenant)")),
		_ => None,
	}
}

/// Whether a directory (tenant) is asked for.
pub(super) fn has_directory(method: &str) -> bool {
	matches!(method, ENTRA_USER | ENTRA_APP)
}

pub(super) fn directory_hint(method: &str) -> &'static str {
	if method == ENTRA_USER {
		t!("Empty: the account's own")
	} else {
		t!("company.com or its ID")
	}
}

/// Whether a password, a secret or a token is typed.
pub(super) fn has_secret(method: &str) -> bool {
	matches!(method, SQL | ENTRA_APP | ENTRA_TOKEN)
}

pub(super) fn secret_label(method: &str) -> &'static str {
	match method {
		ENTRA_TOKEN => t!("Token"),
		ENTRA_APP => t!("Client secret"),
		_ => t!("Password"),
	}
}

/// Whether something can be remembered, and what that is called.
pub(super) fn remember_label(method: &str) -> Option<&'static str> {
	match method {
		SQL => Some(t!("Remember the password")),
		ENTRA_APP => Some(t!("Remember the secret")),
		ENTRA_USER => Some(t!("Stay signed in")),
		_ => None,
	}
}

/// The entries of the list.
pub(super) fn options(offers: Offers) -> impl IntoView {
	view! {
		<option value=SQL>{t!("SQL Server login")}</option>
		{offers
			.own_user
			.map(|own| {
				view! {
					<option value=OWN_USER>
						{match own {
							OwnUser::Windows => t!("Windows account"),
							OwnUser::Kerberos => t!("Windows account (Kerberos ticket)"),
							OwnUser::Service => t!("SSMW's own Windows account"),
						}}
					</option>
				}
			})}
		<option value=ENTRA_USER>{t!("Microsoft Entra, with MFA")}</option>
		<option value=ENTRA_APP>{t!("Microsoft Entra service principal")}</option>
		{offers
			.managed_identity
			.then(|| view! { <option value=ENTRA_MACHINE>{t!("Microsoft Entra managed identity")}</option> })}
		<option value=ENTRA_TOKEN>{t!("Microsoft Entra access token")}</option>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn own(user: OwnUser) -> Offers {
		Offers {
			own_user: Some(user),
			managed_identity: false,
		}
	}

	#[test]
	fn the_own_account_only_where_it_works() {
		let nobody = Offers::default();
		let saved = AuthMethod::WindowsUser;
		assert_eq!(method_of(&saved, own(OwnUser::Windows)).0, OWN_USER);
		assert_eq!(method_of(&saved, nobody).0, OTHER);
		assert_eq!(auth_of(OWN_USER, "ignored", ""), saved);
		assert_eq!(auth_of(SQL, " sa ", ""), AuthMethod::SqlServer { user: "sa".into() });
		assert_eq!((usual(own(OwnUser::Windows)), usual(nobody)), (OWN_USER, SQL));
		assert_eq!(usual(own(OwnUser::Kerberos)), SQL);
	}

	#[test]
	fn what_is_saved_comes_back() {
		let offers = Offers {
			own_user: None,
			managed_identity: true,
		};
		let all = [
			AuthMethod::EntraInteractive {
				user_hint: Some("a@b.c".into()),
				tenant: None,
			},
			AuthMethod::EntraServicePrincipal {
				client_id: "id".into(),
				tenant: "b.c".into(),
			},
			AuthMethod::EntraManagedIdentity { client_id: None },
			AuthMethod::EntraAccessToken,
		];
		for auth in all {
			let (method, name, directory) = method_of(&auth, offers);
			assert_eq!(auth_of(method, &name, &directory), auth);
		}
		let machine = AuthMethod::EntraManagedIdentity { client_id: None };
		assert_eq!(method_of(&machine, Offers::default()).0, OTHER);
		assert!(missing(ENTRA_APP, "id", " ").is_some());
		assert!(missing(ENTRA_USER, "", "").is_none());
	}
}
