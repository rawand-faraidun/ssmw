-- name: explorer.statistics
-- min_version: 11
-- scope: object
-- params: @object_id int
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT s.name, CAST(NULL AS sysname) AS schema_name, CAST(s.stats_id AS bigint) AS object_id,
	CASE WHEN s.auto_created = 1 THEN N'auto' WHEN s.user_created = 1 THEN N'user' END AS detail,
	CAST(0 AS tinyint) AS state
FROM sys.stats AS s
WHERE s.object_id = @object_id
ORDER BY s.name;
