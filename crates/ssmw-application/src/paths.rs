//! Checks on paths the user asks SQL Server to open.

use crate::Result;

/// A path SQL Server will open on the user's behalf. Network paths (`\\host\share`) are refused: the SQL Server
/// service account would authenticate to that host (and paths there aren't the server's own). URLs must be `https://`
/// or `s3://` without credentials or query strings (a SAS token belongs in a server credential, not the URL).
pub(crate) fn check_path(path: &str, url: bool) -> Result<()> {
	let invalid = |why: &str| Err(crate::Error::Invalid(why.to_owned()));
	if path.trim().is_empty() || path.chars().count() > 4000 || path.chars().any(char::is_control) {
		return invalid("not a valid path");
	}
	if url {
		let lower = path.to_ascii_lowercase();
		let Some(rest) = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("s3://")) else {
			return invalid("backup URLs start with https:// or s3://");
		};
		let authority = rest.split('/').next().unwrap_or_default();
		if authority.contains('@') || path.contains('?') {
			return invalid("put credentials in a server credential, not in the URL");
		}
	} else {
		// SQL Server uses the path as given: no surrounding spaces that a later trim could turn into `\\host`.
		if path.trim() != path {
			return invalid("no spaces at the start or end of a path");
		}
		// `\\host\share`, `//host`, mixed `\/host`, and the NT `\??\UNC\host` form all reach the network.
		let mut start = path.chars().take(2);
		let unc =
			start.next().is_some_and(|c| c == '\\' || c == '/') && start.next().is_some_and(|c| c == '\\' || c == '/');
		if unc || path.starts_with("\\??\\") {
			return invalid("network paths aren't allowed here; use a path on the SQL Server machine");
		}
	}
	Ok(())
}

/// A folder for the server file browser: a valid path that is absolute on the server's own disks (`C:\\…` or `/…`),
/// without `..`. Allowing only these forms also keeps out look-alike backslashes (`＼＼host`) that an old extended
/// procedure might map to a network path.
pub(crate) fn check_folder(path: &str) -> Result<()> {
	check_path(path, false)?;
	let bytes = path.as_bytes();
	let drive =
		bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/');
	let absolute = drive || path.starts_with('/');
	if !absolute || path.split(['/', '\\']).any(|part| part == "..") {
		return Err(crate::Error::Invalid(
			"give the full path of a folder on the SQL Server machine (C:\\… or /…), without ..".into(),
		));
	}
	Ok(())
}

pub(crate) fn check_media(files: &[String], url: bool) -> Result<()> {
	if files.is_empty() || files.len() > 64 {
		return Err(crate::Error::Invalid("give 1 to 64 backup files".into()));
	}
	files.iter().try_for_each(|f| check_path(f, url))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn folders_are_absolute_and_local() {
		for good in ["/var/opt/mssql/backup", "/", "D:\\Backup", "d:/x", "C:\\"] {
			assert!(check_folder(good).is_ok(), "{good}");
		}
		for bad in [
			"backup",
			"C:backup",
			"\\\\host\\share",
			"\u{ff3c}\u{ff3c}host\u{ff3c}share",
			"\u{2216}\u{2216}host",
			"/var/../etc",
			"D:\\Backup\\..\\x",
			"\\??\\C:\\x",
			"",
		] {
			assert!(check_folder(bad).is_err(), "{bad}");
		}
	}

	#[test]
	fn server_paths_are_checked() {
		assert!(check_path("/var/opt/mssql/backup/a.bak", false).is_ok());
		assert!(check_path("D:\\Backup\\a.bak", false).is_ok());
		for bad in [
			"",
			"  ",
			"\\\\attacker\\share\\x.bak",
			"//host/share/x",
			"a\u{0}b",
			" \\\\h\\s\\x.cer",
			"\u{a0}\\\\h\\s\\x.cer",
			"\\/h/s/x.cer",
			"/\\h\\s\\x.cer",
			"\\??\\UNC\\h\\s\\x.cer",
			"/b/x.bak ",
		] {
			assert!(check_path(bad, false).is_err(), "{bad:?}");
		}
		assert!(check_path("https://acct.blob.core.windows.net/c/a.bak", true).is_ok());
		assert!(check_path("s3://bucket.s3.example.com/a.bak", true).is_ok());
		for bad in [
			"http://x/a.bak",
			"https://u:p@x/a.bak",
			"https://x/a.bak?sv=1&sig=2",
			"file:///etc/passwd",
		] {
			assert!(check_path(bad, true).is_err(), "{bad}");
		}
		assert!(check_media(&[], false).is_err());
	}
}
