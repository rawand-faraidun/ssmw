//! `BACKUP DATABASE / LOG` from a [`BackupPlan`], plus the optional `RESTORE VERIFYONLY` of the set just written.

use std::fmt::Write as _;

use ssmw_domain::backup::{
	BackupPlan, BackupScope, BackupType, Compression, Destination, EncryptionAlgorithm, Encryptor, Expiry, MediaWrite,
};
use ssmw_tsql::{QuoteError, quote_ident, quote_string};

/// Why a plan can't be scripted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupError {
	#[error("{}", .0.join(" "))]
	Invalid(Vec<String>),
	#[error(transparent)]
	Name(#[from] QuoteError),
}

fn targets(destination: &Destination) -> String {
	let (kind, list) = match destination {
		Destination::Disk(t) => ("DISK", t),
		Destination::Url(t) => ("URL", t),
	};
	list
		.iter()
		.map(|t| format!("{kind} = {}", quote_string(t)))
		.collect::<Vec<_>>()
		.join(",\n\t")
}

/// The script (batches separated by `GO`).
pub fn backup_script(plan: &BackupPlan) -> Result<String, BackupError> {
	let problems = plan.problems();
	if !problems.is_empty() {
		return Err(BackupError::Invalid(problems));
	}
	let options = options(plan)?;
	// A tail-log backup needs the database to itself: the window's own session must not be in it.
	let mut out = if plan.tail_log {
		String::from("USE [master];\nGO\n")
	} else {
		String::new()
	};
	let _ = write!(
		out,
		"{} {}{}\nTO {}\nWITH {};\nGO\n",
		statement(plan),
		quote_ident(&plan.database)?,
		scope(plan),
		targets(&plan.destination),
		options.join(",\n\t")
	);
	if plan.verify {
		verify(&mut out, plan);
	}
	Ok(out)
}

/// `BACKUP DATABASE` or `BACKUP LOG`.
pub(crate) const fn statement(plan: &BackupPlan) -> &'static str {
	if matches!(plan.kind, BackupType::Log) {
		"BACKUP LOG"
	} else {
		"BACKUP DATABASE"
	}
}

/// What follows the database name: nothing for the whole database, else the files and filegroups (` FILE = N'a',
/// FILEGROUP = N'b'`, ` READ_WRITE_FILEGROUPS, FILEGROUP = N'c'`).
pub(crate) fn scope(plan: &BackupPlan) -> String {
	let names = |kind: &str, list: &[String]| {
		list
			.iter()
			.map(|n| format!("{kind} = {}", quote_string(n)))
			.collect::<Vec<_>>()
	};
	let parts = match &plan.scope {
		BackupScope::Database => return String::new(),
		BackupScope::Files { files, filegroups } => {
			let mut parts = names("FILE", files);
			parts.extend(names("FILEGROUP", filegroups));
			parts
		}
		BackupScope::Partial { read_only_filegroups } => {
			let mut parts = vec!["READ_WRITE_FILEGROUPS".to_owned()];
			parts.extend(names("FILEGROUP", read_only_filegroups));
			parts
		}
	};
	format!(" {}", parts.join(", "))
}

/// The `WITH` options of a plan, in SSMS's order.
pub(crate) fn options(plan: &BackupPlan) -> Result<Vec<String>, BackupError> {
	let mut options: Vec<String> = Vec::new();
	if plan.kind == BackupType::Differential {
		options.push("DIFFERENTIAL".into());
	}
	if plan.copy_only {
		options.push("COPY_ONLY".into());
	}
	match &plan.media {
		MediaWrite::Append => options.extend(["NOFORMAT".into(), "NOINIT".into()]),
		// An existing blob can only be replaced WITH FORMAT.
		MediaWrite::Overwrite if matches!(plan.destination, Destination::Url(_)) => {
			options.extend(["FORMAT".into(), "INIT".into()]);
		}
		MediaWrite::Overwrite => options.extend(["NOFORMAT".into(), "INIT".into()]),
		MediaWrite::NewMediaSet { name, description } => {
			options.extend(["FORMAT".into(), "INIT".into()]);
			options.push(format!("MEDIANAME = {}", quote_string(name)));
			if !description.is_empty() {
				options.push(format!("MEDIADESCRIPTION = {}", quote_string(description)));
			}
		}
	}
	if !plan.name.is_empty() {
		options.push(format!("NAME = {}", quote_string(&plan.name)));
	}
	if !plan.description.is_empty() {
		options.push(format!("DESCRIPTION = {}", quote_string(&plan.description)));
	}
	match &plan.expiry {
		Some(Expiry::RetainDays(d)) => options.push(format!("RETAINDAYS = {d}")),
		// `yyyymmdd`: the only form SQL Server reads the same under every SET LANGUAGE / DATEFORMAT.
		Some(Expiry::ExpireDate(d)) => options.push(format!("EXPIREDATE = {}", quote_string(&d.replace('-', "")))),
		None => {}
	}
	match plan.compression {
		Compression::On => options.push("COMPRESSION".into()),
		Compression::Off => options.push("NO_COMPRESSION".into()),
		Compression::ServerDefault => {}
	}
	if let Some(e) = &plan.encryption {
		let algorithm = match e.algorithm {
			EncryptionAlgorithm::Aes128 => "AES_128",
			EncryptionAlgorithm::Aes192 => "AES_192",
			EncryptionAlgorithm::Aes256 => "AES_256",
			EncryptionAlgorithm::TripleDes3Key => "TRIPLE_DES_3KEY",
		};
		let by = match &e.encryptor {
			Encryptor::ServerCertificate(c) => format!("SERVER CERTIFICATE = {}", quote_ident(c)?),
			Encryptor::ServerAsymmetricKey(k) => format!("SERVER ASYMMETRIC KEY = {}", quote_ident(k)?),
		};
		options.push(format!("ENCRYPTION (ALGORITHM = {algorithm}, {by})"));
	}
	// Unchecked means the server default (`backup checksum default`), as in SSMS: never an explicit NO_CHECKSUM.
	if plan.checksum {
		options.push("CHECKSUM".into());
	}
	if plan.continue_after_error {
		options.push("CONTINUE_AFTER_ERROR".into());
	}
	if plan.no_truncate {
		options.push("NO_TRUNCATE".into());
	}
	if plan.tail_log {
		options.push("NORECOVERY".into());
	}
	for (name, value) in [
		("BLOCKSIZE", plan.block_size),
		("BUFFERCOUNT", plan.buffer_count),
		("MAXTRANSFERSIZE", plan.max_transfer_size),
	] {
		if let Some(v) = value {
			options.push(format!("{name} = {v}"));
		}
	}
	if let Some(n) = plan.stats {
		options.push(format!("STATS = {n}"));
	}
	Ok(options)
}

/// `RESTORE VERIFYONLY` of the set just written: `FILE = 1` on fresh media, otherwise the newest set of this
/// database on the first target (stops with an error when `msdb` has no record of it).
fn verify(out: &mut String, plan: &BackupPlan) {
	let checksum = if plan.checksum { ", CHECKSUM" } else { "" };
	let fresh = matches!(plan.media, MediaWrite::Overwrite | MediaWrite::NewMediaSet { .. });
	if fresh {
		let _ = write!(
			out,
			"RESTORE VERIFYONLY FROM {}\nWITH FILE = 1{checksum};\nGO\n",
			targets(&plan.destination)
		);
		return;
	}
	let first = plan.destination.targets().first().cloned().unwrap_or_default();
	let _ = write!(
		out,
		"DECLARE @position int = (\n\tSELECT TOP (1) s.position\n\tFROM msdb.dbo.backupset AS s\n\tJOIN msdb.dbo.backupmediafamily AS f\n\t\tON f.media_set_id = s.media_set_id AND f.family_sequence_number = 1 AND f.mirror = 0\n\tWHERE s.database_name = {db} AND f.physical_device_name = {first}\n\tORDER BY s.backup_set_id DESC\n);\nIF @position IS NULL\n\tRAISERROR(N'Verify failed: backup information for database ''%s'' not found.', 16, 1, {db});\nELSE\n\tRESTORE VERIFYONLY FROM {}\n\tWITH FILE = @position{checksum};\nGO\n",
		targets(&plan.destination),
		db = quote_string(&plan.database),
		first = quote_string(&first),
	);
}

#[cfg(test)]
mod tests {
	use ssmw_domain::backup::Encryption;

	use super::*;

	#[test]
	fn full_backup_with_defaults() {
		let plan = BackupPlan::full("Shop", "/var/opt/mssql/backup/Shop.bak");
		assert_eq!(
			backup_script(&plan).expect("script"),
			"BACKUP DATABASE [Shop]\nTO DISK = N'/var/opt/mssql/backup/Shop.bak'\nWITH NOFORMAT,\n\tNOINIT,\n\tNAME = N'Shop-Full Database Backup',\n\tSTATS = 10;\nGO\n"
		);
	}

	#[test]
	fn every_option_together() {
		let plan = BackupPlan {
			kind: BackupType::Full,
			copy_only: true,
			destination: Destination::Disk(vec!["D:\\b\\a.bak".into(), "E:\\b\\b.bak".into()]),
			media: MediaWrite::NewMediaSet {
				name: "Weekly".into(),
				description: "it's new".into(),
			},
			description: "nightly".into(),
			expiry: Some(Expiry::RetainDays(14)),
			checksum: true,
			continue_after_error: true,
			verify: true,
			compression: Compression::On,
			encryption: Some(Encryption {
				algorithm: EncryptionAlgorithm::Aes256,
				encryptor: Encryptor::ServerCertificate("Backup Cert".into()),
			}),
			block_size: Some(65_536),
			buffer_count: Some(50),
			max_transfer_size: Some(4_194_304),
			..BackupPlan::full("We]ird", "x")
		};
		let script = backup_script(&plan).expect("script");
		insta::assert_snapshot!("backup_every_option", script);
		assert!(script.starts_with("BACKUP DATABASE [We]]ird]\nTO DISK = N'D:\\b\\a.bak',\n\tDISK = N'E:\\b\\b.bak'\nWITH COPY_ONLY,\n\tFORMAT,\n\tINIT,\n\tMEDIANAME = N'Weekly',\n\tMEDIADESCRIPTION = N'it''s new',"), "{script}");
		for part in [
			"DESCRIPTION = N'nightly'",
			"RETAINDAYS = 14",
			"COMPRESSION",
			"ENCRYPTION (ALGORITHM = AES_256, SERVER CERTIFICATE = [Backup Cert])",
			"CHECKSUM,\n\tCONTINUE_AFTER_ERROR",
			"BLOCKSIZE = 65536,\n\tBUFFERCOUNT = 50,\n\tMAXTRANSFERSIZE = 4194304,\n\tSTATS = 10;",
			"RESTORE VERIFYONLY FROM DISK = N'D:\\b\\a.bak',\n\tDISK = N'E:\\b\\b.bak'\nWITH FILE = 1, CHECKSUM;",
		] {
			assert!(script.contains(part), "{part}\n---\n{script}");
		}
	}

	#[test]
	fn log_and_differential() {
		let tail = BackupPlan {
			kind: BackupType::Log,
			tail_log: true,
			no_truncate: true,
			destination: Destination::Url(vec!["https://acct.blob.core.windows.net/c/Shop.trn".into()]),
			..BackupPlan::full("Shop", "x")
		};
		let script = backup_script(&tail).expect("script");
		insta::assert_snapshot!("backup_tail_log_to_url", script);
		assert!(
			script
				.starts_with("USE [master];\nGO\nBACKUP LOG [Shop]\nTO URL = N'https://acct.blob.core.windows.net/c/Shop.trn'")
		);
		assert!(script.contains("NO_TRUNCATE,\n\tNORECOVERY"));
		let diff = BackupPlan {
			kind: BackupType::Differential,
			..BackupPlan::full("Shop", "/b/d.bak")
		};
		assert!(backup_script(&diff).expect("script").contains("WITH DIFFERENTIAL,"));
		let bad = BackupPlan {
			destination: Destination::Disk(vec![]),
			..BackupPlan::full("Shop", "x")
		};
		assert!(matches!(backup_script(&bad), Err(BackupError::Invalid(_))));
	}

	#[test]
	fn files_filegroups_and_partial() {
		let files = BackupPlan {
			kind: BackupType::Differential,
			scope: BackupScope::Files {
				files: vec!["Shop_2".into()],
				filegroups: vec!["Arch'ive".into()],
			},
			..BackupPlan::full("Shop", "/b/f.bak")
		};
		assert!(backup_script(&files).expect("script").starts_with(
			"BACKUP DATABASE [Shop] FILE = N'Shop_2', FILEGROUP = N'Arch''ive'\nTO DISK = N'/b/f.bak'\nWITH DIFFERENTIAL,"
		));
		let partial = BackupPlan {
			scope: BackupScope::Partial {
				read_only_filegroups: vec!["Old".into()],
			},
			..BackupPlan::full("Shop", "/b/p.bak")
		};
		assert!(
			backup_script(&partial)
				.expect("script")
				.starts_with("BACKUP DATABASE [Shop] READ_WRITE_FILEGROUPS, FILEGROUP = N'Old'\nTO DISK")
		);
	}

	#[test]
	fn appended_sets_are_verified_by_their_file_and_position() {
		let plan = BackupPlan {
			verify: true,
			expiry: Some(Expiry::ExpireDate("2026-12-31".into())),
			..BackupPlan::full("Shop", "/b/Shop.bak")
		};
		let script = backup_script(&plan).expect("script");
		for part in [
			"EXPIREDATE = N'20261231'",
			"WHERE s.database_name = N'Shop' AND f.physical_device_name = N'/b/Shop.bak'",
			"IF @position IS NULL\n\tRAISERROR(",
			"ELSE\n\tRESTORE VERIFYONLY FROM DISK = N'/b/Shop.bak'\n\tWITH FILE = @position;",
		] {
			assert!(script.contains(part), "{part}\n---\n{script}");
		}
		let url = BackupPlan {
			media: MediaWrite::Overwrite,
			destination: Destination::Url(vec!["https://a.blob.core.windows.net/c/Shop.bak".into()]),
			..BackupPlan::full("Shop", "x")
		};
		assert!(backup_script(&url).expect("script").contains("WITH FORMAT,\n\tINIT,"));
	}
}
