-- name: backup.records
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: SELECT on msdb.dbo.backupset / backupmediafamily (granted to public in msdb by default)
-- params: @database sysname (NULL = every database), @days int (sets finished in the last @days days)
-- result: newest first, at most 2000 sets: type (D/I/L/F/G/P/Q), name, description, database_name, started, finished,
--         backup_size, compressed_size (bytes), user_name, is_copy_only, has_backup_checksums, is_damaged, encrypted,
--         recovery_model, server_name, files ('|'-separated, stripe order, mirrors left out)
-- notes: TOP before the per-set file lookup; filtered and ordered on the indexed backup_finish_date (backupsetDate)
--        so a short window stops early; OPTION (RECOMPILE) lets @database use backupsetDatabaseName instead.
--        `encrypted` is backup encryption (not TDE). '|' separates files (legal but practically unused in paths;
--        FOR XML can't carry control characters and STRING_AGG needs 2017).
SET LOCK_TIMEOUT 5000;
WITH s AS (
	SELECT TOP (2000)
		b.backup_set_id,
		b.media_set_id,
		b.type COLLATE DATABASE_DEFAULT AS type,
		b.name COLLATE DATABASE_DEFAULT AS name,
		b.description COLLATE DATABASE_DEFAULT AS description,
		b.database_name COLLATE DATABASE_DEFAULT AS database_name,
		CONVERT(nvarchar(30), b.backup_start_date, 120) AS started,
		CONVERT(nvarchar(30), b.backup_finish_date, 120) AS finished,
		CAST(b.backup_size AS bigint) AS backup_size,
		CAST(ISNULL(b.compressed_backup_size, b.backup_size) AS bigint) AS compressed_size,
		b.user_name COLLATE DATABASE_DEFAULT AS user_name,
		b.is_copy_only,
		b.has_backup_checksums,
		b.is_damaged,
		CAST(IIF(b.key_algorithm IS NULL, 0, 1) AS bit) AS encrypted,
		b.recovery_model COLLATE DATABASE_DEFAULT AS recovery_model,
		b.server_name COLLATE DATABASE_DEFAULT AS server_name
	FROM msdb.dbo.backupset AS b
	WHERE (@database IS NULL OR b.database_name = @database)
		AND b.backup_finish_date >= DATEADD(day, -@days, GETDATE())
	ORDER BY b.backup_finish_date DESC, b.backup_set_id DESC
)
SELECT
	s.type, s.name, s.description, s.database_name, s.started, s.finished, s.backup_size, s.compressed_size,
	s.user_name, s.is_copy_only, s.has_backup_checksums, s.is_damaged, s.encrypted, s.recovery_model, s.server_name,
	STUFF((
		SELECT N'|' + f.physical_device_name
		FROM msdb.dbo.backupmediafamily AS f
		WHERE f.media_set_id = s.media_set_id AND f.mirror = 0
		ORDER BY f.family_sequence_number
		FOR XML PATH(''), TYPE
	).value('.', 'nvarchar(max)'), 1, 1, N'') AS files
FROM s
ORDER BY s.finished DESC, s.backup_set_id DESC
OPTION (RECOMPILE);
