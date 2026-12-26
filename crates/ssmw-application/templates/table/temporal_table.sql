-- A system-versioned table: SQL Server keeps every earlier version of a row in the history table.
CREATE TABLE [<schema_name, sysname, dbo>].[<table_name, sysname, Prices>] (
	[Id] int NOT NULL,
	[<value_column, sysname, Amount>] <value_type, , decimal(10, 2)> NOT NULL,
	[ValidFrom] datetime2(2) GENERATED ALWAYS AS ROW START HIDDEN NOT NULL,
	[ValidTo] datetime2(2) GENERATED ALWAYS AS ROW END HIDDEN NOT NULL,
	PERIOD FOR SYSTEM_TIME ([ValidFrom], [ValidTo]),
	CONSTRAINT [PK_<table_name, sysname, Prices>] PRIMARY KEY CLUSTERED ([Id])
)
WITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = [<schema_name, sysname, dbo>].[<table_name, sysname, Prices>History]));
GO
