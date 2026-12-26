-- name: explorer.indexes
-- min_version: 11
-- scope: object
-- params: @object_id int
-- detail: SSMS-style "(Unique, Clustered)", "(Non-Unique, Non-Clustered)", "(Non-Clustered Columnstore)"
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT i.name, CAST(NULL AS sysname) AS schema_name, CAST(i.index_id AS bigint) AS object_id,
	CONCAT(N'(',
		CASE WHEN i.type IN (5, 6) THEN N'' WHEN i.is_unique = 1 THEN N'Unique, ' ELSE N'Non-Unique, ' END,
		CASE i.type
			WHEN 1 THEN N'Clustered' WHEN 2 THEN N'Non-Clustered' WHEN 3 THEN N'XML' WHEN 4 THEN N'Spatial'
			WHEN 5 THEN N'Clustered Columnstore' WHEN 6 THEN N'Non-Clustered Columnstore' ELSE LOWER(i.type_desc) END,
		IIF(i.has_filter = 1, N', Filtered', N''),
		N')') AS detail,
	CAST(CASE WHEN i.is_disabled = 1 THEN 1 ELSE 0 END AS tinyint) AS state
FROM sys.indexes AS i
WHERE i.object_id = @object_id AND i.index_id > 0 AND i.is_hypothetical = 0
ORDER BY i.name;
