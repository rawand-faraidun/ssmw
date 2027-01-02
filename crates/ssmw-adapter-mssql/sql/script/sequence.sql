-- name: script.sequence
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the sequence
-- params: @schema sysname, @name sysname
-- result (one row when it exists): name, schema_name, type_schema, type_name, user_type (alias type), precision,
--         scale, start_value, increment, minimum_value, maximum_value (as text), is_cycling, is_cached, cache_size
--         (NULL: SQL Server's default)
SELECT q.name, SCHEMA_NAME(q.schema_id) AS schema_name, SCHEMA_NAME(t.schema_id) AS type_schema, t.name AS type_name,
	t.is_user_defined AS user_type, q.precision, q.scale,
	CONVERT(nvarchar(64), q.start_value) AS start_value, CONVERT(nvarchar(64), q.increment) AS increment,
	CONVERT(nvarchar(64), q.minimum_value) AS minimum_value, CONVERT(nvarchar(64), q.maximum_value) AS maximum_value,
	q.is_cycling, q.is_cached, q.cache_size
FROM sys.sequences AS q
JOIN sys.types AS t ON t.user_type_id = q.user_type_id
WHERE q.schema_id = SCHEMA_ID(@schema) AND q.name = @name;
