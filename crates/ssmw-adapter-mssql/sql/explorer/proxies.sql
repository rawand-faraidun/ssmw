-- name: explorer.proxies
-- min_version: 11
-- engines: onprem
-- permissions: SELECT on msdb.dbo.sysproxies (sysadmin; Agent's roles get an empty folder)
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
IF HAS_PERMS_BY_NAME(N'msdb.dbo.sysproxies', N'OBJECT', N'SELECT') = 1
	SELECT p.name, CAST(NULL AS sysname) AS schema_name, CAST(p.proxy_id AS bigint) AS object_id,
		c.name AS detail, CAST(CASE WHEN p.enabled = 0 THEN 1 ELSE 0 END AS tinyint) AS state
	FROM msdb.dbo.sysproxies AS p
	LEFT JOIN sys.credentials AS c ON c.credential_id = p.credential_id
	ORDER BY p.name;
ELSE
	SELECT CAST(NULL AS sysname) AS name, CAST(NULL AS sysname) AS schema_name, CAST(NULL AS bigint) AS object_id,
		CAST(NULL AS sysname) AS detail, CAST(NULL AS tinyint) AS state
	WHERE 1 = 0;
