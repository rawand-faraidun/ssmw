-- name: security.database_permissions
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the database to see every entry (without it, only those where you are grantee,
--              grantor or have VIEW DEFINITION on the securable; set 5 says which). Changing them (not this query)
--              needs CONTROL on the securable or the grant option, and ALTER ANY USER-style rights to use AS.
-- params: @grantee sysname (one principal's entries on everything), or NULL and a securable: @class nvarchar(60) as
--         sys.fn_builtin_permissions names it, @schema sysname, @name sysname (NULL for the database)
-- result: 1) the explicit entries on what the page shows: grantee, class (sys.database_permissions'), schema_name, name,
--            type (sys.objects.type; 'R' and 'A' for roles), column_name, permission_name, state (G, W, D, R), grantor
--         2) the grantee, or everyone who could have permissions on the securable: name, type, refused (0 no, 1 a fixed
--            role, 2 dbo / sys / INFORMATION_SCHEMA, 3 you), owner (of the securable), impersonable (a SQL, Windows or
--            Entra user EXECUTE AS USER takes: no role, group, certificate user)
--         3) a grantee only: what there is to give permissions on: class, schema_name, name, type, owned (the grantee
--            owns it, directly or through its schema: SQL Server takes no permissions for it there, 4624)
--         4) sys.fn_builtin_permissions for these classes: class_desc, permission_name (not CREATE DATABASE outside
--            master, nor assemblies on Azure SQL Database, which refuse them)
--         5) one row: found (the grantee or the securable), sees_all, others (a grantee's entries on message types,
--            contracts, routes and other classes that set 1 leaves out); class, schema_name, name, type: the securable
--         6) an object only: its columns: name
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (
	SELECT principal_id FROM sys.database_principals
	WHERE name = @grantee AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R', 'A')
);
DROP TABLE IF EXISTS #ssmw_securables;
CREATE TABLE #ssmw_securables (
	class tinyint NOT NULL,
	id int NOT NULL,
	class_desc nvarchar(60) COLLATE DATABASE_DEFAULT NOT NULL,
	schema_name sysname COLLATE DATABASE_DEFAULT NULL,
	name sysname COLLATE DATABASE_DEFAULT NULL,
	type char(2) COLLATE DATABASE_DEFAULT NULL,
	owner_id int NULL,
	listed bit NOT NULL,
	PRIMARY KEY (class, id)
);
INSERT INTO #ssmw_securables (class, id, class_desc, schema_name, name, type, owner_id, listed)
SELECT 0, 0, N'DATABASE', NULL, NULL, NULL, NULL, 0
UNION ALL
SELECT 1, o.object_id, N'OBJECT', s.name, o.name, o.type, COALESCE(o.principal_id, s.principal_id),
	IIF(o.is_ms_shipped = 0 AND o.type IN ('U', 'V', 'P', 'PC', 'FN', 'FS', 'TF', 'FT', 'IF', 'AF', 'SN', 'SO', 'SQ'), 1, 0)
FROM sys.objects AS o
JOIN sys.schemas AS s ON s.schema_id = o.schema_id
UNION ALL
SELECT 3, schema_id, N'SCHEMA', NULL, name, NULL, principal_id, 1 FROM sys.schemas
UNION ALL
SELECT 4, principal_id, CASE type WHEN 'R' THEN N'ROLE' WHEN 'A' THEN N'APPLICATION ROLE' ELSE N'USER' END, NULL, name,
	type, owning_principal_id, IIF(principal_id > 4 AND is_fixed_role = 0, 1, 0)
FROM sys.database_principals
UNION ALL
SELECT 5, assembly_id, N'ASSEMBLY', NULL, name, NULL, principal_id, is_user_defined FROM sys.assemblies
UNION ALL
SELECT 6, t.user_type_id, N'TYPE', s.name, t.name, NULL, COALESCE(t.principal_id, s.principal_id), 1
FROM sys.types AS t
JOIN sys.schemas AS s ON s.schema_id = t.schema_id
WHERE t.is_user_defined = 1
UNION ALL
SELECT 10, x.xml_collection_id, N'XML SCHEMA COLLECTION', s.name, x.name, NULL, COALESCE(x.principal_id, s.principal_id), 1
FROM sys.xml_schema_collections AS x
JOIN sys.schemas AS s ON s.schema_id = x.schema_id
WHERE x.schema_id <> 4
UNION ALL
SELECT 24, symmetric_key_id, N'SYMMETRIC KEY', NULL, name, NULL, principal_id, IIF(name LIKE N'##%', 0, 1)
FROM sys.symmetric_keys
UNION ALL
SELECT 25, certificate_id, N'CERTIFICATE', NULL, name, NULL, principal_id, 1 FROM sys.certificates
UNION ALL
SELECT 26, asymmetric_key_id, N'ASYMMETRIC KEY', NULL, name, NULL, principal_id, 1 FROM sys.asymmetric_keys;

DECLARE @on_class tinyint, @on_id int, @owner int;
IF @grantee IS NULL
	SELECT @on_class = class, @on_id = id, @owner = owner_id FROM #ssmw_securables
	WHERE class_desc = @class AND (@name IS NULL AND class = 0 OR name = @name)
		AND (@schema IS NULL AND schema_name IS NULL OR schema_name = @schema);

SELECT USER_NAME(p.grantee_principal_id) AS grantee, s.class, s.schema_name, s.name, s.type, c.name AS column_name,
	p.permission_name, p.state, USER_NAME(p.grantor_principal_id) AS grantor
FROM sys.database_permissions AS p
JOIN #ssmw_securables AS s ON s.class = p.class AND s.id = p.major_id
LEFT JOIN sys.columns AS c ON p.class = 1 AND p.minor_id > 0 AND c.object_id = p.major_id AND c.column_id = p.minor_id
WHERE p.grantee_principal_id = @id OR (@grantee IS NULL AND p.class = @on_class AND p.major_id = @on_id)
ORDER BY s.class, s.schema_name, s.name, grantee, p.permission_name, c.column_id
OPTION (RECOMPILE);

SELECT p.name, p.type,
	CAST(CASE
		WHEN p.is_fixed_role = 1 THEN 1
		WHEN p.principal_id IN (1, 3, 4) THEN 2
		WHEN p.principal_id = DATABASE_PRINCIPAL_ID() THEN 3
		ELSE 0 END AS tinyint) AS refused,
	CAST(IIF(p.principal_id = @owner, 1, 0) AS bit) AS owner,
	CAST(IIF(p.type IN ('S', 'U', 'E') AND p.sid IS NOT NULL AND p.principal_id > 4, 1, 0) AS bit) AS impersonable
FROM sys.database_principals AS p
WHERE p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R', 'A') AND (p.principal_id = @id OR @grantee IS NULL)
ORDER BY p.name;

SELECT class, schema_name, name, type, CAST(IIF(owner_id = @id, 1, 0) AS bit) AS owned FROM #ssmw_securables
WHERE listed = 1 AND @id IS NOT NULL
ORDER BY class, schema_name, name;

SELECT class_desc, permission_name FROM sys.fn_builtin_permissions(DEFAULT)
WHERE class_desc IN (N'DATABASE', N'SCHEMA', N'OBJECT', N'TYPE', N'XML SCHEMA COLLECTION', N'USER', N'ROLE',
		N'APPLICATION ROLE', N'ASSEMBLY', N'CERTIFICATE', N'ASYMMETRIC KEY', N'SYMMETRIC KEY')
	AND NOT (permission_name = N'CREATE DATABASE' AND DB_ID() <> 1)
	AND NOT (permission_name = N'CREATE ASSEMBLY' AND CAST(SERVERPROPERTY('EngineEdition') AS int) = 5)
ORDER BY class_desc, permission_name;

SELECT CAST(IIF(@id IS NULL AND @on_id IS NULL, 0, 1) AS bit) AS found,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DEFINITION'), 0) AS bit) AS sees_all,
	(SELECT COUNT(*) FROM sys.database_permissions
		WHERE grantee_principal_id = @id AND class NOT IN (0, 1, 3, 4, 5, 6, 10, 24, 25, 26)) AS others,
	s.class, s.schema_name, s.name, s.type
FROM (SELECT 1 AS one) AS o
LEFT JOIN #ssmw_securables AS s ON s.class = @on_class AND s.id = @on_id;

SELECT name FROM sys.columns WHERE @on_class = 1 AND object_id = @on_id ORDER BY column_id;
DROP TABLE #ssmw_securables;
