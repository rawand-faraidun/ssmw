-- A SQL Server login, and a user for it in one database (on Azure SQL Database: run each part in its database, without
-- USE, CHECK_POLICY or DEFAULT_DATABASE). Fill in the password first.
USE [master];
GO
IF N'<password, nvarchar(128),>' = N''
	THROW 50000, N'Fill in the password first (Ctrl+Shift+M).', 1;
CREATE LOGIN [<login_name, sysname, app_reader>]
	WITH PASSWORD = N'<password, nvarchar(128),>', CHECK_POLICY = ON, DEFAULT_DATABASE = [<database_name, sysname, SampleDb>];
GO
USE [<database_name, sysname, SampleDb>];
GO
CREATE USER [<login_name, sysname, app_reader>] FOR LOGIN [<login_name, sysname, app_reader>]
	WITH DEFAULT_SCHEMA = [<schema_name, sysname, dbo>];
GO
ALTER ROLE [<role_name, sysname, db_datareader>] ADD MEMBER [<login_name, sysname, app_reader>];
GO
