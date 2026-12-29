# Backup and restore

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/backup-dark.webp">
  <img src="../images/backup-light.webp" alt="The backup page with its options">
</picture>

## Back up a database

Right-click a database in Object Explorer → **Back Up…**. The dialog is a tab with SSMS's options:

- **General**: Full, Differential or Transaction Log; copy-only; backup set name and description.
- **Backup component** (full and differential): the whole database, chosen files and filegroups (ticking a filegroup
  takes its files along), or the read-write filegroups (a partial backup, plus any read-only filegroups you tick).
  The dialog checks what SQL Server would refuse: offline files, the memory-optimized filegroup without the primary
  one (ticking either ticks both), and read-write files on their own under the simple recovery model (take a partial
  backup there). A backup of some files that isn't copy-only becomes a base of later differential backups of the
  whole database too.
- **Destination**: one or more files on the SQL Server machine (several stripe the backup; **Browse…** picks the
  folder in a server file browser), or URLs (Azure Blob /
  S3-compatible, with a matching credential on the server). The default file is in the server's backup folder,
  named `<database>_<TYPE>_<date>_<time>.bak` (`.trn` for logs).
- **Media**: append, overwrite, or format a new media set; expiry in days.
- **Reliability**: verify when finished (`RESTORE VERIFYONLY`), checksum (unticked uses the server's
  `backup checksum default`), continue on error.
- **Transaction log**: tail-log backup (leaves the database restoring; runs from `master`), `NO_TRUNCATE`.
- **Compression** (server default / on / off) and **encryption** (AES 128/192/256, Triple DES) with a certificate
  or EKM asymmetric key in `master`, picked from a list (with each certificate's expiry; typed by name when you
  can't see them). An encrypted backup needs a new media set. **Back up this certificate…** writes `<name>_<date>.cer` and
  `.pvk` (its private key, encrypted with a password you give; a key protected by its own password asks for that
  too) to the backup folder: without them the backup can't be restored on another server. Not on Managed Instance.
  Backups to S3 need SQL Server 2022 or later.
- **Credentials for URL backups**: for each container or bucket the dialog shows whether the server has its
  credential; if not, paste the shared access signature (Azure) or the access key ID and secret key (S3) and
  **Create credential**. These secrets and the certificate password go straight to the server — never into a query
  window, so they aren't kept in drafts or history.
- **Advanced**: progress interval (`STATS`), block size, buffer count, max transfer size.

Problems are listed as you go (e.g. an encrypted backup needs a new media set). On Azure SQL Managed Instance only
copy-only full backups to URL are possible; Azure SQL Database backs itself up, so the menu items are hidden there. **Script** opens the T-SQL in a query
window; **Back Up** runs it there, so progress (`10 percent processed…`) and the result appear on its Messages tab.
The first **Back Up** or **Restore** asks the browser for permission to notify: then any query window whose run takes
over 10 seconds tells you when it finishes while SSMW is in the background (browsers allow this over HTTPS or on
localhost).

## Scheduled backups

Both backup tabs have **Schedule as a SQL Server Agent job**: a job name, how often (every day or chosen weekdays
at a time, or every few hours / minutes all day — the start time only sets the phase, so log backups every 15
minutes really run every 15 minutes), and **Script job** or **Create job** (runs the script in a query window).
Each run writes a new `<database>_<TYPE>_<job tag>_<yyyyMMdd_HHmmssfff>.bak` (`.trn`) — the tag is a short hash of the
job's name, and the time is UTC, so names never repeat when daylight saving time ends — with the dialog's options (copy-only, compression, checksum, verify, encryption).
Several databases get one step each; every step runs even if an earlier one failed, and a last step fails the job
if any backup did, so the job history and alerts show it. In an availability group, each step only backs up on the
replica the group prefers for backups. The job is created in one transaction (all or nothing), owned by `sa` when a
sysadmin creates it. Scheduled log backups can't be copy-only or `NO_TRUNCATE` (the log would never shrink), and
names can't contain `$(` (Agent reads it as a token). SQL Server Express has no Agent; the card says so, and it
warns when Agent isn't running (so is the Job Activity Monitor).

**Delete old backup files**, with a number of days, makes each step, after a backup (and verify) that succeeded, delete the job's own
older files of that database, so that any moment of those days can still be restored. What stays: the newest full
backup of the database that finished before then and whose files are all still on disk, any full backup a
differential or log backup of those days is based on (after a restore), and everything after. Only files in this
server's backup history in `msdb` with exactly this job's names (its tag and backup type, copy-only or not) are
deleted, through `xp_delete_file`, which checks that each file is a backup; times are compared in UTC. The job must be
owned by a sysadmin (the script refuses otherwise). Without such a full backup in the history — for example log
backups on a secondary replica while full backups run elsewhere, or history cleaned up after fewer days — nothing is
deleted, and the job history says so. Not for backups to URL (use the storage's lifecycle rules there), nor for
backups of some files or filegroups.

## Several databases at once

Right-click the **Databases** folder → **Back Up Databases…**: tick databases (or **All user databases** /
**System databases**), pick the type, a folder (**Browse…**), compression, copy-only, checksum and verify. Each
database gets `<database>_<TYPE>_<date>_<time>.bak` (`.trn` for logs) in its own batch, so one failure doesn't stop
the rest. Databases that can't take the chosen type are skipped and say why (simple recovery for log backups, no
full backup yet for differential and log, `master` takes full backups only).

## Restore a database

Right-click a database → **Restore…** (its backup history from `msdb`), or the **Databases** folder → **Restore
Database…** (backup files on the SQL Server machine, one per line for a striped backup; **Browse…** finds them in a
server file browser that shows what the SQL Server service account can see) → **Read backup sets**. If the backup is
split over several files and one is missing, or files of two backups are mixed, the dialog says so.

With a [folder that both reach](hosting.md#backup-shares), **Upload…** sends a backup file from your computer. It goes on by
itself after a lost connection; if it gave up, or you closed the window, choose the same file again within a day to go on
where it stopped. **Cancel upload** deletes what arrived.

- The **backup sets** to restore are preselected like SSMS: the newest full backup, the newest differential based
  on it, then the unbroken chain of log backups — only of that database and its family, following recovery forks
  after an earlier point-in-time restore. History covers the last three full backups. Give a **point in time**
  (`yyyy-mm-dd hh:mm:ss`, or drag the **timeline** from the oldest full backup to the newest log backup — a tick per
  backup set) to stop there (`STOPAT`); if no log backup reaches it, the dialog says so. Untick sets to
  leave them out. Backups made through third-party tools (virtual devices) aren't listed.
- **Restore up to → A marked transaction** stops at (or just before) a `BEGIN TRANSACTION … WITH MARK`. The marks this
  server remembers are listed; for backups from another server, type the name (or `lsn:` and the number) and, if the
  name was used more than once, a time. Log backups are tried one after the other until one holds the stop point; if
  none does, the script ends with an error that says so and the database is left restoring, so you can add the missing
  log backup.
- **What to restore**: the whole database, or — in place, into the database the backups came from, up to now —
  chosen **files** (data files only; they may move to a new path, e.g. after losing a disk) or **pages**
  (`file:page, …`; **Load damaged pages** reads `msdb.dbo.suspect_pages`; allocation and header pages, more than 1000
  pages of a file, or very long lists are refused — restore the file instead). The database must use the FULL or
  BULK_LOGGED recovery model and is offline (single-user) meanwhile: a tail-log backup is taken first (copy-only, so
  your log backup chain stays as it was), then the files or pages come from the full backup, the differential and
  every log backup are applied, and the tail is restored `WITH RECOVERY`. If a step fails, the script stops and says
  what state the database is in. Every log backup up to the newest must be chosen; the script checks again before it
  changes anything.
  - They can start from any full backup that holds the files: tick a backup of **files**, filegroups or a partial
    backup in the list, and its own differential and the log backups after it are chosen.
  - **Keep the database online** (Enterprise and Developer; not for files of the PRIMARY filegroup) restores while
    others keep working: only the files or pages being restored can't be read. Pause scheduled log backups until it is
    done — one taken in between has to be restored too, and the script says so.
  - **Find damaged pages** opens a `DBCC CHECKDB` script for you to run; it reads the whole database. Pages that can't
    be read or have a wrong checksum are then listed by **Load damaged pages**.
- **Target**: the database to restore into. A new name restores a copy, and the **Restore as** column moves its
  files to new names in the server's data and log folders (edit them freely).
- **Options**: overwrite (`WITH REPLACE`), close existing connections (single-user during the restore), tail-log
  backup first (when restoring over the database the backups came from: it is taken first, in single-user mode, and
  restored last, so nothing written since the last log backup is lost; if it fails the restore doesn't start), verify
  checksums (only when every chosen set has them), and the recovery state (`RECOVERY`, `NORECOVERY`, `STANDBY` with an
  undo file). **Ask before restoring each backup set** runs the script a step at a time: a bar in the query window
  names the next step, with **Continue** and **Stop here**. Under **Advanced**: keep replication settings or change
  data capture, let only owners and administrators in, and what happens to Service Broker. On Managed Instance a
  restore is one full backup from URL with no options.
- **Verify backup media** runs `RESTORE VERIFYONLY` of the chosen sets (with `CHECKSUM` when they have checksums)
  in a query window; nothing is restored.
- **Open as script** opens the T-SQL; **Restore** (asks first on a production server) runs it from `master` in a query
  window, with progress on its Messages tab.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/restore-dark.webp">
  <img src="../images/restore-light.webp" alt="The restore page: backup sets, the timeline and the target">
</picture>

## Backup history

Right-click a database or the **Databases** folder → **Backup History…** (operators and admins):

- **Running now**: every backup and restore running on the server — from SSMW windows, Agent jobs or other tools —
  with its target database, percent done and time left (\"preparing\" while files are created, \"finishing\" during a
  restore's recovery), refreshed every few seconds while the tab is in front, so a reload doesn't lose track of a long
  restore. Reading or verifying a backup shows too. **Stop** ends one (`KILL`, only if that same request is still
  running; needs `ALTER ANY CONNECTION`, and system sessions can't be stopped): a stopped restore leaves its database
  restoring (after `WITH REPLACE` the old database is already gone), a stopped backup `WITH INIT` leaves an empty file,
  and the whole session running it ends. Without `VIEW SERVER STATE` other sessions can't be seen; the tab says so.
- **Databases**: every database's recovery model and last full, differential and log backup, with what needs
  attention: never backed up (or not since it was restored), no full or differential backup for more than 8 days,
  and — in the full or bulk-logged recovery model — no full backup yet to start the log chain, or no log backup for
  more than 24 hours (saying whether the log is waiting on one and keeps growing). Only backups of the database as it
  is now count: not those of an earlier database with the same name, not damaged sets, copy-only log backups or
  backups to `NUL`. Databases that are offline, restoring or in standby, whose availability group prefers backups on
  another replica, or on Managed Instance (backed up automatically) aren't judged. Click a row to show only its
  backup sets.
- **Backup sets** of the last 7, 30, 90 or 365 days: finish time (start time on hover), type, name, size (compressed
  and original), who ran it, flags (copy-only, checksum, encrypted, compressed, damaged) and files. **Restore…**
  opens the Restore dialog for that database.
- **Delete history** older than a date (`sp_delete_backuphistory`, a week at a time so backups aren't blocked for
  long) or all history of the selected database (`sp_delete_database_backuphistory`, which also removes earlier
  databases of that name), with **Script** or **Delete** in a query window. It needs `sysadmin` and only removes
  records from `msdb`, never backup files.

## Backup files to and from your computer

When the administrator has set up a backup share (`SSMW_BACKUP_SHARES`, see [Backup shares](hosting.md#backup-shares)):

- **Restore Database… → Upload…** sends a backup file from your computer into the share, with progress, then
  reads its backup sets. A file of the same name already there is never replaced.
- In the server file browser, a file inside the share has a **Download** button.
