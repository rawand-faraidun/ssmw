-- name: explorer.types
-- min_version: 11
-- scope: database
-- params: @table bit
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT t.name, s.name AS schema_name, CAST(t.user_type_id AS bigint) AS object_id,
	CASE WHEN t.is_table_type = 0 THEN CONCAT(b.name,
		CASE WHEN b.name IN (N'varchar', N'char', N'varbinary', N'binary')
			THEN CONCAT(N'(', IIF(t.max_length = -1, N'max', CAST(t.max_length AS nvarchar(10))), N')')
		WHEN b.name IN (N'nvarchar', N'nchar') THEN CONCAT(N'(', IIF(t.max_length = -1, N'max', CAST(t.max_length / 2 AS nvarchar(10))), N')')
		WHEN b.name IN (N'decimal', N'numeric') THEN CONCAT(N'(', t.precision, N',', t.scale, N')') ELSE N'' END,
		IIF(t.is_nullable = 1, N', null', N', not null')) END AS detail,
	CAST(0 AS tinyint) AS state
FROM sys.types AS t
JOIN sys.schemas AS s ON s.schema_id = t.schema_id
LEFT JOIN sys.types AS b ON b.user_type_id = t.system_type_id
WHERE t.is_user_defined = 1 AND t.is_table_type = @table
ORDER BY s.name, t.name;
