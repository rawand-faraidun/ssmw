-- name: explorer.assemblies
-- min_version: 11
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT a.name, CAST(NULL AS sysname) AS schema_name, CAST(a.assembly_id AS bigint) AS object_id,
	LOWER(a.permission_set_desc) AS detail, CAST(0 AS tinyint) AS state
FROM sys.assemblies AS a
WHERE a.is_user_defined = 1
ORDER BY a.name;
