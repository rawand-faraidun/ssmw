-- name: security.scoped_credential_form
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: CONTROL on the database to see database scoped credentials (set 3 says whether this connection has it)
-- params: @name sysname (NULL: a new credential)
-- result: 1) the credential: name, identity, created, modified (to the millisecond), provider (always NULL)
--         2) external data sources and models (SQL Server 2025) using it: name
--         3) one row: master_key (the database has one: SQL Server needs it, 15581), makes_master_key (Azure SQL
--            Database makes it with the first scoped credential), sees_all (CONTROL on the database)
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT credential_id FROM sys.database_scoped_credentials WHERE name = @name);

SELECT c.name, c.credential_identity AS [identity], CONVERT(varchar(19), c.create_date, 120) AS created,
	CONVERT(varchar(23), c.modify_date, 121) AS modified, CAST(NULL AS sysname) AS provider
FROM sys.database_scoped_credentials AS c
WHERE c.credential_id = @id;

DECLARE @users TABLE (name sysname);
INSERT @users (name) SELECT s.name FROM sys.external_data_sources AS s WHERE s.credential_id = @id;
IF OBJECT_ID(N'sys.external_models') IS NOT NULL
	INSERT @users (name)
	EXEC sys.sp_executesql N'SELECT m.name FROM sys.external_models AS m WHERE m.credential_id = @id;', N'@id int', @id;
SELECT name FROM @users ORDER BY name;

SELECT CAST(IIF(EXISTS (SELECT 1 FROM sys.symmetric_keys WHERE name = N'##MS_DatabaseMasterKey##'), 1, 0) AS bit)
		AS master_key,
	CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0) AS bit) AS makes_master_key,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'CONTROL'), 0) AS bit) AS sees_all;
