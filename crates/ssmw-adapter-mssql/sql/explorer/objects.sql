-- name: explorer.objects
-- min_version: 11
-- scope: database
-- params: @types nvarchar(20) (comma-separated sys.objects types, e.g. N'P,PC' or N'IF,TF,FT')
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT o.name, s.name AS schema_name, CAST(o.object_id AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail, CAST(0 AS tinyint) AS state
FROM sys.objects AS o
JOIN sys.schemas AS s ON s.schema_id = o.schema_id
WHERE o.is_ms_shipped = 0 AND CHARINDEX(N',' + RTRIM(o.type) + N',', N',' + @types + N',') > 0
ORDER BY s.name, o.name;
