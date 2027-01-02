-- name: explorer.schemas
-- min_version: 11
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT s.name, CAST(NULL AS sysname) AS schema_name, CAST(s.schema_id AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail, CAST(0 AS tinyint) AS state
FROM sys.schemas AS s
ORDER BY s.name;
