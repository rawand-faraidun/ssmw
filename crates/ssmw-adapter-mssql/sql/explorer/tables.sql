-- name: explorer.tables
-- min_version: 13
-- scope: database
-- params: @system bit
-- result: name, schema_name, object_id, detail, row_count (as the metadata counts them; NULL for external and memory-optimized tables, and when a lock hides them), state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SET NOCOUNT ON;
DECLARE @rows table (object_id int NOT NULL PRIMARY KEY, total bigint NULL);
-- The list matters, the counts are extra: a table being truncated elsewhere must not hold up the others.
SET LOCK_TIMEOUT 2000;
BEGIN TRY
	INSERT @rows (object_id, total)
	SELECT p.object_id, SUM(p.rows)
	FROM sys.partitions AS p
	WHERE p.index_id IN (0, 1)
	GROUP BY p.object_id;
END TRY
BEGIN CATCH
	SET LOCK_TIMEOUT 5000;
END CATCH;
SET LOCK_TIMEOUT 5000;
SELECT o.name, s.name AS schema_name, CAST(o.object_id AS bigint) AS object_id,
	CASE
		WHEN t.is_external = 1 THEN N'External'
		WHEN t.is_memory_optimized = 1 AND t.temporal_type = 2 THEN N'System-Versioned, Memory-Optimized'
		WHEN t.is_memory_optimized = 1 THEN N'Memory-Optimized'
		WHEN t.temporal_type = 2 THEN N'System-Versioned'
	END AS detail,
	-- sys.partitions doesn't count the rows of memory-optimized tables.
	CASE WHEN ISNULL(t.is_external, 0) = 0 AND ISNULL(t.is_memory_optimized, 0) = 0 THEN r.total END AS row_count,
	CAST(0 AS tinyint) AS state
FROM sys.objects AS o
JOIN sys.schemas AS s ON s.schema_id = o.schema_id
LEFT JOIN sys.tables AS t ON t.object_id = o.object_id
LEFT JOIN @rows AS r ON r.object_id = o.object_id
WHERE (@system = 0 AND o.type = 'U' AND o.is_ms_shipped = 0)
	OR (@system = 1 AND (o.type = 'S' OR (o.type = 'U' AND o.is_ms_shipped = 1)))
ORDER BY s.name, o.name;
