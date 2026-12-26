//! Backup shares: folders both SQL Server and SSMW can reach (`SSMW_BACKUP_SHARES`), so backup files can be
//! downloaded to and uploaded from the browser. Only plain backup file names directly in a share are allowed; the
//! transport opens them relative to the share folder without following symbolic links.

use std::path::PathBuf;

use ssmw_domain::identity::User;

use crate::{Error, Result};

/// One share: the folder as SQL Server sees it, and the same folder on SSMW's machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
	pub server_path: String,
	pub local: PathBuf,
}

/// File types that may be moved through a share (not `.log`: a share pointed at a log folder would expose it).
pub const EXTENSIONS: [&str; 4] = ["bak", "trn", "dif", "bacpac"];

/// Names Windows maps to devices whatever the extension (`NUL.bak` is the null device).
const RESERVED: [&str; 22] = [
	"con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
	"lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Parses `SSMW_BACKUP_SHARES`: `server_path=local_path` pairs separated by `;` (paths may contain commas).
pub fn parse_shares(spec: &str) -> Result<Vec<Share>> {
	spec
		.split(';')
		.map(str::trim)
		.filter(|p| !p.is_empty())
		.map(|pair| {
			let (server, local) = pair
				.split_once('=')
				.ok_or_else(|| Error::Invalid(format!("backup share `{pair}` must be server_path=local_path")))?;
			let (server, local) = (server.trim(), local.trim());
			if server.is_empty() || local.is_empty() {
				return Err(Error::Invalid(format!("backup share `{pair}` has an empty side")));
			}
			Ok(Share {
				server_path: server.trim_end_matches(['/', '\\']).to_owned(),
				local: PathBuf::from(local),
			})
		})
		.collect()
}

/// A backup file name allowed in a share: one plain name, a backup extension, nothing that walks out.
pub fn check_file_name(name: &str) -> Result<()> {
	let bad = |why: &str| Err(Error::Invalid(format!("file name not allowed: {why}")));
	if name.is_empty() || name.len() > 200 {
		return bad("1 to 200 characters");
	}
	if name.starts_with('.') || name.contains(['/', '\\', ':', '\0']) || name.chars().any(char::is_control) {
		return bad("no folders, drive letters or hidden files");
	}
	// ASCII only: the name goes into Content-Disposition as is, and Unicode normalisation differs between systems.
	if !name
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ' | '(' | ')'))
	{
		return bad("letters, digits, spaces and . _ - ( ) only");
	}
	let base = name
		.split('.')
		.next()
		.unwrap_or_default()
		.trim_end()
		.to_ascii_lowercase();
	if RESERVED.contains(&base.as_str()) {
		return bad("that name is reserved on Windows");
	}
	let ext = name
		.rsplit_once('.')
		.map(|(_, e)| e.to_ascii_lowercase())
		.unwrap_or_default();
	if !EXTENSIONS.contains(&ext.as_str()) {
		return bad("use a backup extension (.bak, .trn, .dif, .bacpac)");
	}
	Ok(())
}

/// A file in a share, located on both sides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareFile {
	/// Path SQL Server uses (for `RESTORE … FROM DISK`).
	pub server_path: String,
	/// The share folder on SSMW's machine (canonical); the transport opens `name` relative to it.
	pub folder: PathBuf,
	pub name: String,
}

/// Resolves files in the configured shares.
#[derive(Debug, Clone, Default)]
pub struct Shares {
	shares: Vec<Share>,
}

impl Shares {
	pub const fn new(shares: Vec<Share>) -> Self {
		Self { shares }
	}

	/// The shares with each local folder resolved once (symbolic links followed now, never per request); fails if a
	/// folder is missing or not a directory.
	pub fn checked(shares: Vec<Share>) -> Result<Self> {
		let shares = shares
			.into_iter()
			.map(|share| {
				let local = share.local.canonicalize().map_err(|e| {
					Error::Invalid(format!(
						"backup share folder {} isn't reachable: {e}",
						share.local.display()
					))
				})?;
				if !local.is_dir() {
					return Err(Error::Invalid(format!(
						"backup share {} isn't a folder",
						local.display()
					)));
				}
				Ok(Share { local, ..share })
			})
			.collect::<Result<Vec<_>>>()?;
		Ok(Self { shares })
	}

	/// The shares' folders on SSMW's machine.
	pub fn local_folders(&self) -> Vec<PathBuf> {
		self.shares.iter().map(|s| s.local.clone()).collect()
	}

	/// The shares' folders as SQL Server sees them.
	pub fn server_folders(&self) -> Vec<String> {
		self.shares.iter().map(|s| s.server_path.clone()).collect()
	}

	fn allowed(user: &User) -> Result<()> {
		if user.role.can_write() {
			Ok(())
		} else {
			Err(Error::Forbidden)
		}
	}

	fn in_share(share: &Share, name: &str) -> Result<ShareFile> {
		check_file_name(name)?;
		let sep = if share.server_path.contains('\\') && !share.server_path.starts_with('/') {
			'\\'
		} else {
			'/'
		};
		Ok(ShareFile {
			server_path: format!("{}{sep}{name}", share.server_path),
			folder: share.local.clone(),
			name: name.to_owned(),
		})
	}

	/// The share file behind a server path (`/var/opt/mssql/backup/x.bak`), for downloads.
	pub fn existing(&self, user: &User, server_path: &str) -> Result<ShareFile> {
		Self::allowed(user)?;
		let (folder, name) = server_path
			.rsplit_once(['/', '\\'])
			.ok_or_else(|| Error::Invalid("not a file in a backup share".into()))?;
		let share = self
			.shares
			.iter()
			.find(|s| s.server_path.eq_ignore_ascii_case(folder.trim_end_matches(['/', '\\'])))
			.ok_or_else(|| Error::Invalid("that file isn't in a backup share".into()))?;
		Self::in_share(share, name)
	}

	/// Where an uploaded file goes: `name` in the share whose server folder is `server_folder`.
	pub fn upload_target(&self, user: &User, server_folder: &str, name: &str) -> Result<ShareFile> {
		Self::allowed(user)?;
		let share = self
			.shares
			.iter()
			.find(|s| {
				s.server_path
					.eq_ignore_ascii_case(server_folder.trim_end_matches(['/', '\\']))
			})
			.ok_or_else(|| Error::Invalid("no such backup share".into()))?;
		Self::in_share(share, name)
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::identity::{Role, Username};
	use ssmw_domain::{Id, UserId};

	use super::*;

	fn user(role: Role) -> User {
		User {
			id: UserId(Id::from_u128(1)),
			username: Username::new("u").expect("u"),
			display_name: "U".into(),
			role,
			disabled: false,
		}
	}

	#[test]
	fn parses_the_setting() {
		let shares = parse_shares("/var/opt/mssql/backup=/backups; D:\\Backup, old\\=/mnt/d ;").expect("parse");
		assert_eq!(
			shares[0],
			Share {
				server_path: "/var/opt/mssql/backup".into(),
				local: "/backups".into()
			}
		);
		assert_eq!(shares[1].server_path, "D:\\Backup, old");
		assert!(parse_shares("/only-one-side").is_err());
		assert_eq!(parse_shares("").expect("empty"), []);
	}

	#[test]
	fn file_names_are_strict() {
		assert!(check_file_name("Shop_FULL_20261107.bak").is_ok());
		assert!(check_file_name("log (1).TRN").is_ok());
		for bad in [
			"",
			"../x.bak",
			"a/b.bak",
			"a\\b.bak",
			".hidden.bak",
			"C:x.bak",
			"x.exe",
			"x",
			"x.bak\0",
			"x;rm.bak",
			"x.log",
			"NUL.bak",
			"com1 .trn",
			"r\u{e9}sum\u{e9}.bak",
		] {
			assert!(check_file_name(bad).is_err(), "{bad:?}");
		}
	}

	#[test]
	fn resolves_only_inside_shares_and_only_for_operators() {
		let dir = std::env::temp_dir().join(format!("ssmw-share-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("dir");
		let shares = Shares::new(vec![Share {
			server_path: "/var/opt/mssql/backup".into(),
			local: dir.clone(),
		}]);
		let op = user(Role::Operator);
		let f = shares.existing(&op, "/var/opt/mssql/backup/a.bak").expect("in share");
		assert_eq!((f.folder.as_path(), f.name.as_str()), (dir.as_path(), "a.bak"));
		assert!(shares.existing(&op, "/var/opt/mssql/backup/../../etc/passwd").is_err());
		assert!(shares.existing(&op, "/var/opt/mssql/data/a.bak").is_err());
		assert!(matches!(
			shares.existing(&user(Role::Reader), "/var/opt/mssql/backup/a.bak"),
			Err(Error::Forbidden)
		));
		let up = shares
			.upload_target(&op, "/var/opt/mssql/backup/", "new.bak")
			.expect("upload");
		assert_eq!(up.server_path, "/var/opt/mssql/backup/new.bak");
		assert!(shares.upload_target(&op, "/elsewhere", "new.bak").is_err());
		assert!(
			Shares::checked(vec![Share {
				server_path: "/x".into(),
				local: dir.join("missing")
			}])
			.is_err()
		);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
