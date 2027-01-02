-- name: explorer.sequences
-- min_version: 11
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT q.name, s.name AS schema_name, CAST(q.object_id AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail, CAST(0 AS tinyint) AS state
FROM sys.sequences AS q
JOIN sys.schemas AS s ON s.schema_id = q.schema_id
ORDER BY s.name, q.name;
