-- name: explorer.xe_sessions
-- min_version: 11
-- engines: onprem, azure_mi
-- permissions: VIEW SERVER STATE to see running state (sessions still listed without it)
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT s.name, CAST(NULL AS sysname) AS schema_name, CAST(s.event_session_id AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail,
	CAST(CASE WHEN EXISTS (SELECT 1 FROM sys.dm_xe_sessions AS r WHERE r.name = s.name) THEN 0 ELSE 1 END AS tinyint) AS state
FROM sys.server_event_sessions AS s
ORDER BY s.name;
