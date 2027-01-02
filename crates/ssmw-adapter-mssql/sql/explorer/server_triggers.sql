-- name: explorer.server_triggers
-- min_version: 11
-- engines: onprem, azure_mi
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT t.name, CAST(NULL AS sysname) AS schema_name, CAST(t.object_id AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail, CAST(CASE WHEN t.is_disabled = 1 THEN 1 ELSE 0 END AS tinyint) AS state
FROM sys.server_triggers AS t
ORDER BY t.name;
