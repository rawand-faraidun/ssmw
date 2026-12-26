-- name: backup.database_files
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: public in the database (sys.database_files, sys.filegroups)
-- result: logical_name, physical_name, kind (0 data, 1 log, 2 FILESTREAM / memory-optimized / full-text), file_id,
--         filegroup (NULL for the log), filegroup_type (FG, FD FILESTREAM, FX memory-optimized; NULL for the log),
--         read_only (the file or its filegroup), online (state 0: not OFFLINE / RECOVERY_PENDING / DEFUNCT …),
--         recovery_model (SIMPLE, FULL, BULK_LOGGED; the same on every row)
-- notes: the Back Up dialog offers data files and filegroups for a backup of some of them (FILE = / FILEGROUP =).
--        An offline file fails every backup that takes it (3007); the memory-optimized filegroup goes together with
--        PRIMARY (41347); under SIMPLE only read-only files can be backed up on their own (3004, 3054).
SET LOCK_TIMEOUT 5000;
SELECT
	f.name AS logical_name,
	f.physical_name,
	CAST(CASE f.type WHEN 0 THEN 0 WHEN 1 THEN 1 ELSE 2 END AS tinyint) AS kind,
	f.file_id,
	g.name AS filegroup,
	g.type AS filegroup_type,
	CAST(IIF(f.is_read_only = 1 OR g.is_read_only = 1, 1, 0) AS bit) AS read_only,
	CAST(IIF(f.state = 0, 1, 0) AS bit) AS online,
	CAST(DATABASEPROPERTYEX(DB_NAME(), 'Recovery') AS nvarchar(60)) AS recovery_model
FROM sys.database_files AS f
LEFT JOIN sys.filegroups AS g ON g.data_space_id = f.data_space_id
ORDER BY f.file_id;
