//! Backup intents: what the Back Up dialog asks for, checked before any T-SQL is generated.

use serde::{Deserialize, Serialize};

use crate::server::Engine;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupType {
	#[default]
	Full,
	Differential,
	/// Transaction log.
	Log,
}

/// Which part of the database a full or differential backup takes (SSMS: Backup component).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupScope {
	#[default]
	Database,
	/// Some files and filegroups, by logical name (`FILE = …, FILEGROUP = …`).
	Files {
		files: Vec<String>,
		filegroups: Vec<String>,
	},
	/// The primary and every read-write filegroup, plus the read-only filegroups named (`READ_WRITE_FILEGROUPS,
	/// FILEGROUP = …`): what the simple recovery model can back up a piece at a time.
	Partial { read_only_filegroups: Vec<String> },
}

/// Where the backup goes; several entries stripe the backup across them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Destination {
	/// Paths on the SQL Server host (`TO DISK`).
	Disk(Vec<String>),
	/// Azure Blob or S3-compatible URLs (`TO URL`); a matching credential must exist on the server.
	Url(Vec<String>),
}

impl Destination {
	pub fn targets(&self) -> &[String] {
		match self {
			Self::Disk(t) | Self::Url(t) => t,
		}
	}
}

/// Media set handling (SSMS: Media Options).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaWrite {
	/// Add to the existing media set (`NOINIT`).
	#[default]
	Append,
	/// Overwrite all backup sets (`INIT`).
	Overwrite,
	/// Format a new media set (`FORMAT, INIT, MEDIANAME, MEDIADESCRIPTION`).
	NewMediaSet { name: String, description: String },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Compression {
	#[default]
	ServerDefault,
	On,
	Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EncryptionAlgorithm {
	Aes128,
	Aes192,
	#[default]
	Aes256,
	TripleDes3Key,
}

/// What encrypts the backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Encryptor {
	ServerCertificate(String),
	ServerAsymmetricKey(String),
}

/// A certificate or (EKM) asymmetric key in master that can encrypt backups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEncryptor {
	pub name: String,
	pub asymmetric_key: bool,
	/// Certificates: `yyyy-mm-dd hh:mm:ss`.
	pub expires: Option<String>,
	/// How a certificate's private key is protected (encrypting only needs the public key).
	pub private_key: crate::credential::PrivateKey,
}

impl BackupEncryptor {
	pub fn encryptor(&self) -> Encryptor {
		if self.asymmetric_key {
			Encryptor::ServerAsymmetricKey(self.name.clone())
		} else {
			Encryptor::ServerCertificate(self.name.clone())
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Encryption {
	pub algorithm: EncryptionAlgorithm,
	pub encryptor: Encryptor,
}

/// When the backup set may be overwritten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expiry {
	RetainDays(u32),
	/// `yyyy-mm-dd`.
	ExpireDate(String),
}

/// A backup to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "one flag per BACKUP option, as in SSMS's dialog"
)]
pub struct BackupPlan {
	pub database: String,
	pub kind: BackupType,
	/// Full and differential backups only.
	pub scope: BackupScope,
	pub copy_only: bool,
	pub destination: Destination,
	pub media: MediaWrite,
	/// Backup set name and description.
	pub name: String,
	pub description: String,
	pub expiry: Option<Expiry>,
	pub checksum: bool,
	pub continue_after_error: bool,
	/// `RESTORE VERIFYONLY` afterwards.
	pub verify: bool,
	pub compression: Compression,
	pub encryption: Option<Encryption>,
	/// `STATS = n` (progress messages every n percent).
	pub stats: Option<u8>,
	/// Log backups: `NO_TRUNCATE` (damaged database).
	pub no_truncate: bool,
	/// Log backups: tail-log backup that leaves the database restoring (`NORECOVERY`).
	pub tail_log: bool,
	pub block_size: Option<u32>,
	pub buffer_count: Option<u32>,
	pub max_transfer_size: Option<u32>,
}

impl BackupPlan {
	/// A full backup of `database` to one disk file, with SSMS's defaults.
	pub fn full(database: &str, file: &str) -> Self {
		Self {
			database: database.to_owned(),
			kind: BackupType::Full,
			scope: BackupScope::Database,
			copy_only: false,
			destination: Destination::Disk(vec![file.to_owned()]),
			media: MediaWrite::Append,
			name: format!("{database}-Full Database Backup"),
			description: String::new(),
			expiry: None,
			checksum: false,
			continue_after_error: false,
			verify: false,
			compression: Compression::ServerDefault,
			encryption: None,
			stats: Some(10),
			no_truncate: false,
			tail_log: false,
			block_size: None,
			buffer_count: None,
			max_transfer_size: None,
		}
	}

	/// Problems SQL Server would reject (or that make no sense), in the dialog's words.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		if self.database.trim().is_empty() {
			out.push("Choose a database.".to_owned());
		}
		let targets = self.destination.targets();
		if targets.is_empty() || targets.iter().any(|t| t.trim().is_empty()) {
			out.push("Add at least one destination, and no empty ones.".to_owned());
		}
		if targets.len() > 64 {
			out.push("At most 64 backup files (stripes).".to_owned());
		}
		if self.kind != BackupType::Log && (self.no_truncate || self.tail_log) {
			out.push("NO_TRUNCATE and tail-log backups apply to transaction log backups only.".to_owned());
		}
		if self.kind == BackupType::Differential && self.copy_only {
			out.push("A differential backup can't be copy-only.".to_owned());
		}
		match &self.scope {
			BackupScope::Database => {}
			_ if self.kind == BackupType::Log => {
				out.push("A transaction log backup always takes the whole log.".to_owned());
			}
			BackupScope::Files { files, filegroups } => {
				if files.is_empty() && filegroups.is_empty() {
					out.push("Choose at least one file or filegroup.".to_owned());
				}
				if files.iter().chain(filegroups).any(|n| n.trim().is_empty()) {
					out.push("Files and filegroups need a name.".to_owned());
				}
			}
			BackupScope::Partial { read_only_filegroups } => {
				if read_only_filegroups.iter().any(|n| n.trim().is_empty()) {
					out.push("Files and filegroups need a name.".to_owned());
				}
			}
		}
		if self.encryption.is_some() && !matches!(self.media, MediaWrite::NewMediaSet { .. }) {
			out.push("An encrypted backup needs a new media set.".to_owned());
		}
		if let Some(e) = &self.encryption
			&& matches!(&e.encryptor, Encryptor::ServerCertificate(n) | Encryptor::ServerAsymmetricKey(n) if n.trim().is_empty())
		{
			out.push("Choose the certificate or key that encrypts the backup.".to_owned());
		}
		if let MediaWrite::NewMediaSet { name, .. } = &self.media
			&& name.trim().is_empty()
		{
			out.push("Name the new media set.".to_owned());
		}
		if let Some(Expiry::ExpireDate(d)) = &self.expiry
			&& !is_iso_date(d)
		{
			out.push("The expiry date must be yyyy-mm-dd.".to_owned());
		}
		if self.stats == Some(0) || self.stats.is_some_and(|s| s > 100) {
			out.push("Progress messages must be every 1 to 100 percent.".to_owned());
		}
		if let Some(b) = self.block_size
			&& (!(512..=65_536).contains(&b) || !b.is_power_of_two())
		{
			out.push("Block size must be a power of two from 512 to 65536 bytes.".to_owned());
		}
		if self.buffer_count == Some(0) {
			out.push("Buffer count must be at least 1.".to_owned());
		}
		let s3 = matches!(&self.destination, Destination::Url(t) if t.iter().any(|u| u.starts_with("s3://")));
		let (low, high, range) = if s3 {
			(5_242_880, 20_971_520, "5 MB to 20 MB (S3)")
		} else {
			(65_536, 4_194_304, "64 KB to 4 MB")
		};
		if let Some(m) = self.max_transfer_size
			&& (m % 65_536 != 0 || !(low..=high).contains(&m))
		{
			out.push(format!("Max transfer size must be a multiple of 64 KB, from {range}."));
		}
		out
	}

	/// What the database's files don't allow (once they are known): offline files, the memory-optimized filegroup
	/// without the primary one (or the other way round), and read-write files on their own under the simple
	/// recovery model.
	pub fn file_problems(&self, db: &DatabaseFiles) -> Vec<String> {
		if self.kind == BackupType::Log {
			return Vec::new();
		}
		let mut out = Vec::new();
		let taken = db.taken(&self.scope);
		if taken.iter().any(|f| !f.present) {
			out.push("Some of the files to back up are offline.".to_owned());
		}
		let BackupScope::Files { files, filegroups } = &self.scope else {
			return out;
		};
		let has = |group: &str| taken.iter().any(|f| f.filegroup.eq_ignore_ascii_case(group));
		if let Some(fx) = &db.memory_optimized
			&& has("PRIMARY") != has(fx)
		{
			out.push("The primary and the memory-optimized filegroups are backed up together.".to_owned());
		}
		let read_only_group = |g: &String| db.filegroup_files(g).all(|f| f.read_only);
		let read_only_file = |n: &String| {
			db.files
				.iter()
				.any(|f| f.logical_name.eq_ignore_ascii_case(n) && f.read_only)
		};
		if db.simple_recovery && !(files.iter().all(read_only_file) && filegroups.iter().all(read_only_group)) {
			out.push(
				"Under the simple recovery model only read-only files can be backed up on their own: take a partial backup instead."
					.to_owned(),
			);
		}
		out
	}

	/// Backups to S3-compatible storage need SQL Server 2022 (major version 16) or later, and not Managed Instance.
	pub fn version_problems(&self, engine: Engine, major_version: u8) -> Vec<String> {
		let s3 = matches!(&self.destination, Destination::Url(t) if t.iter().any(|u| u.trim().to_ascii_lowercase().starts_with("s3://")));
		if s3 && (major_version < 16 || engine != Engine::SqlServer) {
			vec!["Backups to S3-compatible storage need SQL Server 2022 or later (not Managed Instance).".to_owned()]
		} else {
			Vec::new()
		}
	}

	/// What the edition (`SERVERPROPERTY('Edition')`) doesn't allow: Express and Web can't compress or encrypt
	/// backups.
	pub fn edition_problems(&self, edition: &str) -> Vec<String> {
		let limited = ["Express", "Web"].into_iter().find(|e| edition.contains(e));
		let Some(name) = limited else {
			return Vec::new();
		};
		let mut out = Vec::new();
		if self.compression == Compression::On {
			out.push(format!("SQL Server {name} edition can't compress backups."));
		}
		if self.encryption.is_some() {
			out.push(format!("SQL Server {name} edition can't encrypt backups."));
		}
		out
	}

	/// What the engine doesn't allow: Azure SQL Database has no `BACKUP`; Managed Instance takes copy-only full
	/// backups to URL only.
	pub fn engine_problems(&self, engine: Engine) -> Vec<String> {
		match engine {
			Engine::AzureSqlDatabase => {
				vec!["Azure SQL Database is backed up automatically; BACKUP isn't available there.".to_owned()]
			}
			Engine::AzureSqlManagedInstance => {
				let mut out = Vec::new();
				if self.kind != BackupType::Full || !self.copy_only {
					out.push("On Managed Instance, only copy-only full backups can be taken.".to_owned());
				}
				if !matches!(self.destination, Destination::Url(_)) {
					out.push("On Managed Instance, back up to URL (Azure Blob Storage).".to_owned());
				}
				if self.scope != BackupScope::Database {
					out.push("On Managed Instance, back up the whole database.".to_owned());
				}
				out
			}
			Engine::SqlServer | Engine::Other(_) => Vec::new(),
		}
	}
}

/// A point in time as `yyyy-mm-ddThh:mm:ss[.fff]` (the form SQL Server reads the same under every `SET LANGUAGE`),
/// from `yyyy-mm-dd hh:mm[:ss[.fff]]` with a space or `T`. `None` if it isn't one.
pub fn point_in_time(s: &str) -> Option<String> {
	let s = s.trim();
	let (date, time) = s.split_once([' ', 'T'])?;
	if !is_iso_date(date) {
		return None;
	}
	let num = |t: &str| (t.len() == 2 && t.bytes().all(|c| c.is_ascii_digit())).then(|| t.parse::<u8>().ok())?;
	let (month, day) = (num(&date[5..7])?, num(&date[8..10])?);
	if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
		return None;
	}
	let (clock, fraction) = time
		.trim()
		.split_once('.')
		.map_or((time.trim(), None), |(c, f)| (c, Some(f)));
	let mut parts = clock.split(':');
	let (h, m) = (num(parts.next()?)?, num(parts.next()?)?);
	let sec = parts.next().map_or(Some(0), num)?;
	if parts.next().is_some() || h > 23 || m > 59 || sec > 59 {
		return None;
	}
	let fraction = match fraction {
		Some(f) if (1..=3).contains(&f.len()) && f.bytes().all(|c| c.is_ascii_digit()) => format!(".{f}"),
		Some(_) => return None,
		None => String::new(),
	};
	Some(format!("{date}T{h:02}:{m:02}:{sec:02}{fraction}"))
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
const fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
	let y = if m <= 2 { y - 1 } else { y };
	let era = y.div_euclid(400);
	let yoe = y - era * 400;
	let mp = (m + 9) % 12;
	let doy = (153 * mp + 2) / 5 + d - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	era * 146_097 + doe - 719_468
}

/// Seconds since 1970-01-01 00:00:00 of a point in time ([`point_in_time`] forms; fractions dropped), for timelines.
/// The time zone doesn't matter: backup times and points in time are all server-local.
pub fn timestamp_seconds(s: &str) -> Option<i64> {
	let t = point_in_time(s)?;
	let n = |range: std::ops::Range<usize>| t.get(range)?.parse::<i64>().ok();
	let days = days_from_civil(n(0..4)?, n(5..7)?, n(8..10)?);
	Some(days * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?)
}

/// `yyyy-mm-dd hh:mm:ss` of [`timestamp_seconds`].
pub fn format_timestamp(seconds: i64) -> String {
	let (days, secs) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
	// civil_from_days (Howard Hinnant).
	let z = days + 719_468;
	let era = z.div_euclid(146_097);
	let doe = z - era * 146_097;
	let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = doy - (153 * mp + 2) / 5 + 1;
	let m = if mp < 10 { mp + 3 } else { mp - 9 };
	let y = yoe + era * 400 + i64::from(m <= 2);
	format!(
		"{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
		secs / 3600,
		secs % 3600 / 60,
		secs % 60
	)
}

fn is_iso_date(s: &str) -> bool {
	let b = s.as_bytes();
	b.len() == 10
		&& b[4] == b'-'
		&& b[7] == b'-'
		&& b
			.iter()
			.enumerate()
			.all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn defaults_are_valid() {
		assert_eq!(
			BackupPlan::full("Shop", "/var/opt/mssql/backup/Shop.bak").problems(),
			Vec::<String>::new()
		);
	}

	#[test]
	fn rejects_impossible_combinations() {
		let base = BackupPlan::full("Shop", "/b/Shop.bak");
		let check = |plan: BackupPlan, needle: &str| {
			let problems = plan.problems();
			assert!(problems.iter().any(|p| p.contains(needle)), "{needle}: {problems:?}");
		};
		check(
			BackupPlan {
				tail_log: true,
				..base.clone()
			},
			"transaction log",
		);
		check(
			BackupPlan {
				kind: BackupType::Differential,
				copy_only: true,
				..base.clone()
			},
			"copy-only",
		);
		check(
			BackupPlan {
				destination: Destination::Disk(vec![]),
				..base.clone()
			},
			"destination",
		);
		check(
			BackupPlan {
				encryption: Some(Encryption {
					algorithm: EncryptionAlgorithm::Aes256,
					encryptor: Encryptor::ServerCertificate("BackupCert".into()),
				}),
				..base.clone()
			},
			"new media set",
		);
		check(
			BackupPlan {
				block_size: Some(1000),
				..base.clone()
			},
			"Block size",
		);
		check(
			BackupPlan {
				max_transfer_size: Some(100_000),
				..base.clone()
			},
			"transfer size",
		);
		check(
			BackupPlan {
				expiry: Some(Expiry::ExpireDate("31/12/2026".into())),
				..base.clone()
			},
			"yyyy-mm-dd",
		);
		check(BackupPlan { stats: Some(0), ..base }, "percent");
	}

	#[test]
	fn what_the_files_allow() {
		let file = |name: &str, group: &str, read_only: bool, present: bool| BackupFile {
			logical_name: name.into(),
			physical_name: format!("/d/{name}"),
			kind: FileKind::Data,
			file_id: 1,
			filegroup: group.into(),
			read_only,
			present,
		};
		let db = DatabaseFiles {
			files: vec![
				file("Shop", "PRIMARY", false, true),
				file("Mo1", "Mo", false, true),
				file("Old1", "Old", true, true),
				file("Gone1", "Gone", false, false),
			],
			simple_recovery: true,
			memory_optimized: Some("Mo".into()),
		};
		let plan = |scope| BackupPlan {
			scope,
			..BackupPlan::full("Shop", "/b/Shop.bak")
		};
		let groups = |g: &[&str]| BackupScope::Files {
			files: vec![],
			filegroups: g.iter().map(|&g| g.to_owned()).collect(),
		};
		let problems = |scope| plan(scope).file_problems(&db).join(" ");
		assert!(problems(BackupScope::Database).contains("offline"));
		assert!(
			problems(BackupScope::Partial {
				read_only_filegroups: vec![]
			})
			.contains("offline")
		);
		assert_eq!(problems(groups(&["Old"])), "");
		assert!(problems(groups(&["Gone"])).contains("offline"));
		assert!(problems(groups(&["PRIMARY"])).contains("memory-optimized"));
		assert!(problems(groups(&["PRIMARY", "Mo"])).contains("simple recovery"));
		let full = DatabaseFiles {
			simple_recovery: false,
			..db.clone()
		};
		assert_eq!(
			plan(groups(&["PRIMARY", "Mo"])).file_problems(&full),
			Vec::<String>::new()
		);
		let log = BackupPlan {
			kind: BackupType::Log,
			..BackupPlan::full("Shop", "/b/Shop.trn")
		};
		assert_eq!(log.file_problems(&db), Vec::<String>::new());
	}

	#[test]
	fn some_files_or_filegroups() {
		let files = |files: &[&str], filegroups: &[&str]| BackupScope::Files {
			files: files.iter().map(|&f| f.to_owned()).collect(),
			filegroups: filegroups.iter().map(|&f| f.to_owned()).collect(),
		};
		let plan = |kind, scope| BackupPlan {
			kind,
			scope,
			..BackupPlan::full("Shop", "/b/Shop.bak")
		};
		let problems = |p: BackupPlan| p.problems().join(" ");
		assert_eq!(
			problems(plan(BackupType::Differential, files(&["Shop2"], &["Archive"]))),
			""
		);
		let partial = BackupScope::Partial {
			read_only_filegroups: vec![],
		};
		assert_eq!(problems(plan(BackupType::Full, partial)), "");
		assert!(problems(plan(BackupType::Full, files(&[], &[]))).contains("at least one"));
		assert!(problems(plan(BackupType::Full, files(&[" "], &[]))).contains("need a name"));
		assert!(problems(plan(BackupType::Log, files(&["Shop2"], &[]))).contains("whole log"));
		assert!(
			plan(BackupType::Full, files(&["Shop2"], &[]))
				.engine_problems(Engine::AzureSqlManagedInstance)
				.join(" ")
				.contains("whole database")
		);
	}
}

/// How often a scheduled backup runs (a SQL Server Agent schedule).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Recurrence {
	/// Once a day at the start time.
	Daily,
	/// On these days at the start time; bit 0 = Sunday … bit 6 = Saturday (Agent's `freq_interval`).
	Weekly { days: u8 },
	/// Every n hours, all day; the start time only sets the phase (e.g. 6 h from 01:00 → 01:00, 07:00, 13:00, 19:00).
	/// Intervals that don't divide 24 h restart at midnight.
	EveryHours(u8),
	/// Every n minutes, all day, phased by the start time (log backups).
	EveryMinutes(u16),
}

/// A backup run by SQL Server Agent: each run writes a new `<database>_<TYPE>_<date>_<time>` file in `folder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSchedule {
	pub job_name: String,
	/// Disk folder or URL container the files go to (as SQL Server sees it).
	pub folder: String,
	pub recurrence: Recurrence,
	/// First run of the day, `(hour, minute)`.
	pub start: (u8, u8),
	/// Delete the job's own files once no restore to the last so many days needs them (disk only).
	pub keep_days: Option<u16>,
}

impl BackupSchedule {
	/// Problems with the schedule itself and with scheduling `plans`.
	pub fn problems(&self, plans: &[BackupPlan]) -> Vec<String> {
		let mut out = Vec::new();
		if self.job_name.trim().is_empty() || self.job_name.chars().count() > 128 {
			out.push("Name the job (up to 128 characters).".to_owned());
		}
		if self.folder.trim().is_empty() {
			out.push("Choose the folder the backups go to.".to_owned());
		}
		match self.recurrence {
			Recurrence::Weekly { days } if days.trailing_zeros() >= 7 => out.push("Choose at least one day.".to_owned()),
			Recurrence::EveryHours(h) if !(1..=23).contains(&h) => {
				out.push("Every 1 to 23 hours.".to_owned());
			}
			Recurrence::EveryMinutes(m) if !(1..=1439).contains(&m) => {
				out.push("Every 1 to 1439 minutes.".to_owned());
			}
			_ => {}
		}
		if self.start.0 > 23 || self.start.1 > 59 {
			out.push("The start time must be hh:mm.".to_owned());
		}
		if self.keep_days.is_some_and(|days| !(1..=3650).contains(&days)) {
			out.push("Keep the backups 1 to 3650 days.".to_owned());
		}
		if self.keep_days.is_some() && plans.iter().any(|p| matches!(p.destination, Destination::Url(_))) {
			out.push(
				"SQL Server can't delete backups in cloud storage: use a lifecycle rule of the storage account or bucket."
					.to_owned(),
			);
		}
		if self.keep_days.is_some() && plans.iter().any(|p| p.scope != BackupScope::Database) {
			out.push("Old backups are deleted for whole-database backups only.".to_owned());
		}
		if plans.is_empty() {
			out.push("Choose what to back up.".to_owned());
		}
		if plans.iter().any(|p| p.tail_log) {
			out.push("A tail-log backup can't be scheduled.".to_owned());
		}
		if plans.iter().any(|p| p.destination.targets().len() > 1) {
			out.push("A scheduled backup writes one file per run (no stripes).".to_owned());
		}
		if plans
			.iter()
			.any(|p| p.kind == BackupType::Log && (p.copy_only || p.no_truncate))
		{
			out.push(
				"A scheduled log backup can't be copy-only or NO_TRUNCATE (the log would never be truncated).".to_owned(),
			);
		}
		if plans.iter().any(|p| p.continue_after_error) {
			out.push("A scheduled backup shouldn't continue after errors: a damaged backup would go unnoticed.".to_owned());
		}
		// SQL Server Agent reads `$(` in a job step as a token and refuses to run the step.
		let texts = plans.iter().flat_map(|p| {
			let encryptor = p.encryption.as_ref().map(|e| match &e.encryptor {
				Encryptor::ServerCertificate(n) | Encryptor::ServerAsymmetricKey(n) => n.clone(),
			});
			let parts = match &p.scope {
				BackupScope::Database => Vec::new(),
				BackupScope::Files { files, filegroups } => files.iter().chain(filegroups).cloned().collect(),
				BackupScope::Partial { read_only_filegroups } => read_only_filegroups.clone(),
			};
			[p.database.clone(), p.name.clone(), p.description.clone()]
				.into_iter()
				.chain(encryptor)
				.chain(parts)
		});
		if std::iter::once(self.folder.clone())
			.chain(texts)
			.any(|t| t.contains("$("))
		{
			out.push("Names in a scheduled job can't contain \"$(\" (SQL Server Agent reads it as a token).".to_owned());
		}
		out
	}

	/// Minutes after midnight of the first run each day.
	pub fn first_run_minute(&self) -> u32 {
		let start = u32::from(self.start.0) * 60 + u32::from(self.start.1);
		match self.recurrence {
			Recurrence::EveryHours(h) if h > 0 => start % (u32::from(h) * 60),
			Recurrence::EveryMinutes(m) if m > 0 => start % u32::from(m),
			_ => start,
		}
	}
}

/// One backup set as `RESTORE HEADERONLY` or `msdb` history describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSet {
	/// Files holding the set (all stripes).
	pub files: Vec<String>,
	/// `FILE = n` within the media.
	pub position: u32,
	pub kind: BackupType,
	pub database: String,
	pub name: String,
	/// `yyyy-mm-dd hh:mm:ss`.
	pub started: String,
	pub finished: String,
	pub first_lsn: String,
	pub last_lsn: String,
	pub copy_only: bool,
	pub server: String,
	/// For full backups: the checkpoint LSN differentials are based on.
	pub checkpoint_lsn: String,
	/// For log backups: the checkpoint LSN of the last full backup. For differentials: of the one backup they are based
	/// on; empty when files have different bases (a file backup came in between), so no single backup will do.
	pub database_backup_lsn: String,
	/// Files are URLs (Azure Blob / S3) rather than disk paths.
	pub url: bool,
	/// The database's family (a database dropped and recreated with the same name gets a new one).
	pub family_guid: String,
	/// Recovery forks at the start and end of the set (a restore `WITH RECOVERY` to a point in time starts a new one).
	pub first_fork: String,
	pub last_fork: String,
	/// Written `WITH CHECKSUM` (a `RESTORE … WITH CHECKSUM` of it can verify them).
	pub has_checksums: bool,
	pub coverage: Coverage,
}

/// How much of the database a full or differential backup set holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Coverage {
	#[default]
	Database,
	/// Some files or filegroups (`BACKUP DATABASE … FILE = | FILEGROUP =`): restores those files, or pages of them.
	Files,
	/// The primary and every read-write filegroup (`READ_WRITE_FILEGROUPS`).
	Partial,
}

fn lsn(s: &str) -> u128 {
	s.trim().parse().unwrap_or(0)
}

/// `a` and `b` agree, or one of them isn't known.
fn same_or_unknown(a: &str, b: &str) -> bool {
	a.is_empty() || b.is_empty() || a.eq_ignore_ascii_case(b)
}

/// When a set finished, comparable with [`point_in_time`].
fn finished_at(s: &BackupSet) -> String {
	point_in_time(&s.finished).unwrap_or_default()
}

/// The backup sets that restore the database most recently (or as of `stop_at`, see [`point_in_time`]): the newest
/// full backup, the newest differential based on it, and the unbroken chain of log backups after that, following
/// recovery forks. Only sets of the full backup's database and family are used. History may be in any order;
/// copy-only backups are never in a chain except as the full backup when nothing else exists.
pub fn restore_chain(history: &[BackupSet], stop_at: Option<&str>) -> Vec<BackupSet> {
	let stop = stop_at.and_then(point_in_time);
	let before = |s: &BackupSet| stop.as_ref().is_none_or(|t| finished_at(s) <= *t);
	let mut fulls: Vec<&BackupSet> = history
		.iter()
		.filter(|s| s.kind == BackupType::Full && s.coverage == Coverage::Database && before(s))
		.collect();
	// By time first: a database dropped and created again starts its log sequence numbers again.
	fulls.sort_by_key(|s| (u8::from(!s.copy_only), finished_at(s), lsn(&s.last_lsn)));
	fulls
		.last()
		.map(|full| restore_chain_from(history, full, stop_at))
		.unwrap_or_default()
}

/// Like [`restore_chain`], starting from this full backup: of the database, or of some files (then only those files,
/// or pages of them, can be restored).
pub fn restore_chain_from(history: &[BackupSet], full: &BackupSet, stop_at: Option<&str>) -> Vec<BackupSet> {
	let stop = stop_at.and_then(point_in_time);
	let before = |s: &BackupSet| stop.as_ref().is_none_or(|t| finished_at(s) <= *t);
	let ours = |s: &&BackupSet| {
		s.database.eq_ignore_ascii_case(&full.database) && same_or_unknown(&s.family_guid, &full.family_guid)
	};
	let mut chain = vec![full.clone()];
	// Copy-only differentials are real differentials (SQL Server ignores COPY_ONLY there), so they count.
	let diff = history
		.iter()
		.filter(ours)
		.filter(|s| {
			s.kind == BackupType::Differential
				&& s.coverage == full.coverage
				&& before(s)
				&& !s.database_backup_lsn.is_empty()
				&& lsn(&s.database_backup_lsn) == lsn(&full.checkpoint_lsn)
		})
		.max_by_key(|s| lsn(&s.last_lsn));
	if let Some(d) = diff {
		chain.push(d.clone());
	}
	let mut logs: Vec<&BackupSet> = history
		.iter()
		.filter(ours)
		.filter(|s| s.kind == BackupType::Log && !s.copy_only)
		.collect();
	logs.sort_by_key(|s| lsn(&s.first_lsn));
	let last = chain.last().unwrap_or(full);
	let mut reached = lsn(&last.last_lsn);
	let mut fork = last.last_fork.clone();
	for log in logs {
		if lsn(&log.last_lsn) <= reached || !same_or_unknown(&log.first_fork, &fork) {
			continue; // already covered, or on another branch of a point-in-time restore
		}
		if lsn(&log.first_lsn) > reached {
			break; // a gap: the chain ends here
		}
		chain.push(log.clone());
		reached = lsn(&log.last_lsn);
		fork.clone_from(&log.last_fork);
		// The first log finished after the point in time is the last one needed.
		if stop.as_ref().is_some_and(|t| finished_at(log) > *t) {
			break;
		}
	}
	chain
}

/// The backup sets that restore the database to the transaction at `mark` (its LSN). Log backups after the mark are
/// left out: SQL Server refuses them. See [`mark_place`] for whether they get there.
pub fn restore_chain_to_mark(history: &[BackupSet], mark: &str) -> Vec<BackupSet> {
	let mark = lsn(mark);
	let until: Vec<BackupSet> = history
		.iter()
		.filter(|s| match s.kind {
			BackupType::Log => lsn(&s.first_lsn) <= mark,
			_ => lsn(&s.last_lsn) <= mark,
		})
		.cloned()
		.collect();
	restore_chain(&until, None)
}

/// Where a marked transaction is, seen from the chain that should restore it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkPlace {
	/// In the chain's last log backup.
	Held,
	/// Newer than every log backup: in the tail of the log.
	Tail,
	/// Nowhere the chain gets to: log backups are missing, or it belongs to an earlier database of that name (msdb
	/// keeps marks when a database is dropped, and log sequence numbers start again).
	Unreachable,
}

/// See [`MarkPlace`]. LSN and time must both fit.
pub fn mark_place(history: &[BackupSet], chain: &[BackupSet], mark: &LogMark) -> MarkPlace {
	let (Some(base), Some(last), Some(time)) = (chain.first(), chain.last(), point_in_time(&mark.time)) else {
		return MarkPlace::Unreachable;
	};
	let (at, time) = (lsn(&mark.lsn), &time[..19]);
	let began = |s: &BackupSet| point_in_time(&s.started).unwrap_or_default();
	if last.kind == BackupType::Log && lsn(&last.first_lsn) <= at && at < lsn(&last.last_lsn) {
		let fits = began(base).as_str() <= time && time <= finished_at(last).as_str();
		return if fits { MarkPlace::Held } else { MarkPlace::Unreachable };
	}
	let newest = history
		.iter()
		.filter(|s| s.kind == BackupType::Log && same_or_unknown(&s.family_guid, &base.family_guid))
		.all(|s| lsn(&s.last_lsn) <= lsn(&last.last_lsn));
	if newest && at >= lsn(&last.last_lsn) && began(last).as_str() <= time {
		MarkPlace::Tail
	} else {
		MarkPlace::Unreachable
	}
}

/// Whether `chain` (from [`restore_chain`]) gets as far as `stop_at`: its last log backup finished after it.
pub fn chain_reaches(chain: &[BackupSet], stop_at: &str) -> bool {
	let Some(t) = point_in_time(stop_at) else {
		return false;
	};
	chain
		.last()
		.is_some_and(|s| s.kind == BackupType::Log && finished_at(s) > t)
}

/// A backup or restore running on the server right now (`sys.dm_exec_requests`), from any window, job or tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupOperation {
	pub session_id: i32,
	/// `BACKUP DATABASE`, `RESTORE LOG`, …
	pub command: String,
	pub database: String,
	/// Tenths of a percent (0–1000).
	pub permille: u16,
	/// Estimated time left.
	pub eta_seconds: Option<u64>,
	/// When it started; together with the session id it identifies the request to stop.
	pub started: String,
	/// System sessions (Managed Instance's own backups, seeding) can't be stopped.
	pub user_process: bool,
	pub login: String,
	pub host: String,
	pub program: String,
}

impl BackupOperation {
	/// What it does, in words (`RESTORE VERIFYONLY` and media reads show as `RESTORE HEADERONLY`).
	pub fn label(&self) -> String {
		if self.command == "RESTORE HEADERONLY" {
			"Reading or verifying a backup".to_owned()
		} else {
			format!("{} {}", self.command, self.database)
		}
	}

	/// The phase, where the percentage alone misleads.
	pub fn phase(&self) -> Option<&'static str> {
		match self.permille {
			0 => Some("preparing (files are being created)"),
			1000 if self.command.starts_with("RESTORE") => Some("finishing (recovery)"),
			_ => None,
		}
	}
}

/// What runs now, and what this login may see and do about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupActivity {
	pub operations: Vec<BackupOperation>,
	/// Without VIEW SERVER STATE other sessions are invisible.
	pub can_view_all: bool,
	/// ALTER ANY CONNECTION.
	pub can_stop: bool,
}

/// How a stop went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopOutcome {
	Stopped,
	/// It had finished (or its session now runs something else).
	Gone,
	NoPermission,
}

/// One backup set in the history viewer (`msdb.dbo.backupset`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per msdb column, shown as such")]
pub struct BackupRecord {
	pub database: String,
	/// `Full`, `Differential`, `Transaction log`, `File or filegroup`, `Partial`, …
	pub kind: String,
	pub name: String,
	pub description: String,
	/// `yyyy-mm-dd hh:mm:ss` (server time).
	pub started: String,
	pub finished: String,
	/// Bytes written before compression, and on the media.
	pub size: u64,
	pub compressed_size: u64,
	/// The login that ran the backup.
	pub user: String,
	pub copy_only: bool,
	pub has_checksums: bool,
	pub damaged: bool,
	pub encrypted: bool,
	pub recovery_model: String,
	pub server: String,
	/// Devices, stripes in order (mirrors left out).
	pub files: Vec<String>,
}

/// The last backups of one database (the backup report).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "database flags from sys.databases")]
pub struct BackupHealth {
	pub database: String,
	/// `SIMPLE`, `FULL` or `BULK_LOGGED`.
	pub recovery_model: String,
	/// `ONLINE`, `RESTORING`, `OFFLINE`, …
	pub state: String,
	pub read_only: bool,
	pub standby: bool,
	pub in_availability_group: bool,
	/// This replica is where the availability group prefers backups (always true outside one).
	pub preferred_backup_replica: bool,
	/// A full backup started the log chain (`last_log_backup_lsn`); until then FULL behaves like SIMPLE.
	pub log_chain_started: bool,
	/// `log_reuse_wait_desc`: `LOG_BACKUP` means the log is waiting for a log backup.
	pub log_reuse_wait: String,
	/// When the newest backup of each kind of this database (same family, after its last restore) finished
	/// (`yyyy-mm-dd hh:mm:ss`, server time).
	pub last_full: Option<String>,
	pub last_differential: Option<String>,
	pub last_log: Option<String>,
	/// The last restore over this database.
	pub restored: Option<String>,
	/// Elapsed since each, in minutes (UTC, so DST doesn't skew them).
	pub full_age_minutes: Option<i64>,
	pub differential_age_minutes: Option<i64>,
	pub log_age_minutes: Option<i64>,
	/// `msdb` history could be read; without it every database looks unprotected, so nothing is judged.
	pub history_readable: bool,
}

/// Neither a full nor a differential backup for this long is reported (a weekly full that runs late is fine).
pub const COVERAGE_MAX_AGE_MINUTES: i64 = 8 * 24 * 60;
/// In the full or bulk-logged recovery model, a log backup older than this is reported.
pub const LOG_BACKUP_MAX_AGE_MINUTES: i64 = 24 * 60;

impl BackupHealth {
	/// Why the database isn't judged, if it isn't (offline, restoring, another replica backs it up, …).
	pub fn note(&self, engine: Engine) -> Option<String> {
		if !self.history_readable {
			return Some("Backup history can't be read.".to_owned());
		}
		if engine == Engine::AzureSqlManagedInstance {
			return Some("Backed up automatically by Managed Instance.".to_owned());
		}
		if self.state != "ONLINE" {
			return Some(format!("{}: not checked.", self.state));
		}
		if self.standby {
			return Some("Standby (read-only between log restores): not checked.".to_owned());
		}
		if self.in_availability_group && !self.preferred_backup_replica {
			return Some("Backups are preferred on another replica: check its history.".to_owned());
		}
		None
	}

	/// What needs attention, in the report's words (empty when the database is covered or not judged).
	pub fn warnings(&self, engine: Engine) -> Vec<String> {
		if self.note(engine).is_some() {
			return Vec::new();
		}
		let mut out = Vec::new();
		let coverage = match (self.full_age_minutes, self.differential_age_minutes) {
			(Some(f), Some(d)) => Some(f.min(d)),
			(f, _) => f,
		};
		match (self.full_age_minutes, coverage) {
			(None, _) => out.push(self.restored.as_ref().map_or_else(
				|| "Never backed up.".to_owned(),
				|r| format!("Not backed up since it was restored on {r}."),
			)),
			(_, Some(m)) if m > COVERAGE_MAX_AGE_MINUTES => {
				out.push(format!("No full or differential backup for {} days.", m / 1440));
			}
			_ => {}
		}
		let logged = matches!(self.recovery_model.as_str(), "FULL" | "BULK_LOGGED");
		if !logged || self.read_only || self.full_age_minutes.is_none() {
			return out;
		}
		if !self.log_chain_started {
			out.push("Take a full backup to start the log chain (until then the log truncates as in SIMPLE).".to_owned());
			return out;
		}
		let growing = self.log_reuse_wait == "LOG_BACKUP";
		let consequence = if growing {
			"the log can't be truncated and keeps growing"
		} else {
			"no point-in-time restore past the last one"
		};
		match self.log_age_minutes {
			None => out.push(format!("The log has never been backed up: {consequence}.")),
			Some(m) if m > LOG_BACKUP_MAX_AGE_MINUTES => {
				out.push(format!("No log backup for {} hours: {consequence}.", m / 60));
			}
			Some(_) => {}
		}
		out
	}
}

/// Whether a server's databases are backed up, in one word for its card. Judged as the backup report judges them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
	/// Nothing could be judged (no history, every database backed up elsewhere, …).
	Unknown,
	/// The service takes the backups.
	Automatic,
	/// Databases the report warns about.
	Attention(usize),
	/// All covered; the database that waited longest was last backed up this long ago.
	Covered { oldest_minutes: i64 },
}

/// [`Protection`] of everything in a backup report.
#[must_use]
pub fn protection(report: &[BackupHealth], engine: Engine) -> Protection {
	if matches!(engine, Engine::AzureSqlDatabase | Engine::AzureSqlManagedInstance) {
		return Protection::Automatic;
	}
	let judged = || report.iter().filter(|h| h.note(engine).is_none());
	let attention = judged().filter(|h| !h.warnings(engine).is_empty()).count();
	if attention > 0 {
		return Protection::Attention(attention);
	}
	judged()
		.filter_map(|h| {
			[h.full_age_minutes, h.differential_age_minutes, h.log_age_minutes]
				.into_iter()
				.flatten()
				.min()
		})
		.max()
		.map_or(Protection::Unknown, |oldest_minutes| Protection::Covered {
			oldest_minutes,
		})
}

/// Why `kind` of backup can't be taken of a database (from the backup report), for the multi-database backup.
pub fn backup_skip_reason(health: &BackupHealth, kind: BackupType) -> Option<&'static str> {
	if health.database.eq_ignore_ascii_case("master") && kind != BackupType::Full {
		return Some("master takes full backups only");
	}
	if health.state != "ONLINE" {
		return Some("not online");
	}
	if kind == BackupType::Log && health.recovery_model == "SIMPLE" {
		return Some("simple recovery model: no log backups");
	}
	if kind == BackupType::Log && !health.log_chain_started {
		return Some("needs a full backup first");
	}
	if kind == BackupType::Differential && health.full_age_minutes.is_none() && health.history_readable {
		return Some("needs a full backup first");
	}
	None
}

/// What a database file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileKind {
	Data,
	Log,
	/// Full-text catalog or FILESTREAM data.
	Other,
}

/// A database file inside a backup (`RESTORE FILELISTONLY`), or of a database as it is now ([`DatabaseFiles`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupFile {
	pub logical_name: String,
	pub physical_name: String,
	pub kind: FileKind,
	/// `FileId` (the `file` of a page id).
	pub file_id: u32,
	/// Empty for the log.
	pub filegroup: String,
	pub read_only: bool,
	/// The backup set holds its data (a backup of some files lists the others too); of a database: the file is online.
	pub present: bool,
}

/// The files of a database as it is now, and what limits a backup of some of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseFiles {
	/// `present`: the file is online.
	pub files: Vec<BackupFile>,
	/// The simple recovery model: only read-only files and filegroups can be backed up on their own.
	pub simple_recovery: bool,
	/// The `MEMORY_OPTIMIZED_DATA` filegroup, which is backed up together with the primary filegroup or not at all.
	pub memory_optimized: Option<String>,
}

impl DatabaseFiles {
	fn filegroup_files<'a>(&'a self, group: &'a str) -> impl Iterator<Item = &'a BackupFile> + 'a {
		self
			.files
			.iter()
			.filter(move |f| f.kind != FileKind::Log && f.filegroup.eq_ignore_ascii_case(group))
	}

	/// The data files a backup of `scope` takes.
	fn taken<'a>(&'a self, scope: &'a BackupScope) -> Vec<&'a BackupFile> {
		let data = self.files.iter().filter(|f| f.kind != FileKind::Log);
		match scope {
			BackupScope::Database => data.collect(),
			BackupScope::Partial { read_only_filegroups } => data
				.filter(|f| {
					!f.read_only
						|| read_only_filegroups
							.iter()
							.any(|g| g.eq_ignore_ascii_case(&f.filegroup))
				})
				.collect(),
			BackupScope::Files { files, filegroups } => data
				.filter(|f| {
					files.iter().any(|n| n.eq_ignore_ascii_case(&f.logical_name))
						|| filegroups.iter().any(|g| g.eq_ignore_ascii_case(&f.filegroup))
				})
				.collect(),
		}
	}
}

/// The state the database is left in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Recovery {
	/// Ready to use (`RECOVERY`).
	#[default]
	Recovery,
	/// More backups to restore later (`NORECOVERY`).
	NoRecovery,
	/// Read-only between log restores (`STANDBY = undo file`).
	Standby(String),
}

/// One `RESTORE` statement: a backup set and where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreStep {
	pub kind: BackupType,
	pub files: Vec<String>,
	pub position: u32,
	/// Files are URLs rather than disk paths.
	pub url: bool,
	/// Where the backup set ends, to notice log backups taken after it (empty: not known).
	pub last_lsn: String,
}

impl From<&BackupSet> for RestoreStep {
	fn from(set: &BackupSet) -> Self {
		Self {
			kind: set.kind,
			files: set.files.clone(),
			position: set.position,
			url: set.url,
			last_lsn: set.last_lsn.clone(),
		}
	}
}

/// A restore to run: the chain of backup sets (full, then optionally a differential, then logs) and options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::struct_excessive_bools,
	reason = "one flag per RESTORE option, as in SSMS's dialog"
)]
pub struct RestorePlan {
	pub database: String,
	pub steps: Vec<RestoreStep>,
	/// `MOVE logical TO physical`.
	pub relocate: Vec<(String, String)>,
	/// Overwrite an existing database (`REPLACE`).
	pub replace: bool,
	pub recovery: Recovery,
	/// Point in time (`STOPAT`, `yyyy-mm-dd hh:mm:ss`), applied to the log steps.
	pub stop_at: Option<String>,
	/// Back up the tail of the log of the existing database first (to this file), leaving it restoring.
	pub tail_log_backup: Option<String>,
	/// `SINGLE_USER WITH ROLLBACK IMMEDIATE` before, `MULTI_USER` after.
	pub close_connections: bool,
	/// A marked transaction to stop at instead of a point in time, applied to the log steps.
	pub stop_mark: Option<StopMark>,
	pub keep_replication: bool,
	/// Keep change data capture (`KEEP_CDC`).
	pub keep_cdc: bool,
	pub broker: Broker,
	pub restricted_user: bool,
	pub checksum: bool,
	pub stats: Option<u8>,
	/// Azure SQL Managed Instance: one full backup from URL, no options.
	pub managed_instance: bool,
	/// The whole database, or only some files or pages of it (in place).
	pub scope: RestoreScope,
	/// Files and pages: keep the database online meanwhile (Enterprise; not for files of the primary filegroup).
	pub online: bool,
}

/// A marked transaction (`BEGIN TRANSACTION … WITH MARK`) a restore stops at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopMark {
	/// The transaction's name, or `lsn:<number>`.
	pub mark: String,
	/// Stop just before it (`STOPBEFOREMARK`) instead of including it (`STOPATMARK`).
	pub before: bool,
	/// For a name used more than once: the first one at or after this time (`AFTER`).
	pub after: Option<String>,
}

/// What happens to Service Broker when the database comes back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Broker {
	/// SQL Server's default: message delivery is off, the identifier is kept.
	#[default]
	Disabled,
	/// `ENABLE_BROKER`: delivery on, same identifier (moving the database).
	Enable,
	/// `NEW_BROKER`: a new identifier, conversations dropped (a copy next to the original).
	New,
	/// `ERROR_BROKER_CONVERSATIONS`: same identifier, conversations end with an error.
	EndConversations,
}

/// A marked transaction of the past (`msdb.dbo.logmarkhistory`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogMark {
	pub name: String,
	pub description: String,
	pub login: String,
	pub lsn: String,
	/// `yyyy-mm-ddThh:mm:ss.fff`.
	pub time: String,
}

/// What a backup file says about the media set it belongs to (`RESTORE LABELONLY`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaLabel {
	pub file: String,
	pub name: String,
	pub description: String,
	/// The program that wrote it.
	pub software: String,
	/// `yyyy-mm-dd hh:mm:ss`.
	pub written: String,
	pub media_set: String,
	/// This file is stripe `part` of `parts`.
	pub part: u32,
	pub parts: u32,
	pub mirrors: u32,
}

/// What is wrong with a set of backup files read together: a stripe is missing, or they don't belong together.
pub fn media_problem(labels: &[MediaLabel]) -> Option<MediaProblem> {
	let first = labels.first()?;
	let same = |a: &MediaLabel, b: &MediaLabel| a.part == b.part && a.media_set.eq_ignore_ascii_case(&b.media_set);
	if let Some((_, twice)) = labels
		.iter()
		.enumerate()
		.find(|(i, l)| labels[..*i].iter().any(|m| same(m, l)))
	{
		return Some(MediaProblem::Repeated(twice.part));
	}
	if labels
		.iter()
		.any(|l| !l.media_set.eq_ignore_ascii_case(&first.media_set))
	{
		return Some(MediaProblem::Mixed);
	}
	let missing: Vec<u32> = (1..=first.parts)
		.filter(|n| !labels.iter().any(|l| l.part == *n))
		.collect();
	(!missing.is_empty()).then_some(MediaProblem::Missing {
		parts: first.parts,
		missing,
	})
}

/// See [`media_problem`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaProblem {
	/// The files come from different media sets.
	Mixed,
	/// This stripe is there twice (the same file, or a mirror of it).
	Repeated(u32),
	/// These stripes of a striped backup aren't among the files.
	Missing { parts: u32, missing: Vec<u32> },
}

/// What a restore brings back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RestoreScope {
	#[default]
	Database,
	/// These files (logical names) of the database.
	Files(Vec<String>),
	/// These damaged pages (`msdb.dbo.suspect_pages`).
	Pages(Vec<PageId>),
}

/// A page: file id and page number (`1:57`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageId {
	pub file: u32,
	pub page: u32,
}

impl PageId {
	/// `1:57, 1:202` (spaces optional); `None` if any entry isn't `file:page`.
	pub fn parse_list(text: &str) -> Option<Vec<Self>> {
		text
			.split(',')
			.map(str::trim)
			.filter(|p| !p.is_empty())
			.map(|p| {
				let (file, page) = p.split_once(':')?;
				Some(Self {
					file: file.trim().parse().ok()?,
					page: page.trim().parse().ok()?,
				})
			})
			.collect()
	}
}

impl std::fmt::Display for PageId {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "{}:{}", self.file, self.page)
	}
}

/// What SQL Server refuses in `RESTORE … PAGE`: allocation and header pages (3111), more than 1000 pages of one
/// file (3105), a list over 8000 characters.
fn page_problems(pages: &[PageId]) -> Vec<String> {
	let mut out = Vec::new();
	if pages.is_empty() {
		out.push("Give the pages to restore (file:page, …).".to_owned());
		return out;
	}
	let control = |p: &PageId| {
		p.page == 0
			|| (p.file == 1 && p.page == 9)
			|| p.page == 1
			|| p.page.is_multiple_of(8088)
			|| matches!(p.page % 511_232, 2 | 3 | 6 | 7)
	};
	let refused: Vec<String> = pages.iter().filter(|p| control(p)).map(ToString::to_string).collect();
	if !refused.is_empty() {
		out.push(format!(
			"These are allocation or header pages, which can't be restored one by one (restore the file instead): {}.",
			refused.join(", ")
		));
	}
	let mut per_file = std::collections::BTreeMap::<u32, usize>::new();
	for p in pages {
		*per_file.entry(p.file).or_default() += 1;
	}
	if per_file.values().any(|n| *n > 1000) {
		out.push("At most 1000 pages per file: restore the file instead.".to_owned());
	}
	if pages.iter().map(|p| p.to_string().len() + 1).sum::<usize>() > 8000 {
		out.push("Too many pages for one restore: restore the file instead.".to_owned());
	}
	out
}

/// A page SQL Server found damaged (`msdb.dbo.suspect_pages`, still to be fixed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuspectPage {
	pub page: PageId,
	/// `823`/`824` error, bad checksum or torn page.
	pub event: String,
	pub errors: u32,
	/// `yyyy-mm-dd hh:mm:ss`.
	pub last_seen: String,
}

impl RestorePlan {
	pub fn new(database: &str, steps: Vec<RestoreStep>) -> Self {
		Self {
			database: database.to_owned(),
			steps,
			relocate: Vec::new(),
			replace: false,
			recovery: Recovery::Recovery,
			stop_at: None,
			tail_log_backup: None,
			close_connections: false,
			stop_mark: None,
			keep_replication: false,
			keep_cdc: false,
			broker: Broker::Disabled,
			restricted_user: false,
			checksum: false,
			stats: Some(5),
			managed_instance: false,
			scope: RestoreScope::Database,
			online: false,
		}
	}

	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		if self.database.trim().is_empty() {
			out.push("Name the database to restore to.".to_owned());
		}
		match self.steps.first() {
			None => out.push("Choose the backup sets to restore.".to_owned()),
			Some(first) if first.kind != BackupType::Full => {
				out.push("A restore starts with a full database backup.".to_owned());
			}
			Some(_) => {}
		}
		if self
			.steps
			.iter()
			.any(|s| s.files.is_empty() || s.files.iter().any(|f| f.trim().is_empty()))
		{
			out.push("Every backup set needs its file(s).".to_owned());
		}
		if self.steps.iter().filter(|s| s.kind == BackupType::Differential).count() > 1 {
			out.push("Restore at most one differential backup (the latest).".to_owned());
		}
		if let Some(d) = self.steps.iter().position(|s| s.kind == BackupType::Differential)
			&& self.steps[..d].iter().any(|s| s.kind == BackupType::Log)
		{
			out.push("The differential backup comes before the log backups.".to_owned());
		}
		if let Some(at) = &self.stop_at {
			if point_in_time(at).is_none() {
				out.push("The point in time must be yyyy-mm-dd hh:mm:ss.".to_owned());
			}
			if !self.steps.iter().any(|s| s.kind == BackupType::Log) && self.tail_log_backup.is_none() {
				out.push("A point in time needs transaction log backups.".to_owned());
			}
		}
		out.extend(self.mark_problems());
		// Which log holds the stop point isn't known here: the script tries one after the other until the database is
		// back, so it has to come back.
		if self.stops() && self.tail_log_backup.is_some() && self.recovery != Recovery::Recovery {
			out.push("Stopping at a point with a tail-log backup needs RECOVERY.".to_owned());
		}
		if self.tail_log_backup.as_ref().is_some_and(|f| f.trim().is_empty()) {
			out.push("Name the tail-log backup file.".to_owned());
		}
		if self.keep_replication && self.recovery != Recovery::Recovery {
			out.push("Keeping replication settings needs RECOVERY.".to_owned());
		}
		if (self.keep_cdc || self.broker != Broker::Disabled) && self.recovery != Recovery::Recovery {
			out.push("Keeping change data capture and the Service Broker choices need RECOVERY.".to_owned());
		}
		out.extend(self.scope_problems());
		if self.managed_instance {
			out.extend(self.managed_instance_problems());
		}
		if let Recovery::Standby(file) = &self.recovery
			&& file.trim().is_empty()
		{
			out.push("Standby needs an undo file.".to_owned());
		}
		if self
			.relocate
			.iter()
			.any(|(l, p)| l.trim().is_empty() || p.trim().is_empty())
		{
			out.push("Every relocated file needs a new path.".to_owned());
		}
		out
	}

	/// Stops before the end of the log.
	pub const fn stops(&self) -> bool {
		self.stop_at.is_some() || self.stop_mark.is_some()
	}

	fn mark_problems(&self) -> Vec<String> {
		let Some(mark) = &self.stop_mark else {
			return Vec::new();
		};
		let mut out = Vec::new();
		let name = mark.mark.trim();
		if name.is_empty() {
			out.push("Name the marked transaction to stop at.".to_owned());
		}
		let number = name
			.get(..4)
			.filter(|p| p.eq_ignore_ascii_case("lsn:"))
			.map(|_| &name[4..]);
		if let Some(number) = number {
			if number.is_empty() || number.len() > 25 || !number.bytes().all(|b| b.is_ascii_digit()) {
				out.push("A log sequence number is written lsn: and digits.".to_owned());
			}
			if mark.after.is_some() {
				out.push("A log sequence number takes no time.".to_owned());
			}
		}
		if mark.after.as_deref().is_some_and(|t| point_in_time(t).is_none()) {
			out.push("The mark's time must be yyyy-mm-dd hh:mm:ss.".to_owned());
		}
		if self.stop_at.is_some() {
			out.push("Stop at a point in time or at a marked transaction, not both.".to_owned());
		}
		if !self.steps.iter().any(|s| s.kind == BackupType::Log) && self.tail_log_backup.is_none() {
			out.push("A marked transaction needs transaction log backups.".to_owned());
		}
		out
	}

	/// File and page restores: in place, offline (single-user), from a full backup, then every later log backup
	/// and a tail-log backup taken first. Files may move (`relocate`); pages are checked against what SQL Server
	/// refuses (control pages, more than 1000 per file, a list longer than 8000 characters).
	fn scope_problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		match &self.scope {
			RestoreScope::Database => return out,
			RestoreScope::Files(files) if files.is_empty() || files.iter().any(|f| f.trim().is_empty()) => {
				out.push("Choose the files to restore.".to_owned());
			}
			RestoreScope::Pages(pages) => out.extend(page_problems(pages)),
			RestoreScope::Files(_) => {}
		}
		if self.managed_instance {
			out.push("Managed Instance restores whole databases only.".to_owned());
		}
		match &self.tail_log_backup {
			None => out.push("A file or page restore needs a log backup of its own: name its file.".to_owned()),
			Some(tail)
				if self
					.steps
					.iter()
					.any(|s| s.files.iter().any(|f| f.trim() == tail.trim())) =>
			{
				out.push("The tail-log backup can't go into a file being restored from.".to_owned());
			}
			Some(_) => {}
		}
		if self.steps.first().is_some_and(|s| s.kind != BackupType::Full) {
			out.push("A file or page restore starts from a full backup.".to_owned());
		}
		let moved = !self.relocate.is_empty() && !matches!(self.scope, RestoreScope::Files(_));
		if moved || self.replace || self.stops() || self.recovery != Recovery::Recovery {
			out.push("File and page restores go back in place, to the latest point, with RECOVERY.".to_owned());
		}
		if self.keep_replication || self.keep_cdc || self.broker != Broker::Disabled || self.restricted_user {
			out.push("File and page restores don't take replication, broker or access options.".to_owned());
		}
		out
	}

	fn managed_instance_problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		if self.steps.len() > 1 || self.steps.iter().any(|s| !s.url) {
			out.push("On Managed Instance, restore one full backup from URL.".to_owned());
		}
		if !self.relocate.is_empty()
			|| self.replace
			|| self.stop_at.is_some()
			|| self.stop_mark.is_some()
			|| self.tail_log_backup.is_some()
			|| self.close_connections
			|| self.keep_replication
			|| self.keep_cdc
			|| self.broker != Broker::Disabled
			|| self.restricted_user
			|| self.recovery != Recovery::Recovery
		{
			out.push(
				"Managed Instance restores into a new database with no options (no relocation, overwrite, point in time, \
				 tail-log or recovery state)."
					.to_owned(),
			);
		}
		out
	}
}

#[cfg(test)]
mod restore_tests {
	use super::*;

	fn set(kind: BackupType, first: u64, last: u64, base: u64, finished: &str) -> BackupSet {
		BackupSet {
			files: vec![format!("/b/{first}.bak")],
			position: 1,
			kind,
			database: "Shop".into(),
			name: String::new(),
			started: finished.into(),
			finished: finished.into(),
			first_lsn: first.to_string(),
			last_lsn: last.to_string(),
			copy_only: false,
			server: "sql".into(),
			checkpoint_lsn: if kind == BackupType::Full {
				first.to_string()
			} else {
				String::new()
			},
			database_backup_lsn: base.to_string(),
			url: false,
			family_guid: "F1".into(),
			first_fork: "K1".into(),
			last_fork: "K1".into(),
			has_checksums: true,
			coverage: Coverage::Database,
		}
	}

	#[test]
	fn chain_picks_full_latest_diff_and_contiguous_logs() {
		let history = vec![
			set(BackupType::Full, 100, 110, 0, "2026-11-01 00:00:00"),
			set(BackupType::Log, 105, 200, 100, "2026-11-01 06:00:00"),
			set(BackupType::Differential, 150, 250, 100, "2026-11-01 12:00:00"),
			set(BackupType::Log, 200, 300, 100, "2026-11-01 13:00:00"),
			set(BackupType::Log, 300, 400, 100, "2026-11-01 14:00:00"),
			set(BackupType::Log, 500, 600, 100, "2026-11-01 16:00:00"),
		];
		let chain = restore_chain(&history, None);
		let firsts: Vec<&str> = chain.iter().map(|s| s.first_lsn.as_str()).collect();
		// Full, the differential, then logs after it until the gap at 400 → 500.
		assert_eq!(firsts, vec!["100", "150", "200", "300"]);

		let pit = restore_chain(&history, Some("2026-11-01 13:30:00"));
		let firsts: Vec<&str> = pit.iter().map(|s| s.first_lsn.as_str()).collect();
		assert_eq!(
			firsts,
			vec!["100", "150", "200", "300"],
			"the log covering 13:30 is the last one"
		);
		assert_eq!(
			restore_chain(&history, Some("2026-10-01 00:00:00")),
			Vec::<BackupSet>::new()
		);
		assert!(chain_reaches(&pit, "2026-11-01T13:30"));
		assert!(
			!chain_reaches(&chain, "2026-11-01 15:00:00"),
			"the gap stops the chain before 15:00"
		);
	}

	#[test]
	fn file_backups_are_never_the_base_of_a_database() {
		let files = |s: BackupSet| BackupSet {
			coverage: Coverage::Files,
			..s
		};
		let history = [
			set(BackupType::Full, 10, 20, 0, "2026-12-16 10:00:00"),
			set(BackupType::Differential, 22, 24, 10, "2026-12-16 10:30:00"),
			files(set(BackupType::Full, 30, 34, 10, "2026-12-16 11:00:00")),
			files(set(BackupType::Differential, 36, 38, 30, "2026-12-16 11:30:00")),
			set(BackupType::Log, 10, 40, 10, "2026-12-16 12:00:00"),
			set(BackupType::Log, 40, 50, 10, "2026-12-16 13:00:00"),
		];
		let firsts = |chain: &[BackupSet]| chain.iter().map(|s| s.first_lsn.clone()).collect::<Vec<_>>();
		assert_eq!(firsts(&restore_chain(&history, None)), ["10", "22", "10", "40"]);
		// From the file backup: its own differential, then the logs.
		assert_eq!(
			firsts(&restore_chain_from(&history, &history[2], None)),
			["30", "36", "10", "40"]
		);
	}

	#[test]
	fn chain_to_a_mark_ends_at_the_log_holding_it() {
		let history = [
			set(BackupType::Full, 10, 20, 0, "2026-12-16 10:00:00"),
			set(BackupType::Log, 10, 30, 10, "2026-12-16 11:00:00"),
			set(BackupType::Log, 30, 40, 10, "2026-12-16 12:00:00"),
			set(BackupType::Log, 40, 50, 10, "2026-12-16 13:00:00"),
		];
		let look = |lsn: &str, time: &str| {
			let mark = LogMark {
				name: "m".into(),
				description: String::new(),
				login: "sa".into(),
				lsn: lsn.into(),
				time: format!("2026-12-16T{time}"),
			};
			let chain = restore_chain_to_mark(&history, lsn);
			(chain.len(), mark_place(&history, &chain, &mark))
		};
		assert_eq!(look("25", "10:30:00.123"), (2, MarkPlace::Held));
		// The first LSN of a log backup is in it, not in the one before.
		assert_eq!(look("30", "11:30:00"), (3, MarkPlace::Held));
		assert_eq!(look("49", "12:59:00"), (4, MarkPlace::Held));
		assert_eq!(look("50", "13:30:00"), (4, MarkPlace::Tail));
		// Before the full backup finished: nothing gets there.
		assert_eq!(look("15", "09:59:00"), (0, MarkPlace::Unreachable));
		// Same numbers, but from a database dropped before this one was backed up.
		assert_eq!(look("25", "08:00:00"), (2, MarkPlace::Unreachable));
		assert_eq!(look("60", "08:00:00"), (4, MarkPlace::Unreachable));
		// A log backup is missing: it is not the tail that holds it.
		let mark = LogMark {
			name: "m".into(),
			description: String::new(),
			login: "sa".into(),
			lsn: "45".into(),
			time: "2026-12-16T12:30:00".into(),
		};
		assert_eq!(mark_place(&history, &history[..2], &mark), MarkPlace::Unreachable);
	}

	#[test]
	fn stripes_are_complete_or_named() {
		let label = |set: &str, part| MediaLabel {
			media_set: set.into(),
			part,
			parts: 3,
			..MediaLabel::default()
		};
		assert_eq!(media_problem(&[]), None);
		assert_eq!(media_problem(&[label("a", 3), label("a", 1), label("A", 2)]), None);
		assert_eq!(
			media_problem(&[label("a", 2)]),
			Some(MediaProblem::Missing {
				parts: 3,
				missing: vec![1, 3]
			})
		);
		assert_eq!(
			media_problem(&[label("a", 1), label("b", 2)]),
			Some(MediaProblem::Mixed)
		);
		assert_eq!(
			media_problem(&[label("a", 1), label("a", 1)]),
			Some(MediaProblem::Repeated(1))
		);
	}

	#[test]
	fn chain_stays_in_its_database_family_and_fork() {
		let mut other_db = set(BackupType::Log, 110, 900, 100, "2026-11-01 01:00:00");
		other_db.database = "Other".into();
		let mut old_family = set(BackupType::Log, 110, 800, 100, "2026-11-01 01:00:00");
		old_family.family_guid = "F0".into();
		// After a point-in-time restore at 150, a new fork K2 starts; the old branch's log overlaps it.
		let mut old_branch = set(BackupType::Log, 150, 250, 100, "2026-11-01 03:00:00");
		old_branch.first_fork = "K1".into();
		let mut crossing = set(BackupType::Log, 110, 150, 100, "2026-11-01 02:00:00");
		crossing.last_fork = "K2".into();
		let mut new_branch = set(BackupType::Log, 150, 300, 100, "2026-11-01 04:00:00");
		new_branch.first_fork = "K2".into();
		new_branch.last_fork = "K2".into();
		let history = vec![
			set(BackupType::Full, 100, 110, 0, "2026-11-01 00:00:00"),
			other_db,
			old_family,
			crossing,
			old_branch,
			new_branch,
		];
		let lasts: Vec<String> = restore_chain(&history, None)
			.into_iter()
			.map(|s| format!("{}:{}", s.last_lsn, s.last_fork))
			.collect();
		assert_eq!(lasts, vec!["110:K1", "150:K2", "300:K2"]);
	}

	#[test]
	fn points_in_time_are_normalised() {
		assert_eq!(
			point_in_time("2026-11-07 10:15:00").as_deref(),
			Some("2026-11-07T10:15:00")
		);
		assert_eq!(
			point_in_time("2026-11-07T10:15").as_deref(),
			Some("2026-11-07T10:15:00")
		);
		assert_eq!(point_in_time(" 2026-11-07 9:05:01.5 "), None, "hours have two digits");
		assert_eq!(
			point_in_time("2026-11-07 09:05:01.5").as_deref(),
			Some("2026-11-07T09:05:01.5")
		);
		for bad in [
			"",
			"07/11/2026 10:00",
			"2026-13-01 00:00",
			"2026-11-07 24:00",
			"2026-11-07",
			"2026-11-07 10:00:00.1234",
		] {
			assert_eq!(point_in_time(bad), None, "{bad}");
		}
	}

	fn step(kind: BackupType, position: u32) -> RestoreStep {
		RestoreStep {
			kind,
			files: vec!["/b/Shop.bak".into()],
			position,
			url: false,
			last_lsn: String::new(),
		}
	}

	#[test]
	fn a_chain_starts_with_a_full_backup() {
		let ok = RestorePlan::new(
			"Shop",
			vec![
				step(BackupType::Full, 1),
				step(BackupType::Differential, 2),
				step(BackupType::Log, 3),
			],
		);
		assert_eq!(ok.problems(), Vec::<String>::new());
		let log_first = RestorePlan::new("Shop", vec![step(BackupType::Log, 1)]);
		assert!(log_first.problems().iter().any(|p| p.contains("full")));
		let diff_late = RestorePlan::new(
			"Shop",
			vec![
				step(BackupType::Full, 1),
				step(BackupType::Log, 2),
				step(BackupType::Differential, 3),
			],
		);
		assert!(diff_late.problems().iter().any(|p| p.contains("before the log")));
		let pit = RestorePlan {
			stop_at: Some("2026-11-07 10:00:00".into()),
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1)])
		};
		assert!(pit.problems().iter().any(|p| p.contains("point in time")));
		let mark = |after: Option<&str>, name: &str| RestorePlan {
			stop_mark: Some(StopMark {
				mark: name.into(),
				before: false,
				after: after.map(str::to_owned),
			}),
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1), step(BackupType::Log, 2)])
		};
		for good in [
			mark(Some("2026-12-16T18:30:57.803"), "m1"),
			mark(None, "lsn:52000000033600034"),
		] {
			assert_eq!(good.problems(), Vec::<String>::new());
		}
		for bad in [
			mark(None, " "),
			mark(None, "lsn:x"),
			mark(Some("2026-12-16 10:00:00"), "lsn:52"),
			mark(Some("noon"), "m1"),
		] {
			assert_eq!(bad.problems().len(), 1, "{:?}", bad.stop_mark);
		}
		let standby = RestorePlan {
			recovery: Recovery::NoRecovery,
			tail_log_backup: Some("/b/tail.trn".into()),
			..mark(None, "m1")
		};
		assert_eq!(standby.problems().len(), 1, "{:?}", standby.problems());
		let cdc = RestorePlan {
			keep_cdc: true,
			recovery: Recovery::NoRecovery,
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1)])
		};
		assert_eq!(cdc.problems().len(), 1);
		let mi = RestorePlan {
			managed_instance: true,
			replace: true,
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1)])
		};
		assert_eq!(mi.problems().len(), 2, "{:?}", mi.problems());
	}

	fn health(model: &str, full: Option<i64>, log: Option<i64>) -> BackupHealth {
		BackupHealth {
			database: "Shop".into(),
			recovery_model: model.into(),
			state: "ONLINE".into(),
			read_only: false,
			standby: false,
			in_availability_group: false,
			preferred_backup_replica: true,
			log_chain_started: full.is_some(),
			log_reuse_wait: "NOTHING".into(),
			last_full: None,
			last_differential: None,
			last_log: None,
			restored: None,
			full_age_minutes: full,
			differential_age_minutes: None,
			log_age_minutes: log,
			history_readable: true,
		}
	}

	#[test]
	fn a_server_is_as_protected_as_its_report_says() {
		let e = Engine::SqlServer;
		let day = 24 * 60;
		assert_eq!(protection(&[], e), Protection::Unknown);
		// A weekly full and a log backup minutes ago: covered, the other database waited longer.
		let covered = [
			health("SIMPLE", Some(3 * day), None),
			health("FULL", Some(5 * day), Some(5)),
		];
		assert_eq!(
			protection(&covered, e),
			Protection::Covered {
				oldest_minutes: 3 * day
			}
		);
		// Fresh log backups don't cover a full that is a month old.
		let late = [health("FULL", Some(30 * day), Some(5)), health("SIMPLE", Some(3), None)];
		assert_eq!(protection(&late, e), Protection::Attention(1));
		let elsewhere = BackupHealth {
			in_availability_group: true,
			preferred_backup_replica: false,
			..health("FULL", None, None)
		};
		assert_eq!(protection(std::slice::from_ref(&elsewhere), e), Protection::Unknown);
		assert_eq!(protection(&late, Engine::AzureSqlDatabase), Protection::Automatic);
	}

	#[test]
	fn health_warnings() {
		let e = Engine::SqlServer;
		let day = 24 * 60;
		assert_eq!(health("SIMPLE", Some(3), None).warnings(e), Vec::<String>::new());
		assert_eq!(
			health("SIMPLE", None, None).warnings(e),
			vec!["Never backed up.".to_owned()]
		);
		assert_eq!(
			health("SIMPLE", Some(day * 10), None).warnings(e),
			vec!["No full or differential backup for 10 days.".to_owned()]
		);
		// A weekly full that is a few hours late is fine; a recent differential covers an older full.
		assert_eq!(
			health("SIMPLE", Some(day * 7 + 300), None).warnings(e),
			Vec::<String>::new()
		);
		let diff = BackupHealth {
			differential_age_minutes: Some(60),
			..health("SIMPLE", Some(day * 30), None)
		};
		assert_eq!(diff.warnings(e), Vec::<String>::new());
		assert!(health("FULL", Some(3), None).warnings(e)[0].contains("never been backed up"));
		let growing = BackupHealth {
			log_reuse_wait: "LOG_BACKUP".into(),
			..health("FULL", Some(3), Some(60 * 30))
		};
		assert_eq!(
			growing.warnings(e),
			vec!["No log backup for 30 hours: the log can't be truncated and keeps growing.".to_owned()]
		);
		let pseudo_simple = BackupHealth {
			log_chain_started: false,
			..health("FULL", Some(3), None)
		};
		assert!(pseudo_simple.warnings(e)[0].contains("start the log chain"));
		let restored = BackupHealth {
			restored: Some("2026-11-01 10:00:00".into()),
			..health("FULL", None, None)
		};
		assert!(restored.warnings(e)[0].contains("since it was restored"));
		// Not judged: restoring, another replica's job, Managed Instance, unreadable history.
		let restoring = BackupHealth {
			state: "RESTORING".into(),
			..health("FULL", None, None)
		};
		assert!(restoring.warnings(e).is_empty() && restoring.note(e).is_some());
		let secondary = BackupHealth {
			in_availability_group: true,
			preferred_backup_replica: false,
			..health("FULL", None, None)
		};
		assert_eq!(secondary.warnings(e), Vec::<String>::new());
		let mi = health("FULL", None, None).warnings(Engine::AzureSqlManagedInstance);
		assert_eq!(mi, Vec::<String>::new());
	}

	#[test]
	fn some_databases_skip_some_backups() {
		let h = |db: &str, model: &str, full: Option<i64>| BackupHealth {
			database: db.into(),
			..health(model, full, None)
		};
		assert_eq!(backup_skip_reason(&h("Shop", "FULL", Some(1)), BackupType::Log), None);
		assert!(backup_skip_reason(&h("Shop", "SIMPLE", Some(1)), BackupType::Log).is_some());
		assert!(backup_skip_reason(&h("Shop", "FULL", None), BackupType::Differential).is_some());
		assert!(backup_skip_reason(&h("Shop", "FULL", None), BackupType::Log).is_some());
		assert!(backup_skip_reason(&h("master", "SIMPLE", Some(1)), BackupType::Differential).is_some());
		assert_eq!(backup_skip_reason(&h("Shop", "SIMPLE", None), BackupType::Full), None);
	}

	#[test]
	fn timestamps_round_trip() {
		assert_eq!(timestamp_seconds("1970-01-01 00:00:00"), Some(0));
		assert_eq!(timestamp_seconds("2026-11-07T10:15"), Some(1_794_046_500));
		for t in [
			"2026-11-07 10:15:00",
			"2000-02-29 23:59:59",
			"1999-12-31 00:00:01",
			"2100-03-01 12:00:00",
		] {
			assert_eq!(format_timestamp(timestamp_seconds(t).expect("valid")), t);
		}
		assert_eq!(timestamp_seconds("nope"), None);
	}

	#[test]
	fn sub_day_schedules_run_all_day() {
		let s = |recurrence, start| BackupSchedule {
			job_name: "j".into(),
			folder: "/b".into(),
			recurrence,
			start,
			keep_days: None,
		};
		assert_eq!(s(Recurrence::EveryMinutes(15), (14, 30)).first_run_minute(), 0);
		assert_eq!(s(Recurrence::EveryHours(6), (13, 0)).first_run_minute(), 60);
		assert_eq!(s(Recurrence::Daily, (1, 30)).first_run_minute(), 90);
		let log = BackupPlan {
			kind: BackupType::Log,
			copy_only: true,
			..BackupPlan::full("Shop", "/b")
		};
		assert!(s(Recurrence::Daily, (1, 0)).problems(&[log])[0].contains("copy-only"));
		let token = BackupPlan::full("Sh$(op)", "/b");
		assert!(s(Recurrence::Daily, (1, 0)).problems(&[token])[0].contains("token"));
		let partial = BackupPlan {
			scope: BackupScope::Partial {
				read_only_filegroups: vec![],
			},
			..BackupPlan::full("Shop", "/b")
		};
		let keep = BackupSchedule {
			keep_days: Some(7),
			..s(Recurrence::Daily, (1, 0))
		};
		assert!(keep.problems(&[partial])[0].contains("whole-database"));
	}

	#[test]
	fn editions_limit_compression_and_encryption() {
		let plan = BackupPlan {
			compression: Compression::On,
			..BackupPlan::full("Shop", "/b/x.bak")
		};
		assert_eq!(plan.edition_problems("Express Edition (64-bit)").len(), 1);
		assert_eq!(
			plan.edition_problems("Developer Edition (64-bit)"),
			Vec::<String>::new()
		);
		assert_eq!(
			BackupPlan::full("Shop", "/b").edition_problems("Web Edition (64-bit)"),
			Vec::<String>::new()
		);
	}

	#[test]
	fn file_and_page_restores_need_their_log_backup() {
		assert_eq!(
			PageId::parse_list(" 1:57, 3:202 ").expect("pages"),
			vec![PageId { file: 1, page: 57 }, PageId { file: 3, page: 202 }]
		);
		assert_eq!(PageId::parse_list("1:57, x"), None);
		let steps = vec![step(BackupType::Full, 1), step(BackupType::Log, 2)];
		let pages = RestorePlan {
			scope: RestoreScope::Pages(vec![PageId { file: 1, page: 57 }]),
			..RestorePlan::new("Shop", steps.clone())
		};
		assert!(pages.problems()[0].contains("log backup of its own"));
		let ok = RestorePlan {
			tail_log_backup: Some("/b/t.trn".into()),
			..pages
		};
		assert_eq!(ok.problems(), Vec::<String>::new());
		let files = RestorePlan {
			scope: RestoreScope::Files(vec![]),
			tail_log_backup: Some("/b/t.trn".into()),
			stop_at: Some("2026-11-07 10:00:00".into()),
			..RestorePlan::new("Shop", steps)
		};
		assert_eq!(files.problems().len(), 2, "{:?}", files.problems());
		let control = RestorePlan {
			scope: RestoreScope::Pages(vec![
				PageId { file: 1, page: 9 },
				PageId { file: 2, page: 8088 },
				PageId { file: 1, page: 57 },
			]),
			tail_log_backup: Some("/b/Shop.bak".into()),
			..RestorePlan::new("Shop", vec![step(BackupType::Full, 1)])
		};
		let problems = control.problems();
		assert!(problems[0].contains("1:9, 2:8088"), "{problems:?}");
		assert!(problems[1].contains("file being restored from"), "{problems:?}");
		let too_many = page_problems(
			&(1..=1001)
				.map(|page| PageId {
					file: 3,
					page: page + 100,
				})
				.collect::<Vec<_>>(),
		);
		assert!(
			too_many.iter().any(|p| p.contains("1000 pages per file")),
			"{too_many:?}"
		);
	}

	#[test]
	fn s3_needs_2022() {
		let plan = BackupPlan {
			destination: Destination::Url(vec!["s3://minio:9000/b/x.bak".into()]),
			..BackupPlan::full("Shop", "x")
		};
		assert_eq!(plan.version_problems(Engine::SqlServer, 15).len(), 1);
		assert_eq!(plan.version_problems(Engine::SqlServer, 16), Vec::<String>::new());
		assert_eq!(plan.version_problems(Engine::AzureSqlManagedInstance, 16).len(), 1);
	}
}
