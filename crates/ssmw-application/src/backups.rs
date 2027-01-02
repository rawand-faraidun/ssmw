//! Backup & restore: history, what is on backup media, running operations, and the credentials and certificates
//! backups need. The backups and restores themselves run as scripts in query windows; everything here is for
//! operators and admins.

use std::sync::Arc;

use ssmw_domain::backup::{
	BackupActivity, BackupEncryptor, BackupFile, BackupHealth, BackupRecord, BackupSet, LogMark, MediaLabel, StopOutcome,
	SuspectPage,
};
use ssmw_domain::credential::{BackupCredential, CertificateBackup, NewCredential, PrivateKey};
use ssmw_domain::identity::Permission;

use crate::audit::TARGET as AUDIT;
use crate::connections::ConnectionId;
use crate::paths::{check_media, check_path};
use crate::ports::BackupCatalog;
use crate::scope::{CallScope, HEAVY, QUICK, audit_outcome};
use crate::{Error, Result};

pub struct Backups {
	catalog: Arc<dyn BackupCatalog>,
}

impl std::fmt::Debug for Backups {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Backups")
	}
}

impl Backups {
	pub fn new(catalog: Arc<dyn BackupCatalog>) -> Self {
		Self { catalog }
	}

	/// Backup history of a database (Restore dialog).
	pub async fn history(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<Vec<BackupSet>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(HEAVY, self.catalog.backup_history(&mut *session, database))
			.await
	}

	/// Damaged pages of a database (Restore dialog, page restore).
	pub async fn suspect_pages(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<Vec<SuspectPage>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(QUICK, self.catalog.suspect_pages(&mut *session, database))
			.await
	}

	/// The files of a database (Back Up dialog, some files or filegroups).
	pub async fn database_files(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<ssmw_domain::backup::DatabaseFiles> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(QUICK, self.catalog.database_files(&mut *session, database))
			.await
	}

	/// Marked transactions of a database (Restore dialog, stop at a mark).
	pub async fn marks(&self, scope: &CallScope<'_>, connection: ConnectionId, database: &str) -> Result<Vec<LogMark>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.catalog.log_marks(&mut *session, database)).await
	}

	/// What each backup file says about its media set (Restore dialog: are all stripes there?).
	pub async fn labels(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		files: &[String],
		url: bool,
	) -> Result<Vec<MediaLabel>> {
		scope.require(Permission::Operate)?;
		check_media(files, url)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(HEAVY, self.catalog.media_labels(&mut *session, files, url))
			.await
	}

	/// Backups and restores running on the server now (Backup History tab).
	pub async fn operations(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<BackupActivity> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.catalog.backup_operations(&mut *session)).await
	}

	/// Stops a running backup or restore (audited).
	pub async fn stop_operation(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		session_id: i32,
		started: &str,
	) -> Result<StopOutcome> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		let stop = self.catalog.stop_backup_operation(&mut *session, session_id, started);
		let stopped = scope.run(QUICK, stop).await?;
		tracing::info!(target: AUDIT, user = scope.user(), session_id, outcome = ?stopped, "backup or restore stop");
		Ok(stopped)
	}

	/// Credentials for backups to URL (Back Up dialog).
	pub async fn credentials(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Vec<BackupCredential>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.catalog.backup_credentials(&mut *session)).await
	}

	/// Creates or replaces a credential for backups to URL (audited, without the secret).
	pub async fn create_credential(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		credential: &NewCredential,
	) -> Result<()> {
		scope.require(Permission::Operate)?;
		let audit = |error: Option<&Error>| {
			audit_outcome(
				"backup credential saved",
				scope.workspace,
				connection,
				&credential.name,
				error,
			);
		};
		let problems = credential.problems();
		if !problems.is_empty() {
			let err = Error::Invalid(problems.join(" "));
			audit(Some(&err));
			return Err(err);
		}
		let mut session = scope.session(connection, Permission::Operate).await?;
		let result = scope
			.run(QUICK, self.catalog.create_credential(&mut *session, credential))
			.await;
		audit(result.as_ref().err());
		result
	}

	/// Backs up a certificate and its private key to files on the SQL Server machine (audited).
	pub async fn backup_certificate(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		backup: &CertificateBackup,
	) -> Result<()> {
		scope.require(Permission::Operate)?;
		let checked = if backup.problems().is_empty() {
			check_path(&backup.file, false).and_then(|()| {
				if backup.private_key == PrivateKey::Absent {
					Ok(())
				} else {
					check_path(&backup.private_key_file, false)
				}
			})
		} else {
			Err(Error::Invalid(backup.problems().join(" ")))
		};
		if let Err(err) = checked {
			audit_outcome(
				"certificate backed up",
				scope.workspace,
				connection,
				&backup.certificate,
				Some(&err),
			);
			return Err(err);
		}
		let mut session = scope.session(connection, Permission::Operate).await?;
		let result = scope
			.run(QUICK, self.catalog.backup_certificate(&mut *session, backup))
			.await;
		let what = format!(
			"{} to {} and {}",
			backup.certificate, backup.file, backup.private_key_file
		);
		audit_outcome(
			"certificate backed up",
			scope.workspace,
			connection,
			&what,
			result.as_ref().err(),
		);
		result
	}

	/// Certificates and keys that can encrypt backups (Back Up dialog).
	pub async fn encryptors(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Vec<BackupEncryptor>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(QUICK, self.catalog.backup_encryptors(&mut *session)).await
	}

	/// The last backups of every database (Backup History tab).
	pub async fn report(&self, scope: &CallScope<'_>, connection: ConnectionId) -> Result<Vec<BackupHealth>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope.run(HEAVY, self.catalog.backup_report(&mut *session)).await
	}

	/// Backup sets of the last `days` days (1 to 3650), of one database or all.
	pub async fn records(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: Option<&str>,
		days: u32,
	) -> Result<Vec<BackupRecord>> {
		let mut session = scope.session(connection, Permission::Operate).await?;
		let records = self
			.catalog
			.backup_records(&mut *session, database, days.clamp(1, 3650));
		scope.run(HEAVY, records).await
	}

	/// Backup sets on backup media (Restore dialog, "from device").
	pub async fn sets(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		files: &[String],
		url: bool,
	) -> Result<Vec<BackupSet>> {
		scope.require(Permission::Operate)?;
		check_media(files, url)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(HEAVY, self.catalog.backup_sets(&mut *session, files, url))
			.await
	}

	/// Database files inside a backup set (Restore dialog, relocation).
	pub async fn files(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		files: &[String],
		url: bool,
		position: u32,
	) -> Result<Vec<BackupFile>> {
		scope.require(Permission::Operate)?;
		check_media(files, url)?;
		let mut session = scope.session(connection, Permission::Operate).await?;
		scope
			.run(HEAVY, self.catalog.backup_files(&mut *session, files, url, position))
			.await
	}
}
