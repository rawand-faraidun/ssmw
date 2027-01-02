-- name: explorer.partition_functions
-- min_version: 11
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT p.name, CAST(NULL AS sysname) AS schema_name, CAST(p.function_id AS bigint) AS object_id,
	CONCAT(p.fanout, N' partitions, range ', IIF(p.boundary_value_on_right = 1, N'right', N'left')) AS detail,
	CAST(0 AS tinyint) AS state
FROM sys.partition_functions AS p
ORDER BY p.name;
