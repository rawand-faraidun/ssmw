-- name: explorer.keys
-- min_version: 11
-- scope: object
-- params: @object_id int
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT k.name, CAST(NULL AS sysname) AS schema_name, CAST(k.object_id AS bigint) AS object_id,
	CASE k.type WHEN 'PK' THEN N'primary key' ELSE N'unique' END AS detail, CAST(0 AS tinyint) AS state
FROM sys.key_constraints AS k
WHERE k.parent_object_id = @object_id
UNION ALL
SELECT f.name, NULL, CAST(f.object_id AS bigint), CONCAT(N'foreign key → ', OBJECT_SCHEMA_NAME(f.referenced_object_id), N'.', OBJECT_NAME(f.referenced_object_id)),
	CAST(CASE WHEN f.is_disabled = 1 THEN 1 ELSE 0 END AS tinyint)
FROM sys.foreign_keys AS f
WHERE f.parent_object_id = @object_id
ORDER BY name;
