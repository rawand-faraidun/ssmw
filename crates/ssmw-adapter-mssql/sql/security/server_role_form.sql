-- name: security.server_role_form
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL Database has no Server Roles folder)
-- scope: server
-- permissions: VIEW ANY DEFINITION (without it only the roles and logins you can see, and their members partly).
--              Changing roles (not this query) needs CREATE SERVER ROLE, ALTER on the role (ALTER ANY SERVER ROLE,
--              securityadmin or CONTROL SERVER) for user-defined roles, and membership in a fixed role (or sysadmin)
--              to change its members.
-- params: @name sysname (NULL: a new role — only the lists)
-- result: 1) the role, at most one row: name, owner, built_in (public and the fixed roles), public
--         2) its members: name, pinned (sa in sysadmin: SQL Server never takes it out)
--         3) who may be a member: name (logins and user-defined server roles — not sa, public, the fixed roles or
--            SQL Server's own ##…## logins)   4) who may own it: name (logins and user-defined server roles)
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT principal_id FROM sys.server_principals WHERE @name IS NOT NULL AND name = @name AND type = 'R');
SELECT p.name, SUSER_NAME(p.owning_principal_id) AS owner,
	CAST(IIF(p.is_fixed_role = 1 OR p.principal_id = 2, 1, 0) AS bit) AS built_in,
	CAST(IIF(p.principal_id = 2, 1, 0) AS bit) AS [public]
FROM sys.server_principals AS p
WHERE p.principal_id = @id;

SELECT m.name, CAST(IIF(m.principal_id = 1, 1, 0) AS bit) AS pinned FROM sys.server_role_members AS rm
JOIN sys.server_principals AS m ON m.principal_id = rm.member_principal_id
WHERE rm.role_principal_id = @id
ORDER BY m.name;

SELECT name FROM sys.server_principals
WHERE (type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K') AND name NOT LIKE N'##%##' AND principal_id <> 1)
	OR (type = 'R' AND is_fixed_role = 0 AND principal_id <> 2)
ORDER BY name;

SELECT name FROM sys.server_principals
WHERE (type IN ('S', 'U', 'G', 'E', 'X') AND name NOT LIKE N'##%##')
	OR (type = 'R' AND is_fixed_role = 0 AND principal_id <> 2)
ORDER BY name;
