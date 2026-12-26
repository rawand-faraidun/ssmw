-- name: security.database_role_form
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION (without it only the principals you can see). Changing roles (not this query) needs
--              CREATE ROLE / ALTER on the role (ALTER ANY ROLE), and for fixed roles membership in db_owner.
-- params: @name sysname (NULL: a new role — only the lists)
-- result: 1) the role, at most one row: name, owner, built_in (public, the fixed roles, and Azure SQL Database's
--            dbmanager / loginmanager in master), public
--         2) its members: name, pinned (dbo in db_owner: SQL Server never takes it out)   3) who may be a member: name (users and user-defined roles — not dbo, guest,
--            sys, INFORMATION_SCHEMA, public or the fixed roles, which can't be added)   4) who may own it: name
--            (users, roles and application roles)   5) owned schemas: name (dropping the role fails until they get another owner)
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT principal_id FROM sys.database_principals WHERE @name IS NOT NULL AND name = @name AND type = 'R');
SELECT p.name, USER_NAME(p.owning_principal_id) AS owner,
	CAST(IIF(p.is_fixed_role = 1 OR p.principal_id = 0
		OR (CAST(SERVERPROPERTY('EngineEdition') AS int) = 5 AND DB_ID() = 1
			AND p.name IN (N'dbmanager', N'loginmanager')), 1, 0) AS bit) AS built_in,
	CAST(IIF(p.principal_id = 0, 1, 0) AS bit) AS [public]
FROM sys.database_principals AS p
WHERE p.principal_id = @id;

SELECT m.name, CAST(IIF(m.principal_id = 1, 1, 0) AS bit) AS pinned FROM sys.database_role_members AS rm
JOIN sys.database_principals AS m ON m.principal_id = rm.member_principal_id
WHERE rm.role_principal_id = @id
ORDER BY m.name;

SELECT name FROM sys.database_principals
WHERE principal_id > 4 AND is_fixed_role = 0 AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R')
ORDER BY name;

SELECT name FROM sys.database_principals
WHERE principal_id NOT IN (0, 2, 3, 4) AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K', 'R', 'A')
ORDER BY name;

SELECT name FROM sys.schemas WHERE principal_id = @id ORDER BY name;
