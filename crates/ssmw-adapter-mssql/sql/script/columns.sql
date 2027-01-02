-- name: script.columns
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION (or any permission) on the table or view
-- params: @schema sysname, @name sysname
-- result 1 (one row when the table or view exists): schema_name, name, append_only (an append-only ledger table:
--         no UPDATE or DELETE)
-- result 2 (a row per column): name (a graph edge's `$from_id` / `$to_id` as written), type_sql (the type as a
--         declaration writes it), writable (not identity, computed, rowversion, GENERATED ALWAYS, nor a sparse
--         column of a table with a column set), pseudo (`$from_id` / `$to_id`: written as is, INSERT only)
-- notes: hidden columns (temporal HIDDEN periods, ledger and graph internals) and `$node_id` / `$edge_id` are left
--        out; a view's graph internals by name: SQL Server 2019 doesn't mark them hidden in a view over a graph table.
--        Graph pseudo columns are found by name (`$from_id_<32 hex>`): `graph_type` needs 2017. Append-only ledger
--        tables (2022) are found by their ledger start columns (generated_always_type 13 / 14) without the end ones
--        (15 / 16): `ledger_type` needs 2022. A view's columns made from expressions are listed as writable (like
--        SSMS).
DECLARE @id int = (SELECT o.object_id FROM sys.objects AS o
	WHERE o.schema_id = SCHEMA_ID(@schema) AND o.name = @name AND o.type IN ('U', 'V'));

SELECT SCHEMA_NAME(o.schema_id) AS schema_name, o.name,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.columns AS c WHERE c.object_id = o.object_id AND c.generated_always_type IN (13, 14))
		AND NOT EXISTS (SELECT 1 FROM sys.columns AS c WHERE c.object_id = o.object_id
			AND c.generated_always_type IN (15, 16)), 1, 0) AS bit) AS append_only
FROM sys.objects AS o
WHERE o.object_id = @id;

SELECT x.name, x.type_sql, x.writable, x.pseudo
FROM (
	SELECT c.column_id,
		CASE
			WHEN c.name LIKE N'$from[_]id[_]%' AND LEN(c.name) = 41 THEN N'$from_id'
			WHEN c.name LIKE N'$to[_]id[_]%' AND LEN(c.name) = 39 THEN N'$to_id'
			ELSE c.name
		END AS name,
		CASE
			WHEN t.is_user_defined = 1 THEN QUOTENAME(SCHEMA_NAME(t.schema_id)) + N'.' + QUOTENAME(t.name)
			WHEN t.name IN (N'varchar', N'char', N'varbinary', N'binary')
				THEN t.name + N'(' + IIF(c.max_length = -1, N'max', CONVERT(nvarchar(10), c.max_length)) + N')'
			WHEN t.name IN (N'nvarchar', N'nchar')
				THEN t.name + N'(' + IIF(c.max_length = -1, N'max', CONVERT(nvarchar(10), c.max_length / 2)) + N')'
			WHEN t.name IN (N'decimal', N'numeric')
				THEN t.name + N'(' + CONVERT(nvarchar(10), c.precision) + N', ' + CONVERT(nvarchar(10), c.scale) + N')'
			WHEN t.name IN (N'datetime2', N'time', N'datetimeoffset')
				THEN t.name + N'(' + CONVERT(nvarchar(10), c.scale) + N')'
			-- 8 bytes of header, 4 per float32 element.
			WHEN t.name = N'vector' THEN N'vector(' + CONVERT(nvarchar(10), (c.max_length - 8) / 4) + N')'
			ELSE t.name
		END AS type_sql,
		CAST(IIF(c.is_identity = 0 AND c.is_computed = 0 AND t.name <> N'timestamp' AND c.generated_always_type = 0
			AND NOT (c.is_sparse = 1 AND EXISTS (SELECT 1 FROM sys.columns AS cs
				WHERE cs.object_id = c.object_id AND cs.is_column_set = 1)), 1, 0) AS bit) AS writable,
		CAST(IIF((c.name LIKE N'$from[_]id[_]%' AND LEN(c.name) = 41) OR (c.name LIKE N'$to[_]id[_]%' AND LEN(c.name) = 39),
			1, 0) AS bit) AS pseudo,
		IIF((c.name LIKE N'$node[_]id[_]%' OR c.name LIKE N'$edge[_]id[_]%') AND LEN(c.name) = 41, 1, 0) AS graph_id
	FROM sys.columns AS c
	JOIN sys.types AS t ON t.user_type_id = c.user_type_id
	WHERE c.object_id = @id AND c.is_hidden = 0
		AND (OBJECTPROPERTY(@id, N'IsView') = 0 OR NOT EXISTS (SELECT 1 FROM (VALUES (N'graph[_]id[_]'), (N'obj[_]id[_]'),
				(N'from[_]id[_]'), (N'from[_]obj[_]id[_]'), (N'to[_]id[_]'), (N'to[_]obj[_]id[_]')) AS g (prefix)
			WHERE c.name COLLATE Latin1_General_BIN2 LIKE g.prefix + REPLICATE(N'[0-9A-F]', 32)))
) AS x
WHERE x.graph_id = 0
ORDER BY x.column_id;
