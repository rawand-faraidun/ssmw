-- name: security.securables_form
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the database to see every entry (without it, only those where you are grantee,
--              grantor or have VIEW DEFINITION on the securable; set 5 says which). Changing them (not this query)
--              needs CONTROL on the securable or the grant option, and ALTER ANY USER-style rights to use AS.
-- params: @grantee sysname
-- result: 1) the grantee's explicit entries on the database (class 0), objects (1, with column_name for column
--            entries) and schemas (3): class, schema_name, name, object_type, column_name, permission_name, state
--            (G, W, D, R), grantor
--         2) schemas: name, owned   3) objects: schema_name, name, type, owned (tables, views, procedures,
--            functions, CLR aggregates, synonyms, sequences, queues; owned: the grantee owns it — directly, or
--            through its schema — so SQL Server takes no permissions for it there, 4624)
--         4) sys.fn_builtin_permissions for DATABASE, SCHEMA and OBJECT: class_desc, permission_name (not CREATE
--            DATABASE outside master, nor assemblies on Azure SQL Database, which refuse them)
--         5) one row: found, refused (0 no, 1 a fixed role, 2 dbo / sys / INFORMATION_SCHEMA, 3 you), sees_all,
--            impersonable (a SQL, Windows or Entra user EXECUTE AS USER takes: no role, group, certificate user)
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (
	SELECT principal_id FROM sys.database_principals
	WHERE name = @grantee AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R', 'A')
);
SELECT p.class, s.name AS schema_name, COALESCE(o.name, sc.name) AS name, o.type AS object_type,
	c.name AS column_name, p.permission_name, p.state, USER_NAME(p.grantor_principal_id) AS grantor
FROM sys.database_permissions AS p
LEFT JOIN sys.objects AS o ON p.class = 1 AND o.object_id = p.major_id
LEFT JOIN sys.schemas AS s ON s.schema_id = o.schema_id
LEFT JOIN sys.schemas AS sc ON p.class = 3 AND sc.schema_id = p.major_id
LEFT JOIN sys.columns AS c ON p.class = 1 AND p.minor_id > 0 AND c.object_id = p.major_id AND c.column_id = p.minor_id
WHERE p.grantee_principal_id = @id AND p.class IN (0, 1, 3) AND (p.class <> 1 OR o.object_id IS NOT NULL)
ORDER BY p.class, schema_name, name, p.permission_name, column_name;

SELECT name, CAST(IIF(principal_id = @id, 1, 0) AS bit) AS owned FROM sys.schemas ORDER BY name;

SELECT s.name AS schema_name, o.name, o.type,
	CAST(IIF(COALESCE(o.principal_id, s.principal_id) = @id, 1, 0) AS bit) AS owned
FROM sys.objects AS o
JOIN sys.schemas AS s ON s.schema_id = o.schema_id
WHERE o.type IN ('U', 'V', 'P', 'PC', 'FN', 'FS', 'TF', 'FT', 'IF', 'AF', 'SN', 'SO', 'SQ') AND o.is_ms_shipped = 0
ORDER BY s.name, o.name;

SELECT class_desc, permission_name FROM sys.fn_builtin_permissions(DEFAULT)
WHERE class_desc IN (N'DATABASE', N'SCHEMA', N'OBJECT')
	AND NOT (permission_name = N'CREATE DATABASE' AND DB_ID() <> 1)
	AND NOT (permission_name = N'CREATE ASSEMBLY' AND CAST(SERVERPROPERTY('EngineEdition') AS int) = 5)
ORDER BY class_desc, permission_name;

SELECT CAST(IIF(@id IS NULL, 0, 1) AS bit) AS found,
	CAST(CASE
		WHEN EXISTS (SELECT 1 FROM sys.database_principals WHERE principal_id = @id AND is_fixed_role = 1) THEN 1
		WHEN @id IN (1, 3, 4) THEN 2
		WHEN @id = DATABASE_PRINCIPAL_ID() THEN 3
		ELSE 0 END AS tinyint) AS refused,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DEFINITION'), 0) AS bit) AS sees_all,
	-- EXECUTE AS USER takes SQL, Windows and Entra users only: no roles, groups, certificate or key users.
	CAST(IIF(EXISTS (
		SELECT 1 FROM sys.database_principals WHERE principal_id = @id AND type IN ('S', 'U', 'E') AND sid IS NOT NULL
	), 1, 0) AS bit) AS impersonable;
