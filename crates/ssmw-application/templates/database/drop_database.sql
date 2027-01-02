-- Drop a database. SINGLE_USER WITH ROLLBACK IMMEDIATE disconnects everyone and rolls back their open transactions
-- (not on Azure SQL Database); if the drop fails, the database is opened to everyone again. Its backup history in
-- msdb stays.
USE [master];
GO
IF DB_ID(N'<database_name, sysname, SampleDb>') IS NOT NULL
BEGIN TRY
	IF CAST(SERVERPROPERTY('EngineEdition') AS int) <> 5
		EXEC (N'ALTER DATABASE [<database_name, sysname, SampleDb>] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;');
	DROP DATABASE [<database_name, sysname, SampleDb>];
END TRY
BEGIN CATCH
	IF DB_ID(N'<database_name, sysname, SampleDb>') IS NOT NULL AND CAST(SERVERPROPERTY('EngineEdition') AS int) <> 5
		EXEC (N'ALTER DATABASE [<database_name, sysname, SampleDb>] SET MULTI_USER;');
	THROW;
END CATCH;
GO
