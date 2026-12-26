-- name: backup.history
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: SELECT on msdb.dbo.backupset / backupmediafamily (db_datareader in msdb, or sysadmin)
-- params: @database sysname
-- result: newest first, every set (of the database, files or filegroups, and the log) since the third newest non-copy-only full backup, so points in time over the last
--         three full cycles can be restored (at most 5000; no lower bound when there is no such full): position, type (D/I/L…), name, database_name, started, finished, first_lsn, last_lsn,
--         checkpoint_lsn, database_backup_lsn, differential_base_lsn (NULL unless a differential with one base), is_copy_only, server_name, family_guid, first_fork, last_fork,
--         has_backup_checksums, files ('|'-separated, in stripe order, mirrors left out), is_url.
--         Sets written to a virtual device (third-party backup tools) can't be restored by path and are left out.
-- notes: anchoring on the base full keeps it in range on busy servers (frequent log backups); TOP is applied
--        before the per-set file lookups so they run for the returned rows only.
SET LOCK_TIMEOUT 5000;
DECLARE @base int = (
	SELECT MIN(f.backup_set_id)
	FROM (
		SELECT TOP (3) b.backup_set_id
		FROM msdb.dbo.backupset AS b
		WHERE b.database_name = @database AND b.type = 'D' AND b.is_copy_only = 0
		ORDER BY b.backup_set_id DESC
	) AS f
);
WITH s AS (
	SELECT TOP (5000)
		b.backup_set_id,
		b.media_set_id,
		b.position,
		b.type COLLATE DATABASE_DEFAULT AS type,
		b.name COLLATE DATABASE_DEFAULT AS name,
		b.database_name COLLATE DATABASE_DEFAULT AS database_name,
		CONVERT(nvarchar(30), b.backup_start_date, 120) AS started,
		CONVERT(nvarchar(30), b.backup_finish_date, 120) AS finished,
		CAST(b.first_lsn AS nvarchar(30)) AS first_lsn,
		CAST(b.last_lsn AS nvarchar(30)) AS last_lsn,
		CAST(b.checkpoint_lsn AS nvarchar(30)) AS checkpoint_lsn,
		CAST(b.database_backup_lsn AS nvarchar(30)) AS database_backup_lsn,
		CAST(b.differential_base_lsn AS nvarchar(30)) AS differential_base_lsn,
		b.is_copy_only,
		b.server_name COLLATE DATABASE_DEFAULT AS server_name,
		CAST(b.family_guid AS nvarchar(36)) AS family_guid,
		CAST(b.first_recovery_fork_guid AS nvarchar(36)) AS first_fork,
		CAST(b.last_recovery_fork_guid AS nvarchar(36)) AS last_fork,
		b.has_backup_checksums
	FROM msdb.dbo.backupset AS b
	WHERE b.database_name = @database AND b.backup_set_id >= ISNULL(@base, 0)
	ORDER BY b.backup_set_id DESC
)
SELECT
	s.position, s.type, s.name, s.database_name, s.started, s.finished, s.first_lsn, s.last_lsn, s.checkpoint_lsn,
	s.database_backup_lsn, s.differential_base_lsn, s.is_copy_only, s.server_name, s.family_guid, s.first_fork, s.last_fork,
	s.has_backup_checksums, m.files, m.is_url
FROM s
CROSS APPLY (
	SELECT
		STUFF((
			SELECT N'|' + f.physical_device_name
			FROM msdb.dbo.backupmediafamily AS f
			WHERE f.media_set_id = s.media_set_id AND f.mirror = 0
			ORDER BY f.family_sequence_number
			FOR XML PATH(''), TYPE
		).value('.', 'nvarchar(max)'), 1, 1, N'') AS files,
		CAST(IIF(EXISTS (
			SELECT 1 FROM msdb.dbo.backupmediafamily AS f WHERE f.media_set_id = s.media_set_id AND f.device_type = 9
		), 1, 0) AS bit) AS is_url
) AS m
WHERE NOT EXISTS (
	SELECT 1 FROM msdb.dbo.backupmediafamily AS f WHERE f.media_set_id = s.media_set_id AND f.device_type = 7
)
ORDER BY s.backup_set_id DESC;
