CREATE OR ALTER FUNCTION [<schema_name, sysname, dbo>].[<function_name, sysname, OrdersOf>]
(
	@<parameter_name, sysname, CustomerId> <parameter_type, , int>
)
RETURNS TABLE
AS
RETURN
	SELECT <columns, , o.Id, o.Total>
	FROM [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>] AS o
	WHERE o.[<filter_column, sysname, CustomerId>] = @<parameter_name, sysname, CustomerId>;
GO
