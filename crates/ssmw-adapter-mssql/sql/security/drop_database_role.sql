-- name: security.drop_database_role
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: CONTROL on the role (or ALTER ANY ROLE)
-- params: @name sysname
-- result: none. Refuses public and the fixed roles. SQL Server refuses a role that has members (15144) or owns
--         schemas (15138), as with SSMS's Delete.
SET LOCK_TIMEOUT 5000;
IF EXISTS (SELECT 1 FROM sys.database_principals WHERE name = @name AND type = 'R' AND (is_fixed_role = 1 OR principal_id = 0))
	THROW 50000, N'This role comes with every database and is not dropped.', 1;
IF NOT EXISTS (SELECT 1 FROM sys.database_principals WHERE name = @name AND type = 'R')
	THROW 50000, N'There is no such role.', 1;
DECLARE @drop nvarchar(max) = N'DROP ROLE ' + QUOTENAME(@name) + N';';
EXEC sys.sp_executesql @drop;
