-- name: script.parameters
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION (or EXECUTE) on the procedure
-- params: @schema sysname, @name sysname
-- result 1 (one row when the procedure exists): schema_name, name, definition (NULL: CLR, encrypted or not to be seen)
-- result 2 (its parameters in order): name (with its @), type_sql (the type as a declaration writes it), output,
--         table_type (a table-valued parameter: READONLY, no value to set)
DECLARE @id int = (SELECT o.object_id FROM sys.objects AS o
	WHERE o.schema_id = SCHEMA_ID(@schema) AND o.name = @name AND o.type IN ('P', 'PC'));

SELECT SCHEMA_NAME(o.schema_id) AS schema_name, o.name, m.definition
FROM sys.objects AS o
LEFT JOIN sys.sql_modules AS m ON m.object_id = o.object_id
WHERE o.object_id = @id;

SELECT p.name,
	CASE
		WHEN t.is_user_defined = 1 THEN QUOTENAME(SCHEMA_NAME(t.schema_id)) + N'.' + QUOTENAME(t.name)
		WHEN t.name IN (N'varchar', N'char', N'varbinary', N'binary')
			THEN t.name + N'(' + IIF(p.max_length = -1, N'max', CONVERT(nvarchar(10), p.max_length)) + N')'
		WHEN t.name IN (N'nvarchar', N'nchar')
			THEN t.name + N'(' + IIF(p.max_length = -1, N'max', CONVERT(nvarchar(10), p.max_length / 2)) + N')'
		WHEN t.name IN (N'decimal', N'numeric')
			THEN t.name + N'(' + CONVERT(nvarchar(10), p.precision) + N', ' + CONVERT(nvarchar(10), p.scale) + N')'
		WHEN t.name IN (N'datetime2', N'time', N'datetimeoffset')
			THEN t.name + N'(' + CONVERT(nvarchar(10), p.scale) + N')'
		-- 8 bytes of header, 4 per float32 element.
		WHEN t.name = N'vector' THEN N'vector(' + CONVERT(nvarchar(10), (p.max_length - 8) / 4) + N')'
		ELSE t.name
	END AS type_sql,
	p.is_output AS output, t.is_table_type AS table_type
FROM sys.parameters AS p
JOIN sys.types AS t ON t.user_type_id = p.user_type_id
WHERE p.object_id = @id AND p.parameter_id > 0
ORDER BY p.parameter_id;
