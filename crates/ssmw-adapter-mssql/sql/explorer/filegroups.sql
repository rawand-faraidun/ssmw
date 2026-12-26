-- name: explorer.filegroups
-- min_version: 11
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT f.name, CAST(NULL AS sysname) AS schema_name, CAST(f.data_space_id AS bigint) AS object_id,
	STUFF(CONCAT(CASE f.type WHEN 'FD' THEN N', FILESTREAM' WHEN 'FX' THEN N', memory-optimized' END,
		IIF(f.is_default = 1, N', default', NULL),
		N', ' + (SELECT CONCAT(COUNT(*), IIF(COUNT(*) = 1, N' file', N' files')) FROM sys.database_files AS d
			WHERE d.data_space_id = f.data_space_id)), 1, 2, N'') AS detail,
	CAST(IIF(f.is_read_only = 1, 4, 0) AS tinyint) AS state
FROM sys.filegroups AS f
ORDER BY f.data_space_id;
