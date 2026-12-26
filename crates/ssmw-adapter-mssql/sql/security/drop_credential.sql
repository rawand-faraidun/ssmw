-- name: security.drop_credential
-- min_version: 13
-- engines: onprem, azure_mi
-- scope: server
-- permissions: ALTER ANY CREDENTIAL (CONTROL SERVER for SQL Server's own ##…## ones, which this refuses anyway)
-- params: @name sysname
-- result: none. Refuses SQL Server's own credentials and one logins still map to (SQL Server would say 15541);
--         Agent proxies on it stop working (the page warns first).
SET LOCK_TIMEOUT 5000;
IF @name LIKE N'##%'
	THROW 50000, N'This credential is SQL Server''s own and is not dropped (the xp_cmdshell proxy account goes with EXEC sys.sp_xp_cmdshell_proxy_account NULL).', 1;
DECLARE @id int, @real sysname;
SELECT @id = credential_id, @real = name FROM sys.credentials WHERE name = @name;
IF @id IS NULL
	THROW 50000, N'There is no such credential.', 1;
IF EXISTS (SELECT 1 FROM sys.server_principals WHERE credential_id = @id)
	OR EXISTS (SELECT 1 FROM sys.server_principal_credentials WHERE credential_id = @id)
	THROW 50000, N'Logins are mapped to this credential: map them off it first (ALTER LOGIN … WITH NO CREDENTIAL).', 1;
DECLARE @drop nvarchar(max) = N'DROP CREDENTIAL ' + QUOTENAME(@real) + N';';
EXEC sys.sp_executesql @drop;
