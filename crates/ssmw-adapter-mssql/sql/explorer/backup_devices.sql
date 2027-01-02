-- name: explorer.backup_devices
-- min_version: 11
-- engines: onprem
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT b.name, CAST(NULL AS sysname) AS schema_name, CAST(NULL AS bigint) AS object_id,
	b.physical_name AS detail, CAST(0 AS tinyint) AS state
FROM sys.backup_devices AS b
ORDER BY b.name;
