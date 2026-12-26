-- name: script.synonym
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the synonym
-- params: @schema sysname, @name sysname
-- result (one row when it exists): name, schema_name, part_server, part_database, part_schema, part_object — the
--         target's name parts (PARSENAME; NULL where left out), re-quoted by the caller
SELECT y.name, SCHEMA_NAME(y.schema_id) AS schema_name,
	PARSENAME(y.base_object_name, 4) AS part_server, PARSENAME(y.base_object_name, 3) AS part_database,
	PARSENAME(y.base_object_name, 2) AS part_schema, PARSENAME(y.base_object_name, 1) AS part_object
FROM sys.synonyms AS y
WHERE y.schema_id = SCHEMA_ID(@schema) AND y.name = @name;
