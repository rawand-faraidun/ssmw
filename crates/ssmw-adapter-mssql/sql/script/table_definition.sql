-- name: script.table_definition
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the table, and visibility of its alias types and referenced tables. Without them
--              the definition would be incomplete (NULL expressions, missing columns), so `unsupported` says why.
-- params: @schema sysname, @name sysname
-- result 1 (table, one row when it exists): object_id, uses_ansi_nulls, data_space, data_space_type (FG / PS),
--          partition_column, text_image_space (a filegroup, only with LOB columns on an unpartitioned table),
--          compression (heap/clustered; MIXED when partitions differ), lock_escalation (when not TABLE),
--          system_versioned, history_schema, history_table, history_retention (e.g. '6 MONTH'; NULL: for ever),
--          is_memory_optimized, durability (SCHEMA_ONLY / SCHEMA_AND_DATA), description, unsupported (why it can't be scripted yet,
--          else NULL)
-- result 2 (columns, in order): column_id, name, type_schema, type_name, user_type, max_length, precision, scale,
--          is_nullable, identity_seed, identity_increment, identity_not_for_replication, computed, is_persisted,
--          collation (only when it differs from the database's), default_name, default_definition, is_rowguidcol,
--          is_sparse, mask, generated (1 row start, 2 row end of the period), is_hidden, xml_schema, xml_collection,
--          is_xml_document, is_column_set, encryption_key, encryption_deterministic, encryption_algorithm,
--          description
-- result 3 (indexes and key constraints): index_id, name, type (1 clustered, 2 nonclustered, 5/6 columnstore, 7 hash),
--          is_unique, is_primary_key, is_unique_constraint, fill_factor, is_padded, ignore_dup_key, allow_row_locks,
--          allow_page_locks, filter, data_space, partition_column, compression, is_disabled, no_recompute,
--          compression_delay, sequential_key, bucket_count
-- result 4 (index columns): index_id, name, key_ordinal (0 = included), is_descending_key
-- result 5 (foreign keys): object_id, name, referenced_schema, referenced_table, on_delete, on_update, is_disabled,
--          is_not_trusted, is_not_for_replication
-- result 6 (foreign key columns): object_id, column_name, referenced_column (in order)
-- result 7 (check constraints): name, definition, is_disabled, is_not_trusted, is_not_for_replication
-- notes: a memory-optimized table is in no data space. The retention of old rows is 2017+: also probed.
--        graph tables are found by their $node_id / $edge_id columns (no is_node before 2017); ledger tables (2022+),
--        OPTIMIZE_FOR_SEQUENTIAL_KEY (2019+) and ordered columnstore (2022+) are probed through dynamic SQL so the
--        file still compiles on 2016.
SET LOCK_TIMEOUT 5000;
DECLARE @id int = OBJECT_ID(QUOTENAME(@schema) + N'.' + QUOTENAME(@name), N'U');
DECLARE @db_collation sysname = CAST(DATABASEPROPERTYEX(DB_NAME(), 'Collation') AS sysname);
DECLARE @ledger bit = 0, @ordered_columnstore bit = 0, @sequential_keys nvarchar(4000) = N'';
DECLARE @retention nvarchar(40);
IF COL_LENGTH(N'sys.tables', N'history_retention_period') IS NOT NULL
	EXEC sys.sp_executesql
		N'SELECT @r = CONCAT(history_retention_period, N'' '', history_retention_period_unit_desc) FROM sys.tables WHERE object_id = @id AND history_retention_period > 0',
		N'@id int, @r nvarchar(40) OUTPUT', @id = @id, @r = @retention OUTPUT;
IF COL_LENGTH(N'sys.tables', N'ledger_type') IS NOT NULL
	EXEC sys.sp_executesql
		N'SELECT @l = IIF(ledger_type <> 0 OR is_dropped_ledger_table = 1, 1, 0) FROM sys.tables WHERE object_id = @id',
		N'@id int, @l bit OUTPUT', @id = @id, @l = @ledger OUTPUT;
IF COL_LENGTH(N'sys.index_columns', N'column_store_order_ordinal') IS NOT NULL
	EXEC sys.sp_executesql
		N'SELECT @o = IIF(EXISTS (SELECT 1 FROM sys.index_columns WHERE object_id = @id AND column_store_order_ordinal > 0), 1, 0)',
		N'@id int, @o bit OUTPUT', @id = @id, @o = @ordered_columnstore OUTPUT;
IF COL_LENGTH(N'sys.indexes', N'optimize_for_sequential_key') IS NOT NULL
	EXEC sys.sp_executesql
		N'SELECT @s = @s + CAST(index_id AS nvarchar(10)) + N'','' FROM sys.indexes WHERE object_id = @id AND optimize_for_sequential_key = 1',
		N'@id int, @s nvarchar(4000) OUTPUT', @id = @id, @s = @sequential_keys OUTPUT;
SELECT
	t.object_id,
	t.uses_ansi_nulls,
	ds.name AS data_space,
	ds.type AS data_space_type,
	(SELECT c.name FROM sys.index_columns AS ic JOIN sys.columns AS c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
	 WHERE ic.object_id = t.object_id AND ic.index_id = i.index_id AND ic.partition_ordinal = 1) AS partition_column,
	lob.name AS text_image_space,
	(SELECT IIF(COUNT(DISTINCT p.data_compression) > 1, N'MIXED', MAX(p.data_compression_desc))
	 FROM sys.partitions AS p WHERE p.object_id = t.object_id AND p.index_id = i.index_id) AS compression,
	NULLIF(t.lock_escalation_desc, N'TABLE') AS lock_escalation,
	CAST(IIF(t.temporal_type = 2, 1, 0) AS bit) AS system_versioned,
	OBJECT_SCHEMA_NAME(t.history_table_id) AS history_schema,
	OBJECT_NAME(t.history_table_id) AS history_table,
	@retention AS history_retention,
	t.is_memory_optimized,
	t.durability_desc AS durability,
	(SELECT CONVERT(nvarchar(max), p.value) FROM sys.extended_properties AS p
	 WHERE p.class = 1 AND p.major_id = t.object_id AND p.minor_id = 0 AND p.name = N'MS_Description') AS description,
	CASE
		WHEN ISNULL(HAS_PERMS_BY_NAME(QUOTENAME(@schema) + N'.' + QUOTENAME(@name), N'OBJECT', N'VIEW DEFINITION'), 0) = 0
			THEN N'tables you lack VIEW DEFINITION on'
		WHEN EXISTS (SELECT 1 FROM sys.columns AS c LEFT JOIN sys.types AS ty ON ty.user_type_id = c.user_type_id
			WHERE c.object_id = t.object_id AND ty.user_type_id IS NULL) THEN N'columns whose type you can''t see'
		WHEN EXISTS (SELECT 1 FROM sys.foreign_keys AS fk WHERE fk.parent_object_id = t.object_id
			AND OBJECT_NAME(fk.referenced_object_id) IS NULL) THEN N'foreign keys to tables you can''t see'
		WHEN t.temporal_type = 2 AND OBJECT_NAME(t.history_table_id) IS NULL
			THEN N'temporal tables whose history table you can''t see'
		WHEN @ledger = 1 THEN N'ledger tables'
		WHEN t.is_external = 1 THEN N'external tables'
		WHEN t.is_filetable = 1 THEN N'FileTables'
		WHEN EXISTS (SELECT 1 FROM sys.columns AS c WHERE c.object_id = t.object_id
			AND (c.name LIKE N'$node[_]id%' OR c.name LIKE N'$edge[_]id%')) THEN N'graph tables'
		WHEN EXISTS (SELECT 1 FROM sys.columns AS c LEFT JOIN sys.column_encryption_keys AS k
			ON k.column_encryption_key_id = c.column_encryption_key_id
			WHERE c.object_id = t.object_id AND c.encryption_type IS NOT NULL AND k.name IS NULL)
			THEN N'columns encrypted with a key you can''t see'
		WHEN EXISTS (SELECT 1 FROM sys.columns AS c WHERE c.object_id = t.object_id
			AND (c.generated_always_type > 2 OR (c.is_hidden = 1 AND c.generated_always_type = 0)))
			THEN N'GENERATED ALWAYS or hidden columns'
		WHEN t.filestream_data_space_id IS NOT NULL
			OR EXISTS (SELECT 1 FROM sys.columns AS c WHERE c.object_id = t.object_id AND c.is_filestream = 1)
			THEN N'FILESTREAM tables'
		WHEN EXISTS (SELECT 1 FROM sys.columns AS c LEFT JOIN sys.xml_schema_collections AS x
			ON x.xml_collection_id = c.xml_collection_id
			WHERE c.object_id = t.object_id AND c.xml_collection_id <> 0 AND x.name IS NULL)
			THEN N'xml columns whose schema collection you can''t see'
		WHEN EXISTS (SELECT 1 FROM sys.columns AS c WHERE c.object_id = t.object_id AND c.is_ansi_padded = 0
			AND c.system_type_id IN (167, 175, 165, 173)) THEN N'columns created with ANSI_PADDING OFF'
		WHEN EXISTS (SELECT 1 FROM sys.partitions AS p WHERE p.object_id = t.object_id
			GROUP BY p.index_id HAVING COUNT(DISTINCT p.data_compression) > 1)
			THEN N'tables compressed differently per partition'
		WHEN @ordered_columnstore = 1 THEN N'ordered columnstore indexes'
	END AS unsupported
FROM sys.tables AS t
JOIN sys.indexes AS i ON i.object_id = t.object_id AND i.index_id IN (0, 1)
LEFT JOIN sys.data_spaces AS ds ON ds.data_space_id = i.data_space_id
-- TEXTIMAGE_ON is only valid on an unpartitioned table that has LOB columns.
LEFT JOIN sys.data_spaces AS lob ON lob.data_space_id = NULLIF(t.lob_data_space_id, 0) AND lob.type = 'FG'
	AND EXISTS (SELECT 1 FROM sys.columns AS c WHERE c.object_id = t.object_id AND c.is_filestream = 0
		AND (c.max_length = -1 OR c.system_type_id IN (34, 35, 99, 241)))
WHERE t.object_id = @id;

SELECT
	c.column_id,
	c.name,
	SCHEMA_NAME(ty.schema_id) AS type_schema,
	ty.name AS type_name,
	ty.is_user_defined AS user_type,
	c.max_length,
	c.precision,
	c.scale,
	c.is_nullable,
	CONVERT(nvarchar(40), idc.seed_value) AS identity_seed,
	CONVERT(nvarchar(40), idc.increment_value) AS identity_increment,
	idc.is_not_for_replication AS identity_not_for_replication,
	cc.definition AS computed,
	cc.is_persisted,
	IIF(c.collation_name <> @db_collation AND ty.is_user_defined = 0, c.collation_name, NULL) AS collation,
	dc.name AS default_name,
	dc.definition AS default_definition,
	c.is_rowguidcol,
	c.is_sparse,
	mc.masking_function AS mask,
	c.generated_always_type AS generated,
	c.is_hidden,
	SCHEMA_NAME(x.schema_id) AS xml_schema,
	x.name AS xml_collection,
	c.is_xml_document,
	c.is_column_set,
	k.name AS encryption_key,
	CAST(IIF(c.encryption_type = 1, 1, 0) AS bit) AS encryption_deterministic,
	c.encryption_algorithm_name AS encryption_algorithm,
	(SELECT CONVERT(nvarchar(max), p.value) FROM sys.extended_properties AS p
	 WHERE p.class = 1 AND p.major_id = c.object_id AND p.minor_id = c.column_id AND p.name = N'MS_Description')
		AS description
FROM sys.columns AS c
LEFT JOIN sys.types AS ty ON ty.user_type_id = c.user_type_id
LEFT JOIN sys.identity_columns AS idc ON idc.object_id = c.object_id AND idc.column_id = c.column_id
LEFT JOIN sys.computed_columns AS cc ON cc.object_id = c.object_id AND cc.column_id = c.column_id
LEFT JOIN sys.default_constraints AS dc ON dc.parent_object_id = c.object_id AND dc.parent_column_id = c.column_id
LEFT JOIN sys.masked_columns AS mc ON mc.object_id = c.object_id AND mc.column_id = c.column_id AND mc.is_masked = 1
LEFT JOIN sys.xml_schema_collections AS x ON x.xml_collection_id = NULLIF(c.xml_collection_id, 0)
LEFT JOIN sys.column_encryption_keys AS k ON k.column_encryption_key_id = c.column_encryption_key_id
WHERE c.object_id = @id
ORDER BY c.column_id;

SELECT
	i.index_id,
	i.name,
	i.type,
	i.is_unique,
	i.is_primary_key,
	i.is_unique_constraint,
	i.fill_factor,
	i.is_padded,
	i.ignore_dup_key,
	i.allow_row_locks,
	i.allow_page_locks,
	i.filter_definition AS filter,
	ds.name AS data_space,
	(SELECT c.name FROM sys.index_columns AS ic JOIN sys.columns AS c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
	 WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.partition_ordinal = 1) AS partition_column,
	(SELECT MAX(p.data_compression_desc) FROM sys.partitions AS p WHERE p.object_id = i.object_id
	 AND p.index_id = i.index_id) AS compression,
	i.is_disabled,
	st.no_recompute,
	i.compression_delay,
	CAST(IIF(CHARINDEX(N',' + CAST(i.index_id AS nvarchar(10)) + N',', N',' + @sequential_keys) > 0, 1, 0) AS bit)
		AS sequential_key,
	hi.bucket_count
FROM sys.indexes AS i
LEFT JOIN sys.hash_indexes AS hi ON hi.object_id = i.object_id AND hi.index_id = i.index_id
LEFT JOIN sys.data_spaces AS ds ON ds.data_space_id = i.data_space_id
LEFT JOIN sys.stats AS st ON st.object_id = i.object_id AND st.stats_id = i.index_id
WHERE i.object_id = @id AND i.index_id > 0 AND i.is_hypothetical = 0
ORDER BY IIF(i.is_primary_key = 1, 0, 1), IIF(i.is_unique_constraint = 1, 0, 1), i.index_id;

SELECT ic.index_id, c.name, ic.key_ordinal, ic.is_descending_key
FROM sys.index_columns AS ic
JOIN sys.columns AS c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
WHERE ic.object_id = @id AND (ic.key_ordinal > 0 OR ic.is_included_column = 1)
ORDER BY ic.index_id, IIF(ic.key_ordinal = 0, 1, 0), ic.key_ordinal, ic.index_column_id;

SELECT
	fk.object_id,
	fk.name,
	OBJECT_SCHEMA_NAME(fk.referenced_object_id) AS referenced_schema,
	OBJECT_NAME(fk.referenced_object_id) AS referenced_table,
	fk.delete_referential_action_desc AS on_delete,
	fk.update_referential_action_desc AS on_update,
	fk.is_disabled,
	fk.is_not_trusted,
	fk.is_not_for_replication
FROM sys.foreign_keys AS fk
WHERE fk.parent_object_id = @id
ORDER BY fk.name;

SELECT fkc.constraint_object_id AS object_id, pc.name AS column_name, rc.name AS referenced_column
FROM sys.foreign_key_columns AS fkc
JOIN sys.columns AS pc ON pc.object_id = fkc.parent_object_id AND pc.column_id = fkc.parent_column_id
JOIN sys.columns AS rc ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id
WHERE fkc.parent_object_id = @id
ORDER BY fkc.constraint_object_id, fkc.constraint_column_id;

SELECT ck.name, ck.definition, ck.is_disabled, ck.is_not_trusted, ck.is_not_for_replication
FROM sys.check_constraints AS ck
WHERE ck.parent_object_id = @id
ORDER BY ck.name;
