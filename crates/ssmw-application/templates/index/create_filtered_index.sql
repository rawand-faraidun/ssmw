-- Indexes only the rows the WHERE clause keeps: smaller, and cheaper to maintain.
CREATE NONCLUSTERED INDEX [IX_<table_name, sysname, Orders>_<key_column, sysname, Status>_open]
	ON [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>] ([<key_column, sysname, Status>])
	WHERE <filter, , [Status] = N'Open'>;
GO
