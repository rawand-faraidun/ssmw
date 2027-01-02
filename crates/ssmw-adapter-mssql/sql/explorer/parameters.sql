-- name: explorer.parameters
-- min_version: 11
-- scope: object
-- params: @object_id int
-- detail: "(int, Input)" like SSMS. Default markers only for CLR modules: sys.parameters.has_default_value is always 0
--         for T-SQL modules; theirs are read from the definition.
-- result 1: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
-- result 2: definition (NULL: CLR, encrypted, or the login may not see it)
SELECT IIF(p.parameter_id = 0, N'Returns', p.name) AS name, CAST(NULL AS sysname) AS schema_name,
	CAST(p.parameter_id AS bigint) AS object_id,
	CONCAT(N'(', t.name,
		CASE WHEN t.name IN (N'varchar', N'char', N'varbinary', N'binary')
			THEN CONCAT(N'(', IIF(p.max_length = -1, N'max', CAST(p.max_length AS nvarchar(10))), N')')
		WHEN t.name IN (N'nvarchar', N'nchar') THEN CONCAT(N'(', IIF(p.max_length = -1, N'max', CAST(p.max_length / 2 AS nvarchar(10))), N')')
		WHEN t.name IN (N'decimal', N'numeric') THEN CONCAT(N'(', p.precision, N',', p.scale, N')') ELSE N'' END,
		CASE WHEN p.parameter_id = 0 THEN N'' WHEN p.is_output = 1 THEN N', Input/Output' WHEN p.is_readonly = 1 THEN N', Input, Read-only' ELSE N', Input' END,
		CASE
			WHEN p.parameter_id = 0 THEN N''
			WHEN p.has_default_value = 1 THEN N', Default'
			WHEN EXISTS (SELECT 1 FROM sys.assembly_modules AS m WHERE m.object_id = p.object_id) THEN N', No default'
			ELSE N'' END,
		N')') AS detail,
	CAST(0 AS tinyint) AS state
FROM sys.parameters AS p
JOIN sys.types AS t ON t.user_type_id = p.user_type_id
WHERE p.object_id = @object_id
ORDER BY p.parameter_id;

SELECT m.definition
FROM sys.sql_modules AS m
WHERE m.object_id = @object_id;
