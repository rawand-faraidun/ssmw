-- name: explorer.columns
-- min_version: 11
-- scope: object
-- params: @object_id int
-- detail: SSMS-style "(PK, FK, nvarchar(200), not null)"
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT c.name, CAST(NULL AS sysname) AS schema_name, CAST(c.column_id AS bigint) AS object_id,
	CONCAT(N'(',
		IIF(pk.column_id IS NOT NULL, N'PK, ', N''),
		IIF(fk.parent_column_id IS NOT NULL, N'FK, ', N''),
		IIF(c.is_computed = 1, N'Computed, ', N''),
		CASE WHEN t.is_user_defined = 1 THEN CONCAT(t.name, N'(', b.name) ELSE t.name END,
		CASE
			WHEN COALESCE(b.name, t.name) IN (N'varchar', N'char', N'varbinary', N'binary')
				THEN CONCAT(N'(', IIF(c.max_length = -1, N'max', CAST(c.max_length AS nvarchar(10))), N')')
			WHEN COALESCE(b.name, t.name) IN (N'nvarchar', N'nchar')
				THEN CONCAT(N'(', IIF(c.max_length = -1, N'max', CAST(c.max_length / 2 AS nvarchar(10))), N')')
			WHEN COALESCE(b.name, t.name) IN (N'decimal', N'numeric') THEN CONCAT(N'(', c.precision, N',', c.scale, N')')
			WHEN COALESCE(b.name, t.name) IN (N'datetime2', N'time', N'datetimeoffset') THEN CONCAT(N'(', c.scale, N')')
			ELSE N'' END,
		IIF(t.is_user_defined = 1, N')', N''),
		IIF(c.is_nullable = 1, N', null', N', not null'),
		N')') AS detail,
	CAST(0 AS tinyint) AS state
FROM sys.columns AS c
JOIN sys.types AS t ON t.user_type_id = c.user_type_id
LEFT JOIN sys.types AS b ON t.is_user_defined = 1 AND b.user_type_id = t.system_type_id
LEFT JOIN (
	SELECT ic.object_id, ic.column_id
	FROM sys.indexes AS i
	JOIN sys.index_columns AS ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id
	WHERE i.is_primary_key = 1
) AS pk ON pk.object_id = c.object_id AND pk.column_id = c.column_id
LEFT JOIN (
	SELECT DISTINCT parent_object_id, parent_column_id FROM sys.foreign_key_columns
) AS fk ON fk.parent_object_id = c.object_id AND fk.parent_column_id = c.column_id
WHERE c.object_id = @object_id
ORDER BY c.column_id;
