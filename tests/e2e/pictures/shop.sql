-- The example databases in the README's pictures: a small shop, an older copy of it to compare with, and two more names.
SET NOCOUNT ON;
IF DB_ID('Shop') IS NOT NULL THROW 50000, 'there is a Shop already', 1;
CREATE DATABASE Shop;
CREATE DATABASE Accounting;
CREATE DATABASE Warehouse;
GO
USE Shop;
GO
CREATE SCHEMA sales;
GO
CREATE TABLE sales.Customer (CustomerId int IDENTITY CONSTRAINT PK_Customer PRIMARY KEY, Name nvarchar(100) NOT NULL, Country char(2) NOT NULL, Email nvarchar(200) NULL, CreatedAt date NOT NULL CONSTRAINT DF_Customer_CreatedAt DEFAULT (getdate()));
CREATE TABLE sales.Category (CategoryId int IDENTITY CONSTRAINT PK_Category PRIMARY KEY, Name nvarchar(50) NOT NULL);
CREATE TABLE sales.Product (ProductId int IDENTITY CONSTRAINT PK_Product PRIMARY KEY, CategoryId int NOT NULL CONSTRAINT FK_Product_Category REFERENCES sales.Category, Name nvarchar(100) NOT NULL, Price decimal(10,2) NOT NULL CONSTRAINT CK_Product_Price CHECK (Price > 0));
CREATE TABLE sales.[Order] (OrderId int IDENTITY CONSTRAINT PK_Order PRIMARY KEY, CustomerId int NOT NULL CONSTRAINT FK_Order_Customer REFERENCES sales.Customer, OrderedAt date NOT NULL, Status tinyint NOT NULL);
CREATE TABLE sales.OrderLine (OrderId int NOT NULL CONSTRAINT FK_OrderLine_Order REFERENCES sales.[Order], LineNumber smallint NOT NULL, ProductId int NOT NULL CONSTRAINT FK_OrderLine_Product REFERENCES sales.Product, Quantity int NOT NULL, UnitPrice decimal(10,2) NOT NULL, CONSTRAINT PK_OrderLine PRIMARY KEY (OrderId, LineNumber));
GO
INSERT sales.Category (Name) VALUES (N'Coffee'),(N'Tea'),(N'Kitchen'),(N'Books'),(N'Garden');
INSERT sales.Product (CategoryId, Name, Price) SELECT 1 + v.value % 5, CONCAT(CHOOSE(1 + v.value % 5, N'Coffee beans ', N'Green tea ', N'Mixing bowl ', N'Cookbook ', N'Flower seeds '), v.value), 3 + (v.value * 37 % 900) / 10.0 FROM GENERATE_SERIES(1, 200) v;
INSERT sales.Customer (Name, Country, CreatedAt) SELECT CONCAT(CHOOSE(1 + v.value % 6, N'Aland', N'Berta', N'Chia', N'Dara', N'Emma', N'Felix'), N' ', CHOOSE(1 + v.value / 6 % 5, N'Azad', N'Berg', N'Costa', N'Demir', N'Evans')), CHOOSE(1 + v.value % 5, 'IQ', 'DE', 'GB', 'SE', 'NL'), DATEADD(DAY, v.value % 900, '2024-01-01') FROM GENERATE_SERIES(1, 2000) v;
INSERT sales.[Order] (CustomerId, OrderedAt, Status) SELECT 1 + v.value * 7919 % 2000, DATEADD(DAY, v.value % 1000, '2024-01-01'), v.value % 4 FROM GENERATE_SERIES(1, 40000) v;
INSERT sales.OrderLine SELECT o.OrderId, l.value, 1 + (o.OrderId * 31 + l.value * 17) % 200, 1 + (o.OrderId + l.value) % 5, 3 + (o.OrderId * 13 % 900) / 10.0 FROM sales.[Order] o CROSS JOIN GENERATE_SERIES(1, 3) l;
CREATE INDEX IX_Order_OrderedAt ON sales.[Order] (OrderedAt) INCLUDE (CustomerId);
GO
CREATE VIEW sales.CustomerTotal AS
SELECT c.CustomerId, c.Name, SUM(l.Quantity * l.UnitPrice) AS Total
FROM sales.Customer AS c
JOIN sales.[Order] AS o ON o.CustomerId = c.CustomerId
JOIN sales.OrderLine AS l ON l.OrderId = o.OrderId
GROUP BY c.CustomerId, c.Name;
GO
CREATE PROCEDURE sales.OrdersOfCustomer @CustomerId int AS
SELECT OrderId, OrderedAt, Status FROM sales.[Order] WHERE CustomerId = @CustomerId ORDER BY OrderedAt DESC;
GO
ALTER DATABASE Shop SET QUERY_STORE = ON;
BACKUP DATABASE Shop TO DISK = 'Shop_FULL.bak' WITH INIT, COMPRESSION, CHECKSUM;
INSERT sales.Category (Name) VALUES (N'Toys');
BACKUP LOG Shop TO DISK = 'Shop_LOG_1.trn' WITH INIT, CHECKSUM;
BACKUP DATABASE Shop TO DISK = 'Shop_DIFF.bak' WITH INIT, DIFFERENTIAL, CHECKSUM;
INSERT sales.Category (Name) VALUES (N'Music');
BACKUP LOG Shop TO DISK = 'Shop_LOG_2.trn' WITH INIT, CHECKSUM;
GO
-- As the shop was some weeks ago.
CREATE DATABASE ShopTest;
GO
USE ShopTest;
GO
CREATE SCHEMA sales;
GO
CREATE TABLE sales.Customer (CustomerId int IDENTITY CONSTRAINT PK_Customer PRIMARY KEY, Name nvarchar(60) NOT NULL, Country char(2) NOT NULL, CreatedAt date NOT NULL);
CREATE TABLE sales.Category (CategoryId int IDENTITY CONSTRAINT PK_Category PRIMARY KEY, Name nvarchar(50) NOT NULL);
CREATE TABLE sales.Product (ProductId int IDENTITY CONSTRAINT PK_Product PRIMARY KEY, CategoryId int NOT NULL CONSTRAINT FK_Product_Category REFERENCES sales.Category, Name nvarchar(100) NOT NULL, Price decimal(10,2) NOT NULL);
CREATE TABLE sales.OldPrice (ProductId int NOT NULL, Price decimal(10,2) NOT NULL, ValidTo date NOT NULL);
GO
CREATE VIEW sales.CustomerTotal AS SELECT CustomerId, Name FROM sales.Customer;
GO
