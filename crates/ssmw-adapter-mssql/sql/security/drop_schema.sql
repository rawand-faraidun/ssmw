-- name: security.drop_schema
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: CONTROL on the schema (or ALTER ANY SCHEMA)
-- params: @name sysname
-- result: none. Refuses the schemas every database has (dbo, guest, INFORMATION_SCHEMA, sys, and on purpose the fixed
--         roles' too, which SQL Server would drop when empty). SQL Server refuses a schema that still holds objects
--         (3729), as with SSMS's Delete.
SET LOCK_TIMEOUT 5000;
IF EXISTS (SELECT 1 FROM sys.schemas WHERE name = @name AND (schema_id <= 4 OR schema_id BETWEEN 16384 AND 16399))
	THROW 50000, N'This schema comes with every database and is not dropped.', 1;
IF NOT EXISTS (SELECT 1 FROM sys.schemas WHERE name = @name)
	THROW 50000, N'There is no such schema.', 1;
DECLARE @drop nvarchar(max) = N'DROP SCHEMA ' + QUOTENAME(@name) + N';';
EXEC sys.sp_executesql @drop;
