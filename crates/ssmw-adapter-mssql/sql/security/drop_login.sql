-- name: security.drop_login
-- min_version: 13
-- engines: onprem, azure_mi
-- scope: server
-- permissions: ALTER ANY LOGIN (CONTROL on the login)
-- params: @name sysname
-- result: none. Refuses sa (principal_id 1, whatever its name) and SQL Server's own ##…## logins. The login's
--         database users stay (orphaned), as with SSMS's Delete. SQL Server refuses a login that is signed in (15434).
SET LOCK_TIMEOUT 5000;
IF EXISTS (SELECT 1 FROM sys.server_principals WHERE name = @name AND (principal_id = 1 OR name LIKE N'##%##'))
	THROW 50000, N'This login comes with SQL Server and is not dropped.', 1;
IF NOT EXISTS (SELECT 1 FROM sys.server_principals WHERE name = @name AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K'))
	THROW 50000, N'There is no such login.', 1;
DECLARE @drop nvarchar(max) = N'DROP LOGIN ' + QUOTENAME(@name) + N';';
EXEC sys.sp_executesql @drop;
