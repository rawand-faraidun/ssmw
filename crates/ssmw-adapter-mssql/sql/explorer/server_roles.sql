-- name: explorer.server_roles
-- min_version: 11
-- engines: onprem, azure_mi
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT p.name, CAST(NULL AS sysname) AS schema_name, CAST(p.principal_id AS bigint) AS object_id,
	CASE WHEN p.is_fixed_role = 1 THEN N'fixed' END AS detail, CAST(0 AS tinyint) AS state
FROM sys.server_principals AS p
WHERE p.type = 'R'
ORDER BY p.name;
