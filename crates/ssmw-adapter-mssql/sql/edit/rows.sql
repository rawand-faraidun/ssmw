-- name: edit.rows
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: metadata visibility of the table, SELECT on it (else error 229 from result 3)
-- params: @schema sysname, @table sysname, @top int
-- result 1: key_name (NULL: no primary key and no unique, unfiltered index on NOT NULL columns — view only),
--           is_memory_optimized (DML needs WITH (SNAPSHOT) in a transaction), is_filetable, temporal_type
--           (1 = history table), ledger_type (2022+; 0 elsewhere)
-- result 2 (visible columns in order): name, base_type (system type; NULL for CLR types), type_name, max_length,
--           precision, scale, is_nullable, is_identity, is_computed, generated_always, key_ordinal (0 when not in the
--           key), collation_name, is_sparse, is_column_set, is_masked, is_encrypted (Always Encrypted), is_large (max /
--           LOB / xml: read capped)
-- result 3: the first @top rows ordered by the key — the columns of result 2 (large values over 64 KB come back NULL),
--           then one DATALENGTH per large column, in the same order
-- notes: the SELECT is assembled here with QUOTENAME (FOR XML PATH, as STRING_AGG needs 2017). Hidden columns
--        (temporal periods declared HIDDEN, graph internals) are left out.
SET LOCK_TIMEOUT 5000;
DECLARE @object_id int = OBJECT_ID(QUOTENAME(@schema) + N'.' + QUOTENAME(@table), N'U');
IF @object_id IS NULL
	THROW 50000, N'The table does not exist, or this login cannot see it.', 1;

-- The key: the primary key, else the narrowest enabled, unfiltered, real unique index (B-tree or hash) whose key
-- columns are all NOT NULL.
DECLARE @key_index int = (
	SELECT TOP (1) i.index_id
	FROM sys.indexes AS i
	WHERE i.object_id = @object_id AND i.is_unique = 1 AND i.is_disabled = 0 AND i.has_filter = 0
		AND i.is_hypothetical = 0 AND i.type IN (1, 2, 7)
		AND NOT EXISTS (
			SELECT 1 FROM sys.index_columns AS ic
			JOIN sys.columns AS c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
			WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.is_included_column = 0
				AND (c.is_nullable = 1 OR c.is_hidden = 1)
		)
	ORDER BY i.is_primary_key DESC,
		(SELECT COUNT(*) FROM sys.index_columns AS ic
			WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.is_included_column = 0),
		i.index_id
);
DECLARE @ledger_type int = 0;
IF COL_LENGTH(N'sys.tables', N'ledger_type') IS NOT NULL
	EXEC sys.sp_executesql N'SELECT @l = ledger_type FROM sys.tables WHERE object_id = @o;',
		N'@l int OUTPUT, @o int', @l = @ledger_type OUTPUT, @o = @object_id;
SELECT
	(SELECT i.name FROM sys.indexes AS i WHERE i.object_id = @object_id AND i.index_id = @key_index) AS key_name,
	t.is_memory_optimized,
	t.is_filetable,
	t.temporal_type,
	@ledger_type AS ledger_type
FROM sys.tables AS t
WHERE t.object_id = @object_id;

DECLARE @columns TABLE (
	column_id int PRIMARY KEY, name sysname, is_large bit
);
INSERT @columns
SELECT c.column_id, c.name,
	CAST(IIF(c.max_length = -1 OR TYPE_NAME(c.system_type_id) IN (N'text', N'ntext', N'image', N'xml')
		OR c.is_column_set = 1, 1, 0) AS bit)
FROM sys.columns AS c
WHERE c.object_id = @object_id AND c.is_hidden = 0;

SELECT
	c.name,
	TYPE_NAME(c.system_type_id) AS base_type,
	TYPE_NAME(c.user_type_id) AS type_name,
	c.max_length,
	c.precision,
	c.scale,
	c.is_nullable,
	c.is_identity,
	c.is_computed,
	CAST(IIF(c.generated_always_type <> 0, 1, 0) AS bit) AS generated_always,
	ISNULL(k.key_ordinal, 0) AS key_ordinal,
	c.collation_name,
	c.is_sparse,
	c.is_column_set,
	c.is_masked,
	CAST(IIF(c.encryption_type IS NOT NULL, 1, 0) AS bit) AS is_encrypted,
	x.is_large
FROM sys.columns AS c
JOIN @columns AS x ON x.column_id = c.column_id
LEFT JOIN sys.index_columns AS k ON k.object_id = c.object_id AND k.column_id = c.column_id AND k.index_id = @key_index
	AND k.is_included_column = 0
WHERE c.object_id = @object_id
ORDER BY c.column_id;

DECLARE @list nvarchar(max) = STUFF((
	SELECT N', ' + IIF(x.is_large = 1,
		N'IIF(DATALENGTH(' + QUOTENAME(x.name) + N') > 65536, NULL, ' + QUOTENAME(x.name) + N') AS ' + QUOTENAME(x.name),
		QUOTENAME(x.name))
	FROM @columns AS x
	ORDER BY x.column_id
	FOR XML PATH(''), TYPE).value(N'.', N'nvarchar(max)'), 1, 2, N'');
DECLARE @lengths nvarchar(max) = (
	SELECT N', DATALENGTH(' + QUOTENAME(x.name) + N')'
	FROM @columns AS x
	WHERE x.is_large = 1
	ORDER BY x.column_id
	FOR XML PATH(''), TYPE).value(N'.', N'nvarchar(max)');
DECLARE @order nvarchar(max) = STUFF((
	SELECT N', ' + QUOTENAME(c.name)
	FROM sys.index_columns AS ic
	JOIN sys.columns AS c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
	WHERE ic.object_id = @object_id AND ic.index_id = @key_index AND ic.is_included_column = 0
	ORDER BY ic.key_ordinal
	FOR XML PATH(''), TYPE).value(N'.', N'nvarchar(max)'), 1, 2, N'');
DECLARE @select nvarchar(max) = N'SELECT TOP (@top) ' + @list + ISNULL(@lengths, N'') + N' FROM ' + QUOTENAME(@schema)
	+ N'.' + QUOTENAME(@table) + ISNULL(N' ORDER BY ' + @order, N'') + N';';
EXEC sys.sp_executesql @select, N'@top int', @top = @top;
