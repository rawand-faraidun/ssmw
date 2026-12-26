-- name: security.drop_server_role
-- min_version: 13
-- engines: onprem, azure_mi
-- scope: server
-- permissions: CONTROL on the role (or ALTER ANY SERVER ROLE)
-- params: @name sysname
-- result: none. Refuses public and the fixed roles. SQL Server refuses a role that has members (15141) or owns
--         securables.
SET LOCK_TIMEOUT 5000;
IF EXISTS (SELECT 1 FROM sys.server_principals WHERE name = @name AND type = 'R' AND (is_fixed_role = 1 OR principal_id = 2))
	THROW 50000, N'This role comes with SQL Server and is not dropped.', 1;
IF NOT EXISTS (SELECT 1 FROM sys.server_principals WHERE name = @name AND type = 'R')
	THROW 50000, N'There is no such server role.', 1;
DECLARE @drop nvarchar(max) = N'DROP SERVER ROLE ' + QUOTENAME(@name) + N';';
EXEC sys.sp_executesql @drop;
