-- name: security.schema_form
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the schema (without it, it reads as missing; the owners only those you can see).
--              Changing schemas (not this query): CREATE SCHEMA needs CREATE SCHEMA on the database; ALTER
--              AUTHORIZATION needs TAKE OWNERSHIP on the schema. Either way the owner given needs IMPERSONATE on a
--              user, membership in or ALTER on a role, or ALTER on an application role.
-- params: @name sysname (NULL: a new schema — only the owners)
-- result: 1) the schema, at most one row: name, owner, built_in (dbo, guest, INFORMATION_SCHEMA, sys, the fixed
--            roles' schemas)
--         2) who may own it: name (users, roles and application roles — not public, guest, sys or
--            INFORMATION_SCHEMA)
--         3) one row: objects — top-level objects (not constraints, triggers or table types' own rows),
--            user-defined types and XML schema collections in it (DROP SCHEMA fails while there are any); grants —
--            permissions granted or denied on the schema itself, which ALTER AUTHORIZATION drops
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT schema_id FROM sys.schemas WHERE @name IS NOT NULL AND name = @name);
SELECT s.name, USER_NAME(s.principal_id) AS owner,
	CAST(IIF(s.schema_id <= 4 OR s.schema_id BETWEEN 16384 AND 16399, 1, 0) AS bit) AS built_in
FROM sys.schemas AS s
WHERE s.schema_id = @id;

SELECT name FROM sys.database_principals
WHERE principal_id NOT IN (0, 2, 3, 4) AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R', 'A')
ORDER BY name;

SELECT CAST((SELECT COUNT(*) FROM sys.objects WHERE schema_id = @id AND parent_object_id = 0 AND type <> 'TT')
	+ (SELECT COUNT(*) FROM sys.types WHERE schema_id = @id AND is_user_defined = 1)
	+ (SELECT COUNT(*) FROM sys.xml_schema_collections WHERE schema_id = @id) AS int) AS objects,
	CAST((SELECT COUNT(*) FROM sys.database_permissions WHERE class = 3 AND major_id = @id) AS int) AS grants;
