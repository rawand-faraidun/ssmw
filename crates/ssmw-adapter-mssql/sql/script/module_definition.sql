-- name: script.module_definition
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the object; without it (or for WITH ENCRYPTION modules) definition is NULL
-- params: @schema sysname, @name sysname, @database_trigger bit
-- result: one row when the object exists: definition (NULL if encrypted, not visible or CLR), uses_ansi_nulls,
--         uses_quoted_identifier, is_clr, is_disabled (triggers), parent_schema / parent_name (DML triggers)
SET LOCK_TIMEOUT 5000;
WITH target AS (
	SELECT CASE
		WHEN @database_trigger = 1
			THEN (SELECT t.object_id FROM sys.triggers AS t WHERE t.parent_class = 0 AND t.name = @name)
		ELSE OBJECT_ID(QUOTENAME(@schema) + N'.' + QUOTENAME(@name))
	END AS object_id
)
SELECT
	OBJECT_DEFINITION(target.object_id) AS definition,
	COALESCE(m.uses_ansi_nulls, CAST(1 AS bit)) AS uses_ansi_nulls,
	COALESCE(m.uses_quoted_identifier, CAST(1 AS bit)) AS uses_quoted_identifier,
	CAST(IIF(am.object_id IS NULL, 0, 1) AS bit) AS is_clr,
	COALESCE(tr.is_disabled, CAST(0 AS bit)) AS is_disabled,
	OBJECT_SCHEMA_NAME(tr.parent_id) AS parent_schema,
	OBJECT_NAME(tr.parent_id) AS parent_name
FROM target
LEFT JOIN sys.sql_modules AS m ON m.object_id = target.object_id
LEFT JOIN sys.assembly_modules AS am ON am.object_id = target.object_id
LEFT JOIN sys.triggers AS tr ON tr.object_id = target.object_id AND tr.parent_class = 1
WHERE target.object_id IS NOT NULL
	AND (m.object_id IS NOT NULL OR am.object_id IS NOT NULL OR EXISTS (
		SELECT 1 FROM sys.triggers AS d WHERE d.object_id = target.object_id
	));
