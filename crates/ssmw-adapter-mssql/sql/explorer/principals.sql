-- name: explorer.principals
-- min_version: 11
-- scope: database
-- params: @roles bit
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT p.name, CAST(NULL AS sysname) AS schema_name, CAST(p.principal_id AS bigint) AS object_id,
	CASE WHEN @roles = 0 THEN LOWER(p.type_desc) WHEN p.is_fixed_role = 1 THEN N'fixed' END AS detail,
	CAST(CASE WHEN @roles = 0 AND p.type IN ('S', 'U', 'G') AND NOT EXISTS (
		SELECT 1 FROM sys.database_permissions AS dp
		WHERE dp.grantee_principal_id = p.principal_id AND dp.type = 'CO' AND dp.state IN ('G', 'W')
	) AND p.principal_id > 4 THEN 1 ELSE 0 END AS tinyint) AS state
FROM sys.database_principals AS p
WHERE (@roles = 0 AND p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K'))
	OR (@roles = 1 AND p.type = 'R')
ORDER BY p.name;
