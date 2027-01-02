-- Consistency check; PHYSICAL_ONLY is quicker on big databases.
DBCC CHECKDB (N'<database_name, sysname, SampleDb>') WITH NO_INFOMSGS, ALL_ERRORMSGS;
GO
