-- FULL keeps the log until it is backed up (point-in-time restore); SIMPLE reuses it. Not on Azure SQL Database.
ALTER DATABASE [<database_name, sysname, SampleDb>] SET RECOVERY <recovery_model, FULL | SIMPLE | BULK_LOGGED, FULL>;
GO
