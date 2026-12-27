-- name: script.type
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the type
-- params: @schema sysname, @name sysname
-- result 1 (one row when it exists): name, schema_name, is_table_type, is_assembly_type, base_name (the system type
--         of an alias type), max_length, precision, scale, is_nullable, bound (a default or rule bound with the
--         deprecated sp_bindefault / sp_bindrule, which SSMW doesn't script), is_memory_optimized, unsupported (why a
--         table type can't be scripted, else NULL)
-- result 2 to 5 (table types; empty for the others): columns, indexes and keys, index columns and check constraints as
--         results 2, 3, 4 and 7 of script.table_definition name them, without what a table type can't have. The checks
--         are in the order they were written.
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT type_table_object_id FROM sys.table_types WHERE schema_id = SCHEMA_ID(@schema) AND name = @name);
DECLARE @db_collation sysname = CAST(DATABASEPROPERTYEX(DB_NAME(), 'Collation') AS sysname);
SELECT t.name, SCHEMA_NAME(t.schema_id) AS schema_name, t.is_table_type, t.is_assembly_type, b.name AS base_name,
	t.max_length, t.precision, t.scale, t.is_nullable,
	CAST(IIF(t.default_object_id <> 0 OR t.rule_object_id <> 0, 1, 0) AS bit) AS bound,
	(SELECT tt.is_memory_optimized FROM sys.table_types AS tt WHERE tt.user_type_id = t.user_type_id)
		AS is_memory_optimized,
	CASE
		WHEN ISNULL(HAS_PERMS_BY_NAME(QUOTENAME(@schema) + N'.' + QUOTENAME(@name), N'TYPE', N'VIEW DEFINITION'), 0) = 0
			THEN N'table types you lack VIEW DEFINITION on'
		WHEN EXISTS (SELECT 1 FROM sys.columns AS c LEFT JOIN sys.types AS ty ON ty.user_type_id = c.user_type_id
			LEFT JOIN sys.xml_schema_collections AS x ON x.xml_collection_id = c.xml_collection_id
			WHERE c.object_id = @id AND (ty.user_type_id IS NULL OR (c.xml_collection_id <> 0 AND x.name IS NULL)))
			THEN N'columns whose type you can''t see'
	END AS unsupported
FROM sys.types AS t
LEFT JOIN sys.types AS b ON b.user_type_id = t.system_type_id
WHERE t.is_user_defined = 1 AND t.schema_id = SCHEMA_ID(@schema) AND t.name = @name;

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
	cc.definition AS computed,
	cc.is_persisted,
	IIF(c.collation_name <> @db_collation AND ty.is_user_defined = 0, c.collation_name, NULL) AS collation,
	dc.name AS default_name,
	dc.definition AS default_definition,
	c.is_rowguidcol,
	mc.masking_function AS mask,
	SCHEMA_NAME(x.schema_id) AS xml_schema,
	x.name AS xml_collection,
	c.is_xml_document
FROM sys.columns AS c
LEFT JOIN sys.types AS ty ON ty.user_type_id = c.user_type_id
LEFT JOIN sys.identity_columns AS idc ON idc.object_id = c.object_id AND idc.column_id = c.column_id
LEFT JOIN sys.computed_columns AS cc ON cc.object_id = c.object_id AND cc.column_id = c.column_id
LEFT JOIN sys.default_constraints AS dc ON dc.parent_object_id = c.object_id AND dc.parent_column_id = c.column_id
LEFT JOIN sys.masked_columns AS mc ON mc.object_id = c.object_id AND mc.column_id = c.column_id AND mc.is_masked = 1
LEFT JOIN sys.xml_schema_collections AS x ON x.xml_collection_id = NULLIF(c.xml_collection_id, 0)
WHERE c.object_id = @id
ORDER BY c.column_id;

SELECT i.index_id, i.name, i.type, i.is_unique, i.is_primary_key, i.is_unique_constraint, i.ignore_dup_key,
	i.filter_definition AS filter, hi.bucket_count
FROM sys.indexes AS i
LEFT JOIN sys.hash_indexes AS hi ON hi.object_id = i.object_id AND hi.index_id = i.index_id
WHERE i.object_id = @id AND i.index_id > 0
ORDER BY IIF(i.is_primary_key = 1, 0, 1), IIF(i.is_unique_constraint = 1, 0, 1), i.index_id;

SELECT ic.index_id, c.name, ic.key_ordinal, ic.is_descending_key
FROM sys.index_columns AS ic
JOIN sys.columns AS c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
WHERE ic.object_id = @id AND (ic.key_ordinal > 0 OR ic.is_included_column = 1)
ORDER BY ic.index_id, IIF(ic.key_ordinal = 0, 1, 0), ic.key_ordinal, ic.index_column_id;

SELECT ck.definition
FROM sys.check_constraints AS ck
WHERE ck.parent_object_id = @id
ORDER BY ck.definition; -- their names and ids are made up anew each time
