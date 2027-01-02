ALTER TABLE [<schema_name, sysname, dbo>].[<table_name, sysname, OrderLines>]
	ADD CONSTRAINT [FK_<table_name, sysname, OrderLines>_<referenced_table, sysname, Orders>]
	FOREIGN KEY ([<column_name, sysname, OrderId>])
	REFERENCES [<referenced_schema, sysname, dbo>].[<referenced_table, sysname, Orders>] ([<referenced_column, sysname, Id>]);
GO
