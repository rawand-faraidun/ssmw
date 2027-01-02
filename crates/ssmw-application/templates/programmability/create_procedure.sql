CREATE OR ALTER PROCEDURE [<schema_name, sysname, dbo>].[<procedure_name, sysname, GetOrder>]
	@<parameter_name, sysname, OrderId> <parameter_type, , int>
AS
BEGIN
	SET NOCOUNT ON;

	SELECT <columns, , *>
	FROM [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>]
	WHERE [<key_column, sysname, Id>] = @<parameter_name, sysname, OrderId>;
END;
GO
