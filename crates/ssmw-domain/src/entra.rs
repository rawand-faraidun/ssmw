//! Signing in to SQL Server with Microsoft Entra ID.

use serde::{Deserialize, Serialize};

use crate::ServerAddress;

/// What a call answers when nobody is signed in to Microsoft Entra for a login yet, or not any more. The page then
/// asks for the sign-in and calls again.
pub const SIGN_IN_NEEDED: &str = "Microsoft Entra needs you to sign in";

/// The Azure a server is in: each has its own sign-in service.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Cloud {
	/// Azure, and every SQL Server outside of it.
	#[default]
	Public,
	UsGovernment,
	China,
}

impl Cloud {
	pub fn of(address: &ServerAddress) -> Self {
		let host = address.host().trim_end_matches('.').to_ascii_lowercase();
		if host.ends_with(".usgovcloudapi.net") {
			Self::UsGovernment
		} else if host.ends_with(".chinacloudapi.cn") {
			Self::China
		} else {
			Self::Public
		}
	}

	/// Where its accounts sign in.
	pub const fn authority(self) -> &'static str {
		match self {
			Self::Public => "https://login.microsoftonline.com",
			Self::UsGovernment => "https://login.microsoftonline.us",
			Self::China => "https://login.partner.microsoftonline.cn",
		}
	}

	/// What a token has to be for, so that SQL Server takes it.
	pub const fn resource(self) -> &'static str {
		match self {
			Self::Public => "https://database.windows.net/",
			Self::UsGovernment => "https://database.usgovcloudapi.net/",
			Self::China => "https://database.chinacloudapi.cn/",
		}
	}
}

/// The directory of any work or school account.
pub const ANY_DIRECTORY: &str = "organizations";

/// Whether this names a directory (tenant): its id or one of its domains. It becomes part of an address, so nothing
/// else goes through.
pub fn is_directory(text: &str) -> bool {
	!text.is_empty()
		&& text.len() <= 253
		&& !text.starts_with('.')
		&& !text.contains("..")
		&& text
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
}

/// Whether this can be the id of an application or a managed identity (a GUID).
pub fn is_client_id(text: &str) -> bool {
	text.len() == 36
		&& text.bytes().enumerate().all(|(at, b)| {
			if matches!(at, 8 | 13 | 18 | 23) {
				b == b'-'
			} else {
				b.is_ascii_hexdigit()
			}
		})
}

/// What the user has to do to sign in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Prompt {
	/// Open this page in the browser of this computer; it comes back to SSMW by itself.
	Browser { url: String },
	/// Open this page anywhere and type the code.
	Code { code: String, url: String, minutes: u32 },
}

impl Prompt {
	pub fn url(&self) -> &str {
		match self {
			Self::Browser { url } | Self::Code { url, .. } => url,
		}
	}
}

/// The directory to ask: the one given, else any.
pub fn directory(given: Option<&str>) -> String {
	given
		.map(str::trim)
		.filter(|d| !d.is_empty())
		.unwrap_or(ANY_DIRECTORY)
		.to_owned()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn each_azure_has_its_own_service() {
		let cloud = |address: &str| Cloud::of(&ServerAddress::parse(address).expect(address));
		assert_eq!(cloud("shop.database.windows.net"), Cloud::Public);
		assert_eq!(cloud("sql01.corp.example"), Cloud::Public);
		assert_eq!(cloud("shop.database.usgovcloudapi.net,1433"), Cloud::UsGovernment);
		assert_eq!(cloud("Shop.Database.ChinaCloudApi.cn"), Cloud::China);
		// Only as the end of the name.
		assert_eq!(cloud("usgovcloudapi.net.example.com"), Cloud::Public);
	}

	#[test]
	fn a_directory_stays_one_part_of_the_address() {
		for good in ["contoso.com", "72f988bf-86f1-41af-91ab-2d7cd011db47", "organizations"] {
			assert!(is_directory(good), "{good}");
		}
		for bad in ["", "a/b", "a?b", "..", "a..b", ".", "a b", "a%2fb", "a@b", "a#b"] {
			assert!(!is_directory(bad), "{bad}");
		}
		assert_eq!(directory(Some("  ")), ANY_DIRECTORY);
		assert_eq!(directory(Some(" contoso.com ")), "contoso.com");
	}

	#[test]
	fn ids_are_guids() {
		assert!(is_client_id("04b07795-8ddb-461a-bbee-02f9e1bf7b46"));
		for bad in [
			"",
			"04b07795",
			"04b07795-8ddb-461a-bbee-02f9e1bf7b4g",
			"04b077958-ddb-461a-bbee-02f9e1bf7b46",
		] {
			assert!(!is_client_id(bad), "{bad}");
		}
	}
}
