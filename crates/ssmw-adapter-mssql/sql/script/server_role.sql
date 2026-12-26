-- name: script.server_role
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL DB has no Server Roles folder)
-- scope: server
-- permissions: VIEW ANY DEFINITION, or being a member
-- params: @name sysname
-- result (one row when it exists): name, owner, built_in (public and the fixed server roles)
SELECT p.name, SUSER_NAME(p.owning_principal_id) AS owner,
	CAST(IIF(p.is_fixed_role = 1 OR p.principal_id = 2, 1, 0) AS bit) AS built_in
FROM sys.server_principals AS p
WHERE p.type = 'R' AND p.name = @name;
