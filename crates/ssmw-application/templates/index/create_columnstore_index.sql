-- A nonclustered columnstore index for analytics over a row-store table.
CREATE NONCLUSTERED COLUMNSTORE INDEX [NCCI_<table_name, sysname, Sales>]
	ON [<schema_name, sysname, dbo>].[<table_name, sysname, Sales>] ([<column_1, sysname, SoldAt>], [<column_2, sysname, Amount>]);
GO
