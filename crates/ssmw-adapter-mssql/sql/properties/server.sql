-- name: properties.server
-- min_version: 11
-- engines: onprem, azure_db, azure_mi
-- result: property, value
SELECT property, value FROM (VALUES
	(1, N'Server name', CAST(SERVERPROPERTY('ServerName') AS nvarchar(4000))),
	(2, N'Product', CONCAT(CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), N' ', CAST(SERVERPROPERTY('ProductLevel') AS nvarchar(128)), N' ', CAST(SERVERPROPERTY('ProductUpdateLevel') AS nvarchar(128)))),
	(3, N'Edition', CAST(SERVERPROPERTY('Edition') AS nvarchar(4000))),
	(4, N'Platform', CASE WHEN @@VERSION LIKE N'%Linux%' THEN N'Linux' ELSE N'Windows' END),
	(5, N'Collation', CAST(SERVERPROPERTY('Collation') AS nvarchar(4000))),
	(6, N'Clustered', CASE CAST(SERVERPROPERTY('IsClustered') AS int) WHEN 1 THEN N'Yes' ELSE N'No' END),
	(7, N'HADR enabled', CASE CAST(SERVERPROPERTY('IsHadrEnabled') AS int) WHEN 1 THEN N'Yes' ELSE N'No' END),
	(8, N'Authentication', CASE CAST(SERVERPROPERTY('IsIntegratedSecurityOnly') AS int) WHEN 1 THEN N'Windows only' ELSE N'SQL Server and Windows' END),
	(9, N'Connected as', SUSER_SNAME())
) AS p (ord, property, value)
ORDER BY ord;
