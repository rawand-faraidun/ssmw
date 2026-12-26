-- A user with its own password, no login: the database must allow containment (or be an Azure SQL Database).
IF N'<password, nvarchar(128),>' = N''
	THROW 50000, N'Fill in the password first (Ctrl+Shift+M).', 1;
CREATE USER [<user_name, sysname, app_user>] WITH PASSWORD = N'<password, nvarchar(128),>',
	DEFAULT_SCHEMA = [<schema_name, sysname, dbo>];
GO
