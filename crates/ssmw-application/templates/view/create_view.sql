CREATE OR ALTER VIEW [<schema_name, sysname, dbo>].[<view_name, sysname, OpenOrders>]
AS
SELECT <columns, , o.Id, o.CustomerId, o.Total>
FROM [<schema_name, sysname, dbo>].[<table_name, sysname, Orders>] AS o
WHERE <condition, , o.Status = N'Open'>;
GO
