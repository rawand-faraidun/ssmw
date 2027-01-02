-- name: explorer.queues
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
-- notes: user queues; a queue that doesn't receive shows as disabled, its activation procedure as the detail.
SELECT q.name, s.name AS schema_name, CAST(q.object_id AS bigint) AS object_id,
	IIF(q.is_activation_enabled = 1, q.activation_procedure, NULL) AS detail,
	CAST(IIF(q.is_receive_enabled = 0, 1, 0) AS tinyint) AS state
FROM sys.service_queues AS q
JOIN sys.schemas AS s ON s.schema_id = q.schema_id
WHERE q.is_ms_shipped = 0
ORDER BY s.name, q.name;
