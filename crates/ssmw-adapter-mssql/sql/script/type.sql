-- name: script.type
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the type
-- params: @schema sysname, @name sysname
-- result (one row when it exists): name, schema_name, is_table_type, is_assembly_type, base_name (the system type
--         of an alias type), max_length, precision, scale, is_nullable, bound (a default or rule bound with the
--         deprecated sp_bindefault / sp_bindrule, which SSMW doesn't script)
SELECT t.name, SCHEMA_NAME(t.schema_id) AS schema_name, t.is_table_type, t.is_assembly_type, b.name AS base_name,
	t.max_length, t.precision, t.scale, t.is_nullable,
	CAST(IIF(t.default_object_id <> 0 OR t.rule_object_id <> 0, 1, 0) AS bit) AS bound
FROM sys.types AS t
LEFT JOIN sys.types AS b ON b.user_type_id = t.system_type_id
WHERE t.is_user_defined = 1 AND t.schema_id = SCHEMA_ID(@schema) AND t.name = @name;
