-- name: explorer.constraints
-- min_version: 11
-- scope: object
-- params: @object_id int
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT c.name, CAST(NULL AS sysname) AS schema_name, CAST(c.object_id AS bigint) AS object_id,
	N'check' AS detail, CAST(CASE WHEN c.is_disabled = 1 THEN 1 ELSE 0 END AS tinyint) AS state
FROM sys.check_constraints AS c
WHERE c.parent_object_id = @object_id
UNION ALL
SELECT d.name, NULL, CAST(d.object_id AS bigint), CONCAT(N'default on ', COL_NAME(d.parent_object_id, d.parent_column_id)), CAST(0 AS tinyint)
FROM sys.default_constraints AS d
WHERE d.parent_object_id = @object_id
ORDER BY name;
