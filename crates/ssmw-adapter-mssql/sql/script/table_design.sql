-- name: script.table_design
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: none; without VIEW DEFINITION less is listed
-- params: @schema sysname, @name sysname (@name NULL: a new table)
-- result 1 (one row): collation (the database's), can_change (ALTER on the table; for a new one CREATE TABLE)
-- result 2 (schemas a table can be made in): name
-- result 3 (alias types): schema, name, max_length, precision, scale, is_nullable
-- result 4 (the table's triggers): name, instead_of, is_disabled, events ('INSERT, UPDATE')
-- result 5 (foreign keys of other tables that point here): object_id, schema, table, name, on_delete, on_update,
--          is_disabled, is_not_trusted, is_not_for_replication
-- result 6 (their columns, in order): object_id, column_name, referenced_column
-- result 7 (tables a foreign key can point at): schema, name
SET LOCK_TIMEOUT 5000;
DECLARE @id int = OBJECT_ID(QUOTENAME(@schema) + N'.' + QUOTENAME(@name), N'U');
SELECT
	CAST(DATABASEPROPERTYEX(DB_NAME(), 'Collation') AS sysname) AS collation,
	CAST(CASE
		WHEN @name IS NULL THEN HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'CREATE TABLE')
		ELSE HAS_PERMS_BY_NAME(QUOTENAME(@schema) + N'.' + QUOTENAME(@name), N'OBJECT', N'ALTER')
	END AS bit) AS can_change;

SELECT s.name
FROM sys.schemas AS s
WHERE s.name NOT IN (N'sys', N'INFORMATION_SCHEMA', N'guest')
	AND NOT EXISTS (SELECT 1 FROM sys.database_principals AS p WHERE p.is_fixed_role = 1 AND p.name = s.name)
ORDER BY s.name;

SELECT SCHEMA_NAME(t.schema_id) AS [schema], t.name, t.max_length, t.precision, t.scale, t.is_nullable
FROM sys.types AS t
WHERE t.is_user_defined = 1 AND t.is_table_type = 0 AND t.is_assembly_type = 0
ORDER BY [schema], t.name;

SELECT
	t.name,
	t.is_instead_of_trigger AS instead_of,
	t.is_disabled,
	STUFF((SELECT N', ' + e.type_desc FROM sys.trigger_events AS e WHERE e.object_id = t.object_id
		ORDER BY e.type FOR XML PATH(N''), TYPE).value(N'.', N'nvarchar(200)'), 1, 2, N'') AS events
FROM sys.triggers AS t
WHERE t.parent_id = @id
ORDER BY t.name;

SELECT
	fk.object_id,
	OBJECT_SCHEMA_NAME(fk.parent_object_id) AS [schema],
	OBJECT_NAME(fk.parent_object_id) AS [table],
	fk.name,
	fk.delete_referential_action_desc AS on_delete,
	fk.update_referential_action_desc AS on_update,
	fk.is_disabled,
	fk.is_not_trusted,
	fk.is_not_for_replication
FROM sys.foreign_keys AS fk
WHERE fk.referenced_object_id = @id AND fk.parent_object_id <> @id
ORDER BY [schema], [table], fk.name;

SELECT fkc.constraint_object_id AS object_id, pc.name AS column_name, rc.name AS referenced_column
FROM sys.foreign_key_columns AS fkc
JOIN sys.columns AS pc ON pc.object_id = fkc.parent_object_id AND pc.column_id = fkc.parent_column_id
JOIN sys.columns AS rc ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id
WHERE fkc.referenced_object_id = @id AND fkc.parent_object_id <> @id
ORDER BY fkc.constraint_object_id, fkc.constraint_column_id;

SELECT SCHEMA_NAME(t.schema_id) AS [schema], t.name
FROM sys.tables AS t
WHERE t.is_ms_shipped = 0
ORDER BY [schema], t.name;
