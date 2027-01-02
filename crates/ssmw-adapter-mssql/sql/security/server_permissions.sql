-- name: security.server_permissions
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL Database has no server permissions to change)
-- permissions: VIEW ANY DEFINITION to see every entry (without it, only those where you are grantee, grantor or have
--              VIEW DEFINITION on the securable; set 5 says which). Changing them (not this query) needs CONTROL SERVER,
--              CONTROL on the securable or the grant option, in master.
-- params: @grantee sysname (one login's or server role's entries), or NULL and a securable: @class nvarchar(60) as
--         sys.fn_builtin_permissions names it, @name sysname (NULL for the server)
-- result: the sets of security.database_permissions, for the server: class 100 the server, 101 logins (type 'S', 'U', …)
--         and server roles ('R'), 105 endpoints, 108 availability groups; schema_name and column_name always NULL;
--         refused: 1 a fixed server role, 2 sa, 3 you
-- notes: public takes server permissions although it is a role every server has. An availability group's entry names its
--        replica's metadata id, not the group's.
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (
	SELECT principal_id FROM sys.server_principals WHERE name = @grantee AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R')
);
DROP TABLE IF EXISTS #ssmw_securables;
CREATE TABLE #ssmw_securables (
	class tinyint NOT NULL,
	id int NOT NULL,
	class_desc nvarchar(60) COLLATE DATABASE_DEFAULT NOT NULL,
	name sysname COLLATE DATABASE_DEFAULT NULL,
	type char(2) COLLATE DATABASE_DEFAULT NULL,
	owner_id int NULL,
	listed bit NOT NULL,
	PRIMARY KEY (class, id)
);
INSERT INTO #ssmw_securables (class, id, class_desc, name, type, owner_id, listed)
SELECT 100, 0, N'SERVER', NULL, NULL, NULL, 0
UNION ALL
SELECT 101, principal_id, IIF(type = 'R', N'SERVER ROLE', N'LOGIN'), name, type, owning_principal_id,
	IIF(is_fixed_role = 1 OR name LIKE N'##%', 0, 1)
FROM sys.server_principals
UNION ALL
SELECT 105, endpoint_id, N'ENDPOINT', name, NULL, principal_id, 1 FROM sys.endpoints
UNION ALL
SELECT 108, r.replica_metadata_id, N'AVAILABILITY GROUP', g.name, NULL, r.owner_sid_id, 1
FROM (
	SELECT replica_metadata_id, group_id, SUSER_ID(SUSER_SNAME(owner_sid)) AS owner_sid_id
	FROM sys.availability_replicas
	WHERE replica_metadata_id IS NOT NULL
) AS r
JOIN sys.availability_groups AS g ON g.group_id = r.group_id;

DECLARE @on_class tinyint, @on_id int, @owner int;
IF @grantee IS NULL
	SELECT @on_class = class, @on_id = id, @owner = owner_id FROM #ssmw_securables
	WHERE class_desc = @class AND (@name IS NULL AND class = 100 OR name = @name);

SELECT g.name AS grantee, s.class, CAST(NULL AS sysname) AS schema_name, s.name, s.type,
	CAST(NULL AS sysname) AS column_name, p.permission_name, p.state, r.name AS grantor
FROM sys.server_permissions AS p
JOIN #ssmw_securables AS s ON s.class = p.class AND s.id = p.major_id
JOIN sys.server_principals AS g ON g.principal_id = p.grantee_principal_id
JOIN sys.server_principals AS r ON r.principal_id = p.grantor_principal_id
WHERE p.grantee_principal_id = @id OR (@grantee IS NULL AND p.class = @on_class AND p.major_id = @on_id)
ORDER BY s.class, s.name, g.name, p.permission_name
OPTION (RECOMPILE);

SELECT p.name, p.type,
	CAST(CASE
		WHEN p.is_fixed_role = 1 THEN 1
		WHEN p.sid = 0x01 THEN 2
		WHEN p.principal_id = SUSER_ID() THEN 3
		ELSE 0 END AS tinyint) AS refused,
	CAST(IIF(p.principal_id = @owner, 1, 0) AS bit) AS owner,
	CAST(IIF(p.type IN ('S', 'U', 'E') AND p.sid <> 0x01, 1, 0) AS bit) AS impersonable
FROM sys.server_principals AS p
WHERE p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R') AND (p.principal_id = @id OR @grantee IS NULL)
	-- SQL Server's own ##…## logins only where they have an entry.
	AND (p.principal_id = @id OR p.name NOT LIKE N'##%' OR EXISTS (
		SELECT 1 FROM sys.server_permissions AS e
		WHERE e.grantee_principal_id = p.principal_id AND e.class = @on_class AND e.major_id = @on_id))
ORDER BY p.name;

SELECT class, CAST(NULL AS sysname) AS schema_name, name, type, CAST(IIF(owner_id = @id, 1, 0) AS bit) AS owned
FROM #ssmw_securables
WHERE listed = 1 AND @id IS NOT NULL
ORDER BY class, name;

SELECT class_desc, permission_name FROM sys.fn_builtin_permissions(DEFAULT)
WHERE class_desc IN (N'SERVER', N'LOGIN', N'SERVER ROLE', N'ENDPOINT', N'AVAILABILITY GROUP')
ORDER BY class_desc, permission_name;

SELECT CAST(IIF(@id IS NULL AND @on_id IS NULL, 0, 1) AS bit) AS found,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW ANY DEFINITION'), 0) AS bit) AS sees_all,
	(SELECT COUNT(*) FROM sys.server_permissions
		WHERE grantee_principal_id = @id AND class NOT IN (100, 101, 105, 108)) AS others,
	s.class, CAST(NULL AS sysname) AS schema_name, s.name, s.type
FROM (SELECT 1 AS one) AS o
LEFT JOIN #ssmw_securables AS s ON s.class = @on_class AND s.id = @on_id;
DROP TABLE #ssmw_securables;
