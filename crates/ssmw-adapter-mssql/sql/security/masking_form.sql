-- name: security.masking_form
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: masks show with VIEW DEFINITION on the tables; UNMASK grants with VIEW DEFINITION on the database
-- params: none
-- result: 1) masked columns: schema, table, column, type, function (as SQL Server has it, e.g. partial(1, "XXX", 2))
--         2) columns a mask can go on: schema, table, column, type, kind (string / tinyint / smallint / int / bigint /
--            bit / number / date / time / datetime / other); not computed, FILESTREAM, column sets (or sparse columns in
--            one), encrypted or rowversion columns, nor external tables or FileTables; at most 5000
--         3) UNMASK grants: principal, class (DATABASE / SCHEMA / OBJECT_OR_COLUMN), schema, table, column, state
--            (GRANT / GRANT_WITH_GRANT_OPTION / DENY)
--         4) database users and roles UNMASK can go to: name
--         5) one row: granular (UNMASK on a schema, table or column, and datetime(): SQL Server 2022+ or Azure)
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;

SELECT SCHEMA_NAME(t.schema_id) AS [schema], t.name AS [table], c.name AS [column], TYPE_NAME(c.user_type_id) AS type,
	c.masking_function AS [function],
	CASE
		WHEN ty.name IN (N'char', N'varchar', N'nchar', N'nvarchar', N'text', N'ntext') THEN N'string'
		WHEN ty.name IN (N'tinyint', N'smallint', N'int', N'bigint', N'bit') THEN ty.name
		WHEN ty.name IN (N'decimal', N'numeric', N'money', N'smallmoney', N'float', N'real') THEN N'number'
		WHEN ty.name = N'date' THEN N'date'
		WHEN ty.name = N'time' THEN N'time'
		WHEN ty.name IN (N'datetime', N'datetime2', N'smalldatetime', N'datetimeoffset') THEN N'datetime'
		ELSE N'other'
	END AS kind
FROM sys.masked_columns AS c
JOIN sys.tables AS t ON t.object_id = c.object_id
-- CLR types (hierarchyid, geography, …) have no sys.types row for system_type_id 240.
LEFT JOIN sys.types AS ty ON ty.user_type_id = c.system_type_id AND ty.user_type_id = ty.system_type_id
WHERE c.is_masked = 1
ORDER BY [schema], [table], c.column_id;

SELECT TOP (5000) SCHEMA_NAME(t.schema_id) AS [schema], t.name AS [table], c.name AS [column],
	TYPE_NAME(c.user_type_id) AS type,
	CASE
		WHEN ty.name IN (N'char', N'varchar', N'nchar', N'nvarchar', N'text', N'ntext') THEN N'string'
		WHEN ty.name IN (N'tinyint', N'smallint', N'int', N'bigint', N'bit') THEN ty.name
		WHEN ty.name IN (N'decimal', N'numeric', N'money', N'smallmoney', N'float', N'real') THEN N'number'
		WHEN ty.name = N'date' THEN N'date'
		WHEN ty.name = N'time' THEN N'time'
		WHEN ty.name IN (N'datetime', N'datetime2', N'smalldatetime', N'datetimeoffset') THEN N'datetime'
		ELSE N'other'
	END AS kind
FROM sys.columns AS c
JOIN sys.tables AS t ON t.object_id = c.object_id
LEFT JOIN sys.types AS ty ON ty.user_type_id = c.system_type_id AND ty.user_type_id = ty.system_type_id
WHERE t.is_ms_shipped = 0 AND t.is_external = 0 AND t.is_filetable = 0 AND c.is_computed = 0 AND c.is_filestream = 0
	AND c.is_column_set = 0 AND c.encryption_type IS NULL AND ISNULL(ty.name, N'') <> N'timestamp'
	-- A sparse column in a column set can't be masked (16016).
	AND NOT (c.is_sparse = 1 AND EXISTS (SELECT 1 FROM sys.columns AS s WHERE s.object_id = c.object_id AND s.is_column_set = 1))
ORDER BY [schema], [table], c.column_id;

SELECT USER_NAME(p.grantee_principal_id) AS principal, p.class_desc AS class,
	CASE p.class WHEN 3 THEN SCHEMA_NAME(p.major_id) WHEN 1 THEN OBJECT_SCHEMA_NAME(p.major_id) END AS [schema],
	CASE p.class WHEN 1 THEN OBJECT_NAME(p.major_id) END AS [table],
	CASE WHEN p.class = 1 AND p.minor_id > 0 THEN COL_NAME(p.major_id, p.minor_id) END AS [column], p.state_desc AS state
FROM sys.database_permissions AS p
WHERE p.permission_name = N'UNMASK'
ORDER BY principal, [schema], [table], [column];

SELECT name FROM sys.database_principals
WHERE type IN ('S', 'U', 'G', 'E', 'X', 'R') AND name NOT IN (N'dbo', N'guest', N'INFORMATION_SCHEMA', N'sys', N'public')
	AND is_fixed_role = 0
ORDER BY name;

SELECT CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) IN (5, 8)
	OR CAST(PARSENAME(CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), 4) AS int) >= 16, 1, 0) AS bit) AS granular;
