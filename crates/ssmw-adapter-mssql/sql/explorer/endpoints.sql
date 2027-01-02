-- name: explorer.endpoints
-- min_version: 11
-- engines: onprem
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT e.name, CAST(NULL AS sysname) AS schema_name, CAST(e.endpoint_id AS bigint) AS object_id,
	LOWER(e.type_desc) AS detail, CAST(CASE WHEN e.state_desc <> N'STARTED' THEN 1 ELSE 0 END AS tinyint) AS state
FROM sys.endpoints AS e
ORDER BY e.name;
