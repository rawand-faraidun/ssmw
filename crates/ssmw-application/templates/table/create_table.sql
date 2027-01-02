CREATE TABLE [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>] (
	[<key_column, sysname, Id>] int IDENTITY(1, 1) NOT NULL,
	[<column_1, sysname, Name>] <column_1_type, , nvarchar(100)> NOT NULL,
	[<column_2, sysname, CreatedAt>] <column_2_type, , datetime2(0)> NOT NULL
		CONSTRAINT [DF_<table_name, sysname, Orders>_<column_2, sysname, CreatedAt>] DEFAULT (SYSUTCDATETIME()),
	CONSTRAINT [PK_<table_name, sysname, Orders>] PRIMARY KEY CLUSTERED ([<key_column, sysname, Id>])
);
GO
