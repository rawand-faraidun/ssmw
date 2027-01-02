-- REBUILD makes each index anew; REORGANIZE only compacts (always online). An offline rebuild locks the whole table
-- until it ends; ONLINE = ON needs Enterprise, Developer or Azure SQL (and on 2016 / 2017 a table without a
-- columnstore index).
ALTER INDEX ALL ON [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>]
	REBUILD WITH (ONLINE = <online, ON | OFF, OFF>);
GO
