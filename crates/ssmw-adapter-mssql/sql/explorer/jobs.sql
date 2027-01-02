-- name: explorer.jobs
-- min_version: 11
-- engines: onprem, azure_mi
-- permissions: the SQL Server Agent roles in msdb (SQLAgentUserRole: its own jobs; SQLAgentReaderRole: all), sysadmin;
--              without access to msdb the query fails
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT j.name, CAST(NULL AS sysname) AS schema_name, CAST(NULL AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail, CAST(CASE WHEN j.enabled = 0 THEN 1 ELSE 0 END AS tinyint) AS state
FROM msdb.dbo.sysjobs_view AS j
ORDER BY j.name;
