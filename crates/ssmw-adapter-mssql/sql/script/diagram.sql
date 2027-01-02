-- name: script.diagram
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION (lists what the login can see)
-- params: none
-- result 1 (tables): object_id, schema, name
-- result 2 (their columns, in order): object_id, column_id, name, type_name, is_nullable, is_primary
-- result 3 (foreign keys): key_id, name, from_id, to_id, is_disabled, on_delete, is_one (a unique index covers no more
--          than the key's columns)
-- result 4 (their columns, in order): key_id, from_column, to_column
SET LOCK_TIMEOUT 5000;

SELECT CAST(t.object_id AS bigint) AS object_id, SCHEMA_NAME(t.schema_id) AS [schema], t.name
FROM sys.tables AS t
WHERE t.is_ms_shipped = 0
	-- SSMS keeps its diagrams in one of these.
	AND NOT EXISTS (
		SELECT 1 FROM sys.extended_properties AS e
		WHERE e.class = 1 AND e.major_id = t.object_id AND e.minor_id = 0 AND e.name = N'microsoft_database_tools_support'
	)
ORDER BY [schema], t.name;

SELECT
	CAST(c.object_id AS bigint) AS object_id,
	c.column_id,
	c.name,
	CONCAT(
		COALESCE(TYPE_NAME(c.user_type_id), TYPE_NAME(c.system_type_id)),
		CASE
			-- vector(n) is stored as varbinary: 8 header bytes + 4 per float32 dimension.
			WHEN TYPE_NAME(c.user_type_id) = N'vector' THEN CONCAT(N'(', (c.max_length - 8) / 4, N')')
			-- Alias and CLR types take no length.
			WHEN c.user_type_id <> c.system_type_id AND TYPE_NAME(c.user_type_id) IS NOT NULL THEN N''
			WHEN TYPE_NAME(c.system_type_id) IN (N'varchar', N'char', N'varbinary', N'binary')
				THEN CONCAT(N'(', IIF(c.max_length = -1, N'max', CAST(c.max_length AS nvarchar(10))), N')')
			WHEN TYPE_NAME(c.system_type_id) IN (N'nvarchar', N'nchar')
				THEN CONCAT(N'(', IIF(c.max_length = -1, N'max', CAST(c.max_length / 2 AS nvarchar(10))), N')')
			WHEN TYPE_NAME(c.system_type_id) IN (N'decimal', N'numeric') THEN CONCAT(N'(', c.precision, N', ', c.scale, N')')
			WHEN TYPE_NAME(c.system_type_id) IN (N'datetime2', N'time', N'datetimeoffset') THEN CONCAT(N'(', c.scale, N')')
			ELSE N''
		END
	) AS type_name,
	c.is_nullable,
	CAST(IIF(pk.column_id IS NULL, 0, 1) AS bit) AS is_primary
FROM sys.tables AS t
JOIN sys.columns AS c ON c.object_id = t.object_id
LEFT JOIN (
	SELECT ic.object_id, ic.column_id
	FROM sys.indexes AS i
	JOIN sys.index_columns AS ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id
	WHERE i.is_primary_key = 1
) AS pk ON pk.object_id = c.object_id AND pk.column_id = c.column_id
WHERE t.is_ms_shipped = 0
ORDER BY c.object_id, c.column_id;

SELECT
	CAST(f.object_id AS bigint) AS key_id,
	f.name,
	CAST(f.parent_object_id AS bigint) AS from_id,
	CAST(f.referenced_object_id AS bigint) AS to_id,
	f.is_disabled,
	f.delete_referential_action_desc AS on_delete,
	CAST(IIF(EXISTS (
		SELECT 1
		FROM sys.indexes AS i
		WHERE i.object_id = f.parent_object_id AND i.is_unique = 1 AND i.has_filter = 0 AND i.is_disabled = 0
			AND NOT EXISTS (
				SELECT 1
				FROM sys.index_columns AS ic
				WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.key_ordinal > 0
					AND NOT EXISTS (
						SELECT 1
						FROM sys.foreign_key_columns AS k
						WHERE k.constraint_object_id = f.object_id AND k.parent_column_id = ic.column_id
					)
			)
	), 1, 0) AS bit) AS is_one
FROM sys.foreign_keys AS f
ORDER BY f.parent_object_id, f.name;

SELECT
	CAST(k.constraint_object_id AS bigint) AS key_id,
	k.parent_column_id AS from_column,
	k.referenced_column_id AS to_column
FROM sys.foreign_key_columns AS k
ORDER BY k.constraint_object_id, k.constraint_column_id;
