-- name: explorer.broker_services
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
-- notes: the built-in http://schemas.microsoft.com/SQL/… services are left out; the detail is the service's queue.
SELECT v.name, CAST(NULL AS sysname) AS schema_name, CAST(v.service_id AS bigint) AS object_id,
	CONCAT(SCHEMA_NAME(q.schema_id), N'.', q.name) AS detail, CAST(0 AS tinyint) AS state
FROM sys.services AS v
JOIN sys.service_queues AS q ON q.object_id = v.service_queue_id
WHERE v.name NOT LIKE N'http://schemas.microsoft.com/SQL/%'
ORDER BY v.name;
