-- name: script.schema
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the schema
-- params: @name sysname
-- result (one row when it exists): name, owner, built_in (dbo, guest, INFORMATION_SCHEMA, sys, fixed roles' schemas)
SELECT s.name, USER_NAME(s.principal_id) AS owner,
	CAST(IIF(s.schema_id <= 4 OR s.schema_id BETWEEN 16384 AND 16399, 1, 0) AS bit) AS built_in
FROM sys.schemas AS s
WHERE s.name = @name;
