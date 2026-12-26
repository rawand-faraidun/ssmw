-- name: explorer.credentials
-- min_version: 11
-- engines: onprem, azure_mi
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT c.name, CAST(NULL AS sysname) AS schema_name, CAST(c.credential_id AS bigint) AS object_id,
	c.credential_identity AS detail, CAST(0 AS tinyint) AS state
FROM sys.credentials AS c
ORDER BY c.name;
