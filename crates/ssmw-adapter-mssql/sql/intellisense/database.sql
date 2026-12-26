-- name: intellisense.database
-- min_version: 13
-- engines: onprem, azure_db, azure_mi (Azure SQL DB: only the connection's own database, no cross-database hop)
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION (metadata visibility rules decide what each login sees)
-- params: none
-- result 1: schema_name                                   — every schema
-- result 2: object_id, schema_name, name, type            — user objects (U, V, P, PC, FN, FS, IF, TF, FT, SN) and
--           system views, procedures and functions in sys / INFORMATION_SCHEMA (no columns); 20001 rows at most so
--           the caller can tell 20000 were cut
-- result 3: object_id, name, type_name, is_nullable, is_hidden — columns of the chosen user tables, views and
--           table functions, in column order; 100001 rows at most (internal columns of graph tables, and of views and
--           functions over them, are hidden ones the caller leaves out; their `$node_id_…` style columns are offered as the `$node_id` pseudo columns)
-- result 4: object_id, name, type_name, is_output             — parameters of user procedures and functions, in
--           order; 50001 rows at most
-- Never waits behind someone's uncommitted DDL for more than 5 s (error 1222 instead of a frozen Object Explorer).
SET LOCK_TIMEOUT 5000;
DROP TABLE IF EXISTS #ssmw_objects;

SELECT s.name COLLATE DATABASE_DEFAULT AS schema_name
FROM sys.schemas AS s
ORDER BY s.name;

SELECT TOP (20001) o.object_id, o.schema_id, o.name, o.type, o.is_ms_shipped
INTO #ssmw_objects
FROM sys.all_objects AS o
-- Temp tables and table variables (tempdb, any session) aren't names a script can use from here.
WHERE (o.is_ms_shipped = 0 AND o.type IN ('U', 'V', 'P', 'PC', 'FN', 'FS', 'IF', 'TF', 'FT', 'SN') AND o.name NOT LIKE N'#%')
	OR (o.is_ms_shipped = 1 AND o.type IN ('V', 'P', 'X', 'FN', 'IF', 'TF')
		AND o.schema_id IN (SCHEMA_ID(N'sys'), SCHEMA_ID(N'INFORMATION_SCHEMA')))
ORDER BY o.is_ms_shipped, SCHEMA_NAME(o.schema_id), o.name;

SELECT
	CAST(o.object_id AS bigint) AS object_id,
	SCHEMA_NAME(o.schema_id) COLLATE DATABASE_DEFAULT AS schema_name,
	o.name COLLATE DATABASE_DEFAULT AS name,
	RTRIM(o.type) COLLATE DATABASE_DEFAULT AS type
FROM #ssmw_objects AS o
ORDER BY o.is_ms_shipped, schema_name, name;

SELECT TOP (100001)
	CAST(c.object_id AS bigint) AS object_id,
	c.name COLLATE DATABASE_DEFAULT AS name,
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
			WHEN TYPE_NAME(c.system_type_id) IN (N'decimal', N'numeric') THEN CONCAT(N'(', c.precision, N',', c.scale, N')')
			WHEN TYPE_NAME(c.system_type_id) IN (N'datetime2', N'time', N'datetimeoffset') THEN CONCAT(N'(', c.scale, N')')
			ELSE N''
		END
	) COLLATE DATABASE_DEFAULT AS type_name,
	c.is_nullable,
	c.is_hidden
FROM sys.columns AS c
JOIN #ssmw_objects AS o ON o.object_id = c.object_id
WHERE o.is_ms_shipped = 0 AND o.type IN ('U', 'V', 'IF', 'TF', 'FT')
ORDER BY c.object_id, c.column_id;

-- Parameters of user procedures and functions (not the return value), in order.
SELECT TOP (50001)
	CAST(p.object_id AS bigint) AS object_id,
	p.name COLLATE DATABASE_DEFAULT AS name,
	CONCAT(
		COALESCE(TYPE_NAME(p.user_type_id), TYPE_NAME(p.system_type_id)),
		CASE
			-- vector(n) is stored as varbinary: 8 header bytes + 4 per float32 dimension.
			WHEN TYPE_NAME(p.user_type_id) = N'vector' THEN CONCAT(N'(', (p.max_length - 8) / 4, N')')
			-- Alias and CLR types take no length.
			WHEN p.user_type_id <> p.system_type_id AND TYPE_NAME(p.user_type_id) IS NOT NULL THEN N''
			WHEN TYPE_NAME(p.system_type_id) IN (N'varchar', N'char', N'varbinary', N'binary')
				THEN CONCAT(N'(', IIF(p.max_length = -1, N'max', CAST(p.max_length AS nvarchar(10))), N')')
			WHEN TYPE_NAME(p.system_type_id) IN (N'nvarchar', N'nchar')
				THEN CONCAT(N'(', IIF(p.max_length = -1, N'max', CAST(p.max_length / 2 AS nvarchar(10))), N')')
			WHEN TYPE_NAME(p.system_type_id) IN (N'decimal', N'numeric') THEN CONCAT(N'(', p.precision, N',', p.scale, N')')
			WHEN TYPE_NAME(p.system_type_id) IN (N'datetime2', N'time', N'datetimeoffset') THEN CONCAT(N'(', p.scale, N')')
			ELSE N''
		END
	) COLLATE DATABASE_DEFAULT AS type_name,
	p.is_output
FROM sys.parameters AS p
JOIN #ssmw_objects AS o ON o.object_id = p.object_id
WHERE o.is_ms_shipped = 0 AND o.type IN ('P', 'PC', 'FN', 'FS', 'IF', 'TF', 'FT') AND p.parameter_id > 0
ORDER BY p.object_id, p.parameter_id;

DROP TABLE #ssmw_objects;
