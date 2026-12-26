-- name: properties.object
-- min_version: 11
-- scope: database
-- params: @object_id int
-- permissions: object visibility only (sys.partitions / sys.allocation_units, no VIEW DATABASE STATE)
-- result: property, value
SELECT p.property, p.value
FROM sys.objects AS o
JOIN sys.schemas AS s ON s.schema_id = o.schema_id
CROSS APPLY (VALUES
	(1, N'Name', o.name COLLATE DATABASE_DEFAULT),
	(2, N'Schema', s.name COLLATE DATABASE_DEFAULT),
	(3, N'Type', REPLACE(LOWER(o.type_desc COLLATE DATABASE_DEFAULT), N'_', N' ')),
	(4, N'Created', CONVERT(nvarchar(30), o.create_date, 120)),
	(5, N'Modified', CONVERT(nvarchar(30), o.modify_date, 120)),
	(6, N'Row count', CASE WHEN o.type IN ('U', 'V') THEN (
		SELECT CAST(SUM(pt.rows) AS nvarchar(30)) FROM sys.partitions AS pt
		WHERE pt.object_id = o.object_id AND pt.index_id IN (0, 1)) END),
	(7, N'Reserved (KB)', CASE WHEN o.type IN ('U', 'V') THEN (
		SELECT CAST(SUM(au.total_pages) * 8 AS nvarchar(30)) FROM sys.partitions AS pt
		JOIN sys.allocation_units AS au ON au.container_id = pt.partition_id
		WHERE pt.object_id = o.object_id) END),
	(8, N'Description', (SELECT CAST(ep.value AS nvarchar(4000)) FROM sys.extended_properties AS ep
		WHERE ep.class = 1 AND ep.major_id = o.object_id AND ep.minor_id = 0 AND ep.name = N'MS_Description'))
) AS p (ord, property, value)
WHERE o.object_id = @object_id AND p.value IS NOT NULL
ORDER BY p.ord;
