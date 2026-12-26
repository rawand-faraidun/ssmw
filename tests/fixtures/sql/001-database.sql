-- SSMW test fixtures: one database exercising every object kind Object Explorer, scripting and IntelliSense handle.
-- Idempotent: drops and recreates [SsmwFixtures]. Run with `cargo xtask seed-db`.
SET NOCOUNT ON;
USE master;
GO
IF DB_ID(N'SsmwFixtures') IS NOT NULL
BEGIN
	ALTER DATABASE [SsmwFixtures] SET SINGLE_USER WITH ROLLBACK IMMEDIATE;
	DROP DATABASE [SsmwFixtures];
END
GO
CREATE DATABASE [SsmwFixtures];
GO
ALTER DATABASE [SsmwFixtures] SET RECOVERY FULL;
GO
USE [SsmwFixtures];
GO

-- Schemas
CREATE SCHEMA [sales] AUTHORIZATION [dbo];
GO
CREATE SCHEMA [audit] AUTHORIZATION [dbo];
GO
CREATE SCHEMA [weird ]] name] AUTHORIZATION [dbo];
GO

-- Types
CREATE TYPE [dbo].[Email] FROM nvarchar(320) NULL;
GO
CREATE TYPE [sales].[OrderLineList] AS TABLE (
	[ProductId] int NOT NULL PRIMARY KEY,
	[Quantity] int NOT NULL CHECK ([Quantity] > 0)
);
GO

-- Sequence
CREATE SEQUENCE [sales].[InvoiceNumber] AS bigint START WITH 1000 INCREMENT BY 1 CACHE 50;
GO

-- Tables with every constraint kind
CREATE TABLE [sales].[Customer] (
	[CustomerId] int IDENTITY(1, 1) NOT NULL,
	[Name] nvarchar(200) NOT NULL,
	[Email] [dbo].[Email],
	[Country] char(2) NOT NULL CONSTRAINT [DF_Customer_Country] DEFAULT ('IQ'),
	[CreatedAt] datetime2(3) NOT NULL CONSTRAINT [DF_Customer_CreatedAt] DEFAULT (sysutcdatetime()),
	[IsActive] bit NOT NULL CONSTRAINT [DF_Customer_IsActive] DEFAULT (1),
	[RowVer] rowversion NOT NULL,
	CONSTRAINT [PK_Customer] PRIMARY KEY CLUSTERED ([CustomerId]),
	CONSTRAINT [CK_Customer_Country] CHECK (LEN([Country]) = 2)
);
GO
CREATE UNIQUE NONCLUSTERED INDEX [UX_Customer_Email] ON [sales].[Customer] ([Email]) WHERE [Email] IS NOT NULL;
GO
CREATE TABLE [sales].[Product] (
	[ProductId] int NOT NULL,
	[Sku] varchar(32) NOT NULL,
	[Name] nvarchar(200) NOT NULL,
	[Price] decimal(19, 4) NOT NULL,
	[Discount] decimal(5, 4) NOT NULL CONSTRAINT [DF_Product_Discount] DEFAULT (0),
	[NetPrice] AS (CONVERT(decimal(19, 4), [Price] * (1 - [Discount]))) PERSISTED,
	[Attributes] nvarchar(max) NULL CONSTRAINT [CK_Product_Attributes_Json] CHECK (ISJSON([Attributes]) = 1),
	[Spec] xml NULL,
	[Photo] varbinary(max) NULL,
	[Uid] uniqueidentifier NOT NULL CONSTRAINT [DF_Product_Uid] DEFAULT (newsequentialid()),
	CONSTRAINT [PK_Product] PRIMARY KEY NONCLUSTERED ([ProductId]),
	CONSTRAINT [UQ_Product_Uid] UNIQUE ([Uid])
);
GO
CREATE UNIQUE CLUSTERED INDEX [CIX_Product_Sku] ON [sales].[Product] ([Sku]);
GO
CREATE TABLE [sales].[Order] (
	[OrderId] bigint NOT NULL CONSTRAINT [DF_Order_OrderId] DEFAULT (NEXT VALUE FOR [sales].[InvoiceNumber]),
	[CustomerId] int NOT NULL,
	[OrderedAt] datetimeoffset(7) NOT NULL,
	[Status] tinyint NOT NULL,
	[Notes] nvarchar(1000) NULL,
	CONSTRAINT [PK_Order] PRIMARY KEY CLUSTERED ([OrderId]),
	CONSTRAINT [FK_Order_Customer] FOREIGN KEY ([CustomerId]) REFERENCES [sales].[Customer] ([CustomerId]),
	CONSTRAINT [CK_Order_Status] CHECK ([Status] BETWEEN 0 AND 5)
);
GO
CREATE TABLE [sales].[OrderLine] (
	[OrderId] bigint NOT NULL,
	[LineNo] smallint NOT NULL,
	[ProductId] int NOT NULL,
	[Quantity] int NOT NULL,
	[UnitPrice] money NOT NULL,
	CONSTRAINT [PK_OrderLine] PRIMARY KEY CLUSTERED ([OrderId], [LineNo]),
	CONSTRAINT [FK_OrderLine_Order] FOREIGN KEY ([OrderId]) REFERENCES [sales].[Order] ([OrderId]) ON DELETE CASCADE,
	CONSTRAINT [FK_OrderLine_Product] FOREIGN KEY ([ProductId]) REFERENCES [sales].[Product] ([ProductId])
);
GO

-- Index variety
CREATE NONCLUSTERED INDEX [IX_Order_Customer] ON [sales].[Order] ([CustomerId]) INCLUDE ([OrderedAt], [Status]);
CREATE NONCLUSTERED INDEX [IX_Order_Open] ON [sales].[Order] ([OrderedAt]) WHERE [Status] < 3;
CREATE NONCLUSTERED COLUMNSTORE INDEX [NCCI_OrderLine] ON [sales].[OrderLine] ([ProductId], [Quantity], [UnitPrice]);
CREATE STATISTICS [ST_Customer_Country] ON [sales].[Customer] ([Country]);
GO

-- Audit table + DML trigger
CREATE TABLE [audit].[OrderChange] (
	[ChangeId] int IDENTITY NOT NULL PRIMARY KEY,
	[OrderId] bigint NOT NULL,
	[ChangedAt] datetime2 NOT NULL DEFAULT (sysutcdatetime()),
	[ChangedBy] sysname NOT NULL DEFAULT (SUSER_SNAME())
);
GO
CREATE TRIGGER [sales].[TR_Order_Audit] ON [sales].[Order] AFTER UPDATE
AS
BEGIN
	SET NOCOUNT ON;
	INSERT INTO [audit].[OrderChange] ([OrderId]) SELECT [OrderId] FROM inserted;
END;
GO

-- Table with a nasty name (quoting tests)
CREATE TABLE [weird ]] name].[select] ([from] int NOT NULL PRIMARY KEY, [ü ñ 名前] nvarchar(10) NULL);
GO

-- Views
CREATE VIEW [sales].[vCustomerOrders]
AS
SELECT c.[CustomerId], c.[Name], COUNT_BIG(*) AS [OrderCount]
FROM [sales].[Customer] AS c
JOIN [sales].[Order] AS o ON o.[CustomerId] = c.[CustomerId]
GROUP BY c.[CustomerId], c.[Name];
GO
CREATE VIEW [sales].[vProductPrice] WITH SCHEMABINDING
AS
SELECT [ProductId], [Sku], [NetPrice] FROM [sales].[Product];
GO
CREATE UNIQUE CLUSTERED INDEX [CIX_vProductPrice] ON [sales].[vProductPrice] ([ProductId]);
GO

-- Functions
CREATE FUNCTION [dbo].[fnOrderTotal] (@OrderId bigint)
RETURNS money
WITH SCHEMABINDING
AS
BEGIN
	RETURN (SELECT SUM([Quantity] * [UnitPrice]) FROM [sales].[OrderLine] WHERE [OrderId] = @OrderId);
END;
GO
CREATE FUNCTION [sales].[fnCustomerOrders] (@CustomerId int)
RETURNS TABLE
AS
RETURN SELECT [OrderId], [OrderedAt], [Status] FROM [sales].[Order] WHERE [CustomerId] = @CustomerId;
GO
CREATE FUNCTION [sales].[fnTopProducts] (@Top int = 10)
RETURNS @Result TABLE ([ProductId] int, [Sold] int)
AS
BEGIN
	INSERT INTO @Result
	SELECT TOP (@Top) [ProductId], SUM([Quantity]) FROM [sales].[OrderLine] GROUP BY [ProductId] ORDER BY 2 DESC;
	RETURN;
END;
GO

-- Procedures (parameters: input, output, default, table-valued)
CREATE PROCEDURE [sales].[usp_PlaceOrder]
	@CustomerId int,
	@Lines [sales].[OrderLineList] READONLY,
	@Notes nvarchar(1000) = NULL,
	@OrderId bigint OUTPUT
AS
BEGIN
	SET NOCOUNT, XACT_ABORT ON;
	BEGIN TRANSACTION;
	SET @OrderId = NEXT VALUE FOR [sales].[InvoiceNumber];
	INSERT INTO [sales].[Order] ([OrderId], [CustomerId], [OrderedAt], [Status], [Notes])
	VALUES (@OrderId, @CustomerId, SYSDATETIMEOFFSET(), 0, @Notes);
	INSERT INTO [sales].[OrderLine] ([OrderId], [LineNo], [ProductId], [Quantity], [UnitPrice])
	SELECT @OrderId, ROW_NUMBER() OVER (ORDER BY l.[ProductId]), l.[ProductId], l.[Quantity], p.[NetPrice]
	FROM @Lines AS l JOIN [sales].[Product] AS p ON p.[ProductId] = l.[ProductId];
	COMMIT;
END;
GO
CREATE PROCEDURE [dbo].[usp_Messages]
AS
BEGIN
	PRINT N'first message';
	SELECT 1 AS [one];
	RAISERROR (N'a warning (severity 10)', 10, 1) WITH NOWAIT;
	SELECT N'two' AS [two], CAST(NULL AS int) AS [nothing];
END;
GO

-- Synonym
CREATE SYNONYM [dbo].[Customers] FOR [sales].[Customer];
GO

-- Database-level DDL trigger (disabled)
CREATE TRIGGER [TR_Db_DdlLog] ON DATABASE FOR CREATE_TABLE, DROP_TABLE
AS
BEGIN
	SET NOCOUNT ON;
END;
GO
DISABLE TRIGGER [TR_Db_DdlLog] ON DATABASE;
GO

-- Extended property
EXEC sys.sp_addextendedproperty @name = N'MS_Description', @value = N'People who buy things.',
	@level0type = N'SCHEMA', @level0name = N'sales', @level1type = N'TABLE', @level1name = N'Customer';
GO

-- Security: role + user without login
CREATE ROLE [sales_reader] AUTHORIZATION [dbo];
GRANT SELECT ON SCHEMA::[sales] TO [sales_reader];
DENY SELECT ON [sales].[Customer] ([Email]) TO [sales_reader];
GO
CREATE USER [app_without_login] WITHOUT LOGIN;
ALTER ROLE [sales_reader] ADD MEMBER [app_without_login];
GO

-- Data
INSERT INTO [sales].[Customer] ([Name], [Email], [Country])
VALUES (N'Ava', N'ava@example.com', 'IQ'), (N'Bilal', N'bilal@example.com', 'DE'), (N'Chen 陈', NULL, 'CN');
INSERT INTO [sales].[Product] ([ProductId], [Sku], [Name], [Price], [Discount], [Attributes])
VALUES (1, 'KB-01', N'Keyboard', 49.90, 0.1, N'{"layout":"ANSI"}'), (2, 'MS-01', N'Mouse', 19.90, 0, NULL),
	(3, 'MN-27', N'Monitor 27"', 289.00, 0.05, N'{"hz":144}');
DECLARE @lines [sales].[OrderLineList], @id bigint;
INSERT INTO @lines VALUES (1, 1), (2, 2);
EXEC [sales].[usp_PlaceOrder] @CustomerId = 1, @Lines = @lines, @OrderId = @id OUTPUT;
GO
