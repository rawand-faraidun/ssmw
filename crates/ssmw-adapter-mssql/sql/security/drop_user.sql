-- name: security.drop_user
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: ALTER ANY USER
-- params: @name sysname
-- result: none. Refuses the users every database has (dbo, guest, INFORMATION_SCHEMA, sys). SQL Server refuses a
--         user that owns schemas or objects (15138, 15183) or has granted permissions (15284), as with SSMS's Delete.
SET LOCK_TIMEOUT 5000;
IF EXISTS (SELECT 1 FROM sys.database_principals WHERE name = @name AND principal_id <= 4)
	THROW 50000, N'This user comes with every database and is not dropped.', 1;
IF NOT EXISTS (SELECT 1 FROM sys.database_principals WHERE name = @name AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K'))
	THROW 50000, N'There is no such user.', 1;
DECLARE @drop nvarchar(max) = N'DROP USER ' + QUOTENAME(@name) + N';';
EXEC sys.sp_executesql @drop;
