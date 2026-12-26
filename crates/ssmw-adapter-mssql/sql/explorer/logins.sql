-- name: explorer.logins
-- min_version: 11
-- engines: onprem, azure_mi
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT p.name, CAST(NULL AS sysname) AS schema_name, CAST(p.principal_id AS bigint) AS object_id,
	LOWER(p.type_desc) AS detail, CAST(CASE WHEN p.is_disabled = 1 THEN 1 ELSE 0 END AS tinyint) AS state
FROM sys.server_principals AS p
WHERE p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K') AND p.name NOT LIKE N'##%'
ORDER BY p.name;
