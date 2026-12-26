-- name: security.policies_form
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: policies show with VIEW DEFINITION on them (or ALTER ANY SECURITY POLICY)
-- params: none
-- result: 1) security policies: schema, name, enabled, schema_bound, not_for_replication
--         2) their predicates: policy_schema, policy, kind (FILTER / BLOCK), operation (NULL: all;
--            AFTER INSERT / AFTER UPDATE / BEFORE UPDATE / BEFORE DELETE), table_schema, table, definition
--         3) inline table-valued functions a predicate can call: schema, name, parameter, type, schema_bound (one row
--            per parameter, in order; a function without parameters has one row with parameter NULL)
--         4) tables and schema-bound views a predicate can go on, with their columns: schema, table, column, type; at
--            most 5000
--         5) schemas: name
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;

SELECT SCHEMA_NAME(p.schema_id) AS [schema], p.name, p.is_enabled AS enabled, p.is_schema_bound AS schema_bound,
	p.is_not_for_replication AS not_for_replication
FROM sys.security_policies AS p
ORDER BY [schema], p.name;

SELECT SCHEMA_NAME(p.schema_id) AS policy_schema, p.name AS policy, r.predicate_type_desc AS kind,
	r.operation_desc AS operation, OBJECT_SCHEMA_NAME(r.target_object_id) AS table_schema,
	OBJECT_NAME(r.target_object_id) AS [table], r.predicate_definition AS definition
FROM sys.security_policies AS p
JOIN sys.security_predicates AS r ON r.object_id = p.object_id
ORDER BY policy_schema, policy, table_schema, [table], kind, operation;

SELECT SCHEMA_NAME(o.schema_id) AS [schema], o.name, pa.name AS parameter, TYPE_NAME(pa.user_type_id) AS type,
	CAST(OBJECTPROPERTY(o.object_id, N'IsSchemaBound') AS bit) AS schema_bound
FROM sys.objects AS o
LEFT JOIN sys.parameters AS pa ON pa.object_id = o.object_id AND pa.parameter_id > 0
WHERE o.type = 'IF' AND o.is_ms_shipped = 0
ORDER BY [schema], o.name, pa.parameter_id;

-- Tables (not FileTables or external tables) and schema-bound views take predicates.
SELECT TOP (5000) x.[schema], x.[table], x.[column], x.type
FROM (
	SELECT SCHEMA_NAME(t.schema_id) AS [schema], t.name AS [table], c.name AS [column], TYPE_NAME(c.user_type_id) AS type,
		c.column_id
	FROM sys.tables AS t
	JOIN sys.columns AS c ON c.object_id = t.object_id
	WHERE t.is_ms_shipped = 0 AND t.is_filetable = 0 AND t.is_external = 0
	UNION ALL
	SELECT SCHEMA_NAME(v.schema_id), v.name, c.name, TYPE_NAME(c.user_type_id), c.column_id
	FROM sys.views AS v
	JOIN sys.columns AS c ON c.object_id = v.object_id
	WHERE v.is_ms_shipped = 0 AND OBJECTPROPERTY(v.object_id, N'IsSchemaBound') = 1
) AS x
ORDER BY x.[schema], x.[table], x.column_id;

SELECT name FROM sys.schemas WHERE schema_id < 16384 AND name NOT IN (N'sys', N'INFORMATION_SCHEMA', N'guest')
ORDER BY name;
