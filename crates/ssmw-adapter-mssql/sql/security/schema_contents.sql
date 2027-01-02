-- name: security.schema_contents
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the schema (without it, only what you can see). Moving (not this query) needs CONTROL
--              on the object and ALTER on the schema it goes to.
-- params: @schema sysname
-- result: 1) what ALTER SCHEMA … TRANSFER can move out of the schema: class (1 object, 6 type, 10 XML schema
--            collection), type (sys.objects.type; 'TT' a table type, 'T' an alias or CLR type, 'XS'), name, grants
--            (permissions on it and its columns, which a move drops), used_by (other modules, constraints and computed
--            columns whose text names it), bound (another object is schema-bound to it: SQL Server refuses, 15348)
--         2) the schemas it can move to: name (all but this one, sys and INFORMATION_SCHEMA)
-- notes: constraints, triggers and indexes move with their table. A reference inside the object itself or in its own
--        constraints and computed columns doesn't count.
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT schema_id FROM sys.schemas WHERE name = @schema);

WITH things AS (
	SELECT 1 AS class, RTRIM(o.type) AS type, o.name, o.object_id AS id
	FROM sys.objects AS o
	WHERE o.schema_id = @id AND o.parent_object_id = 0 AND o.is_ms_shipped = 0 AND o.type NOT IN ('TT', 'S', 'IT')
	UNION ALL
	SELECT 6, IIF(t.is_table_type = 1, 'TT', 'T'), t.name, t.user_type_id
	FROM sys.types AS t
	WHERE t.schema_id = @id AND t.is_user_defined = 1
	UNION ALL
	SELECT 10, 'XS', x.name, x.xml_collection_id
	FROM sys.xml_schema_collections AS x
	WHERE x.schema_id = @id
),
uses AS (
	SELECT d.referenced_class AS class, d.referenced_id AS id, COUNT(DISTINCT d.referencing_id) AS used_by,
		MAX(CAST(d.is_schema_bound_reference AS int)) AS bound
	FROM sys.sql_expression_dependencies AS d
	LEFT JOIN sys.objects AS r ON d.referencing_class = 1 AND r.object_id = d.referencing_id
	WHERE d.referenced_id IS NOT NULL AND NOT (d.referenced_class = 1
		AND (d.referencing_id = d.referenced_id OR ISNULL(r.parent_object_id, 0) = d.referenced_id))
	GROUP BY d.referenced_class, d.referenced_id
),
grants AS (
	SELECT p.class, p.major_id AS id, COUNT(*) AS grants
	FROM sys.database_permissions AS p
	WHERE p.class IN (1, 6, 10)
	GROUP BY p.class, p.major_id
)
SELECT t.class, t.type, t.name, ISNULL(g.grants, 0) AS grants, ISNULL(u.used_by, 0) AS used_by,
	CAST(IIF(t.class = 1, ISNULL(u.bound, 0), 0) AS bit) AS bound
FROM things AS t
LEFT JOIN uses AS u ON u.class = t.class AND u.id = t.id
LEFT JOIN grants AS g ON g.class = t.class AND g.id = t.id
ORDER BY t.name, t.class;

SELECT name FROM sys.schemas WHERE schema_id NOT IN (3, 4) AND schema_id <> @id ORDER BY name;
