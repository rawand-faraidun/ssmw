-- name: script.outline
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION (lists what the login can see)
-- params: none
-- result 1 (tables and modules): object_id, type (sys.objects), schema, name, parent_schema and parent (triggers),
--          row_count (tables), modified
-- result 2 (what they stand on): kind (SC schema, RO role, US user, TY type, XS XML schema collection, PF partition
--          function, PS partition scheme, DT database trigger), schema, name, text (XS: the schemas; PF: the type; PS:
--          the function), side (PF: 1 = RANGE RIGHT)
-- result 3 (values between a function's partitions, or the filegroups of a scheme, in order): kind, name, value, type
-- result 4 (who needs whom): object_id, needs
-- result 5 (permissions on objects, schemas and the database): class, schema, name, column_name, state, permission, grantee
-- result 6 (who is in which role): role, member
SET LOCK_TIMEOUT 5000;

SELECT
	o.object_id,
	RTRIM(o.type) AS type,
	SCHEMA_NAME(o.schema_id) AS [schema],
	o.name,
	OBJECT_SCHEMA_NAME(NULLIF(o.parent_object_id, 0)) AS parent_schema,
	OBJECT_NAME(NULLIF(o.parent_object_id, 0)) AS parent,
	CASE WHEN o.type = 'U' THEN (
		SELECT SUM(p.rows) FROM sys.partitions AS p WHERE p.object_id = o.object_id AND p.index_id IN (0, 1)
	) END AS row_count,
	CONVERT(nvarchar(19), o.modify_date, 120) AS modified
FROM sys.objects AS o
WHERE o.is_ms_shipped = 0
	AND o.type IN ('U', 'V', 'P', 'PC', 'FN', 'FS', 'IF', 'TF', 'FT', 'AF', 'SN', 'SO', 'TR', 'TA')
	-- A history table comes with the table it belongs to.
	AND NOT EXISTS (SELECT 1 FROM sys.tables AS t WHERE t.history_table_id = o.object_id)
	-- SSMS keeps its diagrams in these.
	AND NOT EXISTS (
		SELECT 1 FROM sys.extended_properties AS e
		WHERE e.class = 1 AND e.major_id = o.object_id AND e.minor_id = 0 AND e.name = N'microsoft_database_tools_support'
	)
ORDER BY [schema], o.name;

SELECT N'SC' AS kind, CAST(NULL AS sysname) AS [schema], s.name, CAST(NULL AS nvarchar(max)) AS text, CAST(0 AS bit) AS side
FROM sys.schemas AS s
WHERE s.name NOT IN (N'dbo', N'guest', N'sys', N'INFORMATION_SCHEMA')
	AND NOT EXISTS (SELECT 1 FROM sys.database_principals AS p WHERE p.is_fixed_role = 1 AND p.name = s.name)
UNION ALL
SELECT N'RO', NULL, p.name, NULL, 0
FROM sys.database_principals AS p
WHERE p.type = 'R' AND p.is_fixed_role = 0 AND p.name <> N'public'
UNION ALL
SELECT N'US', NULL, p.name, NULL, 0
FROM sys.database_principals AS p
WHERE p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K') AND p.principal_id > 4 AND p.name NOT LIKE N'##%'
UNION ALL
SELECT N'TY', SCHEMA_NAME(t.schema_id), t.name, NULL, 0
FROM sys.types AS t
WHERE t.is_user_defined = 1
UNION ALL
SELECT N'XS', SCHEMA_NAME(x.schema_id), x.name,
	CAST(xml_schema_namespace(SCHEMA_NAME(x.schema_id), x.name) AS nvarchar(max)), 0
FROM sys.xml_schema_collections AS x
WHERE x.schema_id <> 4
UNION ALL
SELECT N'PF', NULL, f.name,
	CASE
		WHEN t.name IN (N'nvarchar', N'nchar') THEN CONCAT(t.name, N'(', p.max_length / 2, N')')
		WHEN t.name IN (N'varchar', N'char', N'varbinary', N'binary') THEN CONCAT(t.name, N'(', p.max_length, N')')
		WHEN t.name IN (N'decimal', N'numeric') THEN CONCAT(t.name, N'(', p.precision, N', ', p.scale, N')')
		WHEN t.name IN (N'datetime2', N'datetimeoffset', N'time') THEN CONCAT(t.name, N'(', p.scale, N')')
		ELSE t.name
	END,
	f.boundary_value_on_right
FROM sys.partition_functions AS f
JOIN sys.partition_parameters AS p ON p.function_id = f.function_id
JOIN sys.types AS t ON t.user_type_id = p.system_type_id
WHERE f.is_system = 0
UNION ALL
SELECT N'PS', NULL, s.name, f.name, 0
FROM sys.partition_schemes AS s
JOIN sys.partition_functions AS f ON f.function_id = s.function_id
UNION ALL
SELECT N'DT', NULL, t.name, NULL, 0
FROM sys.triggers AS t
WHERE t.parent_class = 0 AND t.is_ms_shipped = 0
ORDER BY kind, [schema], name;

SELECT v.kind, v.name, v.value, v.type
FROM (
	SELECT N'PF' AS kind, f.name, r.boundary_id AS place,
		CASE
			WHEN SQL_VARIANT_PROPERTY(r.value, 'BaseType') IN (N'binary', N'varbinary')
				THEN CONVERT(nvarchar(max), CONVERT(varbinary(8000), r.value), 1)
			WHEN SQL_VARIANT_PROPERTY(r.value, 'BaseType') IN (N'float', N'real') THEN CONVERT(nvarchar(max), CONVERT(float, r.value), 3)
			ELSE CONVERT(nvarchar(max), r.value, 126)
		END AS value,
		CAST(SQL_VARIANT_PROPERTY(r.value, 'BaseType') AS sysname) AS type
	FROM sys.partition_functions AS f
	JOIN sys.partition_range_values AS r ON r.function_id = f.function_id
	WHERE f.is_system = 0
	UNION ALL
	SELECT N'PS', s.name, d.destination_id, g.name, NULL
	FROM sys.partition_schemes AS s
	JOIN sys.destination_data_spaces AS d ON d.partition_scheme_id = s.data_space_id
	JOIN sys.filegroups AS g ON g.data_space_id = d.data_space_id
) AS v
ORDER BY v.kind, v.name, v.place;

-- A constraint's or computed column's need is its table's.
SELECT DISTINCT COALESCE(NULLIF(o.parent_object_id, 0), o.object_id) AS object_id, d.referenced_id AS needs
FROM sys.sql_expression_dependencies AS d
JOIN sys.objects AS o ON o.object_id = d.referencing_id
WHERE d.referencing_class = 1 AND d.referenced_class = 1 AND d.referenced_id IS NOT NULL
	AND d.referenced_database_name IS NULL AND d.referenced_server_name IS NULL
	-- A trigger comes after everything anyway.
	AND o.type NOT IN ('TR', 'TA')
	AND d.referenced_id <> COALESCE(NULLIF(o.parent_object_id, 0), o.object_id);

SELECT
	p.class,
	CASE WHEN p.class = 1 THEN OBJECT_SCHEMA_NAME(p.major_id) END AS [schema],
	CASE p.class WHEN 1 THEN OBJECT_NAME(p.major_id) WHEN 3 THEN SCHEMA_NAME(p.major_id) END AS name,
	CASE WHEN p.class = 1 AND p.minor_id > 0 THEN COL_NAME(p.major_id, p.minor_id) END AS column_name,
	RTRIM(p.state) AS state,
	p.permission_name AS permission,
	u.name AS grantee
FROM sys.database_permissions AS p
JOIN sys.database_principals AS u ON u.principal_id = p.grantee_principal_id
LEFT JOIN sys.objects AS o ON p.class = 1 AND o.object_id = p.major_id
WHERE p.state <> 'R'
	AND (
		(p.class = 1 AND o.is_ms_shipped = 0)
		OR (p.class = 3 AND SCHEMA_NAME(p.major_id) NOT IN (N'sys', N'INFORMATION_SCHEMA'))
		-- Everybody may connect to a database they are a user of: CREATE USER says that already.
		OR (p.class = 0 AND p.permission_name <> N'CONNECT' AND p.major_id = 0 AND u.name <> N'public')
	)
ORDER BY p.class, [schema], name, column_name, grantee, permission;

SELECT r.name AS role, m.name AS member
FROM sys.database_role_members AS x
JOIN sys.database_principals AS r ON r.principal_id = x.role_principal_id
JOIN sys.database_principals AS m ON m.principal_id = x.member_principal_id
WHERE m.name <> N'dbo'
ORDER BY role, member;
