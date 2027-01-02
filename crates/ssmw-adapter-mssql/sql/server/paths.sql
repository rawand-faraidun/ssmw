-- name: server.paths
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL Database has no file paths)
-- permissions: none (SERVERPROPERTY); before SQL Server 2019 the backup folder comes from the instance's registry
--              (xp_instance_regread: public may run it; where reading is refused, it stays NULL)
-- result: one row: backup_path (InstanceDefaultBackupPath, 2019+; else the BackupDirectory registry value, as SSMS
--         reads it — also on Linux, which keeps it in mssql.conf; NULL on Managed Instance before it has the
--         property), data_path, log_path, is_linux
DECLARE @backup nvarchar(4000) = CAST(SERVERPROPERTY('InstanceDefaultBackupPath') AS nvarchar(4000));
-- Boxed SQL Server only (EngineEdition 1-4): Azure SQL Database and Managed Instance have no registry to read.
IF @backup IS NULL AND CAST(SERVERPROPERTY('EngineEdition') AS int) IN (1, 2, 3, 4)
BEGIN
	BEGIN TRY
		EXEC master.dbo.xp_instance_regread N'HKEY_LOCAL_MACHINE', N'Software\Microsoft\MSSQLServer\MSSQLServer',
			N'BackupDirectory', @backup OUTPUT, N'no_output';
	END TRY
	BEGIN CATCH
		SET @backup = NULL;
	END CATCH;
END;

SELECT
	@backup AS backup_path,
	CAST(SERVERPROPERTY('InstanceDefaultDataPath') AS nvarchar(4000)) AS data_path,
	CAST(SERVERPROPERTY('InstanceDefaultLogPath') AS nvarchar(4000)) AS log_path,
	CAST(IIF(@@VERSION LIKE N'%Linux%', 1, 0) AS bit) AS is_linux;
