-- name: security.drop_scoped_credential
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: CONTROL on the database (or ALTER on the credential: without CONTROL the catalog hides it, so the
--              statement goes to SQL Server with the name as given and it decides)
-- params: @name sysname
-- result: none. Refuses SQL Server's own ##…## ones, and one external data sources or models (SQL Server 2025)
--         still use (SQL Server would say 33164).
SET LOCK_TIMEOUT 5000;
IF @name LIKE N'##%'
	THROW 50000, N'This credential is SQL Server''s own and is not dropped.', 1;
DECLARE @id int, @real sysname, @used int;
SELECT @id = credential_id, @real = name FROM sys.database_scoped_credentials WHERE name = @name;
IF @id IS NULL AND HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'CONTROL') = 1
	THROW 50000, N'There is no such credential.', 1;
IF @id IS NOT NULL
BEGIN
	SET @used = (SELECT COUNT(*) FROM sys.external_data_sources WHERE credential_id = @id);
	IF OBJECT_ID(N'sys.external_models') IS NOT NULL
		EXEC sys.sp_executesql N'SELECT @used += COUNT(*) FROM sys.external_models WHERE credential_id = @id;',
			N'@id int, @used int OUTPUT', @id, @used OUTPUT;
	IF @used > 0
		THROW 50000, N'External data sources or models use this credential: drop or change them first.', 1;
END;
DECLARE @drop nvarchar(max) = N'DROP DATABASE SCOPED CREDENTIAL ' + QUOTENAME(ISNULL(@real, @name)) + N';';
EXEC sys.sp_executesql @drop;
