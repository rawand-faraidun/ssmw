-- name: explorer.triggers
-- min_version: 11
-- scope: object
-- params: @object_id int
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT t.name, CAST(NULL AS sysname) AS schema_name, CAST(t.object_id AS bigint) AS object_id,
	IIF(t.is_instead_of_trigger = 1, N'instead of', N'after') AS detail,
	CAST(CASE WHEN t.is_disabled = 1 THEN 1 ELSE 0 END AS tinyint) AS state
FROM sys.triggers AS t
WHERE t.parent_id = @object_id
ORDER BY t.name;
