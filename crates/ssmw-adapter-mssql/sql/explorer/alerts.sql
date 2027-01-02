-- name: explorer.alerts
-- min_version: 11
-- engines: onprem
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT a.name, CAST(NULL AS sysname) AS schema_name, CAST(a.id AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail, CAST(CASE WHEN a.enabled = 0 THEN 1 ELSE 0 END AS tinyint) AS state
FROM msdb.dbo.sysalerts AS a
ORDER BY a.name;
