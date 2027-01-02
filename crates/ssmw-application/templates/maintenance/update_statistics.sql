-- FULLSCAN reads every row; leave it out to let SQL Server sample.
UPDATE STATISTICS [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>] WITH FULLSCAN;
GO
