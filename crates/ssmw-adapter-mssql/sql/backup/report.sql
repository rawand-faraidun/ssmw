-- name: backup.report
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: VIEW ANY DATABASE (default for public); SELECT on msdb.dbo.backupset / backupmediafamily /
--              restorehistory (public in msdb by default). Without it the databases are still listed and
--              history_readable is 0.
-- params: none
-- result: one row per database except tempdb and snapshots: database_name, recovery_model, state, is_read_only,
--         is_in_standby, in_availability_group, preferred_backup_replica, log_chain_started, log_reuse_wait,
--         last_full, last_differential, last_log (server local time, NULL when none), restored (last restore over
--         it), full_age_minutes, differential_age_minutes, log_age_minutes (elapsed, in UTC), history_readable.
-- notes:
--   * One pass over msdb history into a table variable (a CTE joined three times would be evaluated three times).
--   * Only backups of the current database count: same family_guid (a database dropped and recreated with the same
--     name gets a new one) and finished after the last restore over it (a restore imports the source's history).
--   * Partial backups count as full / differential; damaged sets, copy-only log backups and backups to NUL don't.
--   * Ages use backupset.time_zone (15-minute steps, 127 = unknown → this server's offset) so DST and history
--     from other time zones don't skew them.
SET LOCK_TIMEOUT 5000;
DECLARE @readable bit = ISNULL(HAS_PERMS_BY_NAME(N'msdb.dbo.backupset', N'OBJECT', N'SELECT'), 0)
	& ISNULL(HAS_PERMS_BY_NAME(N'msdb.dbo.restorehistory', N'OBJECT', N'SELECT'), 0);
DECLARE @tz int = DATEPART(tzoffset, SYSDATETIMEOFFSET()) / 15;
DECLARE @last TABLE (
	database_name nvarchar(128) NOT NULL,
	family_guid uniqueidentifier NULL,
	last_full datetime NULL,
	last_diff datetime NULL,
	last_log datetime NULL,
	full_utc datetime NULL,
	diff_utc datetime NULL,
	log_utc datetime NULL
);
DECLARE @restored TABLE (database_name nvarchar(128) NOT NULL, restored datetime NULL);
IF @readable = 1
BEGIN
	INSERT @last
	SELECT
		b.database_name,
		b.family_guid,
		MAX(IIF(b.type IN ('D', 'P'), b.backup_finish_date, NULL)),
		MAX(IIF(b.type IN ('I', 'Q'), b.backup_finish_date, NULL)),
		MAX(IIF(b.type = 'L' AND b.is_copy_only = 0, b.backup_finish_date, NULL)),
		MAX(IIF(b.type IN ('D', 'P'), u.finished_utc, NULL)),
		MAX(IIF(b.type IN ('I', 'Q'), u.finished_utc, NULL)),
		MAX(IIF(b.type = 'L' AND b.is_copy_only = 0, u.finished_utc, NULL))
	FROM msdb.dbo.backupset AS b
	CROSS APPLY (
		SELECT DATEADD(minute, -15 * IIF(b.time_zone BETWEEN -48 AND 48, b.time_zone, @tz), b.backup_finish_date)
			AS finished_utc
	) AS u
	WHERE b.type IN ('D', 'I', 'L', 'P', 'Q')
		AND b.is_damaged = 0
		AND NOT EXISTS (
			SELECT 1
			FROM msdb.dbo.backupmediafamily AS f
			WHERE f.media_set_id = b.media_set_id AND f.physical_device_name IN (N'NUL', N'/dev/null')
		)
	GROUP BY b.database_name, b.family_guid;
	INSERT @restored
	SELECT r.destination_database_name, MAX(r.restore_date)
	FROM msdb.dbo.restorehistory AS r
	GROUP BY r.destination_database_name;
END;
SELECT
	d.name COLLATE DATABASE_DEFAULT AS database_name,
	d.recovery_model_desc COLLATE DATABASE_DEFAULT AS recovery_model,
	d.state_desc COLLATE DATABASE_DEFAULT AS state,
	d.is_read_only,
	d.is_in_standby,
	CAST(IIF(d.replica_id IS NULL, 0, 1) AS bit) AS in_availability_group,
	CAST(ISNULL(sys.fn_hadr_backup_is_preferred_replica(d.name), 1) AS bit) AS preferred_backup_replica,
	CAST(IIF(rs.last_log_backup_lsn IS NULL, 0, 1) AS bit) AS log_chain_started,
	d.log_reuse_wait_desc COLLATE DATABASE_DEFAULT AS log_reuse_wait,
	CONVERT(nvarchar(30), IIF(rr.restored IS NULL OR l.last_full > rr.restored, l.last_full, NULL), 120) AS last_full,
	CONVERT(nvarchar(30), IIF(rr.restored IS NULL OR l.last_diff > rr.restored, l.last_diff, NULL), 120)
		AS last_differential,
	CONVERT(nvarchar(30), IIF(rr.restored IS NULL OR l.last_log > rr.restored, l.last_log, NULL), 120) AS last_log,
	CONVERT(nvarchar(30), rr.restored, 120) AS restored,
	DATEDIFF(minute, IIF(rr.restored IS NULL OR l.last_full > rr.restored, l.full_utc, NULL), SYSUTCDATETIME())
		AS full_age_minutes,
	DATEDIFF(minute, IIF(rr.restored IS NULL OR l.last_diff > rr.restored, l.diff_utc, NULL), SYSUTCDATETIME())
		AS differential_age_minutes,
	DATEDIFF(minute, IIF(rr.restored IS NULL OR l.last_log > rr.restored, l.log_utc, NULL), SYSUTCDATETIME())
		AS log_age_minutes,
	@readable AS history_readable
FROM sys.databases AS d
LEFT JOIN sys.database_recovery_status AS rs ON rs.database_id = d.database_id
OUTER APPLY (
	SELECT MAX(x.restored) AS restored FROM @restored AS x WHERE x.database_name = d.name COLLATE DATABASE_DEFAULT
) AS rr
OUTER APPLY (
	SELECT
		MAX(x.last_full) AS last_full,
		MAX(x.last_diff) AS last_diff,
		MAX(x.last_log) AS last_log,
		MAX(x.full_utc) AS full_utc,
		MAX(x.diff_utc) AS diff_utc,
		MAX(x.log_utc) AS log_utc
	FROM @last AS x
	WHERE x.database_name = d.name COLLATE DATABASE_DEFAULT
		AND (rs.family_guid IS NULL OR x.family_guid = rs.family_guid)
) AS l
WHERE d.database_id <> 2 AND d.source_database_id IS NULL
ORDER BY d.name;
