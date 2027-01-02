-- name: explorer.operators
-- min_version: 11
-- engines: onprem, azure_mi
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT o.name, CAST(NULL AS sysname) AS schema_name, CAST(o.id AS bigint) AS object_id,
	o.email_address AS detail, CAST(CASE WHEN o.enabled = 0 THEN 1 ELSE 0 END AS tinyint) AS state
FROM msdb.dbo.sysoperators AS o
ORDER BY o.name;
