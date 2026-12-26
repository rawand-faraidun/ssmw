-- name: script.role
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the role
-- params: @name sysname
-- result (one row when it exists): name, owner, built_in (public, the fixed roles, and Azure SQL Database's
--         dbmanager / loginmanager in master)
SELECT p.name, USER_NAME(p.owning_principal_id) AS owner,
	CAST(IIF(p.is_fixed_role = 1 OR p.principal_id = 0
		OR (CAST(SERVERPROPERTY('EngineEdition') AS int) = 5 AND DB_ID() = 1
			AND p.name IN (N'dbmanager', N'loginmanager')), 1, 0) AS bit) AS built_in
FROM sys.database_principals AS p
WHERE p.type = 'R' AND p.name = @name;
