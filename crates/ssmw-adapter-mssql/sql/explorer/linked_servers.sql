-- name: explorer.linked_servers
-- min_version: 11
-- engines: onprem, azure_mi
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT s.name, CAST(NULL AS sysname) AS schema_name, CAST(s.server_id AS bigint) AS object_id,
	s.product AS detail, CAST(0 AS tinyint) AS state
FROM sys.servers AS s
WHERE s.is_linked = 1
ORDER BY s.name;
