CREATE NONCLUSTERED INDEX [IX_<table_name, sysname, Orders>_<key_column, sysname, CustomerId>]
	ON [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>] ([<key_column, sysname, CustomerId>])
	INCLUDE ([<included_column, sysname, Total>]);
GO
