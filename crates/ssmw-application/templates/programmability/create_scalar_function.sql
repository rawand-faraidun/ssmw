-- The expression uses the parameter by its name: rename it there too.
CREATE OR ALTER FUNCTION [<schema_name, sysname, dbo>].[<function_name, sysname, NetPrice>]
(
	@<parameter_name, sysname, Price> <parameter_type, , decimal(10, 2)>
)
RETURNS <return_type, , decimal(10, 2)>
AS
BEGIN
	RETURN <expression, , @Price * 0.8>;
END;
GO
