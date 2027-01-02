-- name: explorer.partition_schemes
-- min_version: 11
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT s.name, CAST(NULL AS sysname) AS schema_name, CAST(s.data_space_id AS bigint) AS object_id,
	f.name AS detail, CAST(0 AS tinyint) AS state
FROM sys.partition_schemes AS s
JOIN sys.partition_functions AS f ON f.function_id = s.function_id
ORDER BY s.name;
