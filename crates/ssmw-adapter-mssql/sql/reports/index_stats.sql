-- name: reports.index_stats
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: the index list: metadata visibility. Sizes: VIEW DATABASE STATE (or … PERFORMANCE STATE, 2022+).
--              Usage: VIEW SERVER STATE (or VIEW SERVER PERFORMANCE STATE, 2022+); on Azure SQL Database VIEW
--              DATABASE STATE. Fragmentation: CONTROL on the table (tables without it are not measured). Whatever is
--              missing comes back NULL / 0 and result 2 says what was visible.
-- params: @fragmentation bit (1: measure fragmentation in LIMITED mode, index by index — reads the upper levels of
--         each rowstore index; takes IS locks, so a table held under Sch-M for 5 s fails the report with 1222)
-- result 1: rowstore indexes of user tables (memory-optimized tables left out), 2000 at most, largest first:
--         schema_name, table_name, index_name, index_type, is_primary_key, is_unique, is_disabled, allow_page_locks,
--         page_count, fragmentation (percent weighted by pages across partitions, NULL when not measured), seeks,
--         scans, lookups, updates (since the last restart), last_used (yyyy-mm-dd hh:mm:ss)
-- result 2: sizes_visible, usage_visible bit
SET LOCK_TIMEOUT 5000;
DECLARE @sizes bit = IIF(HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DATABASE STATE') = 1
	OR HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE') = 1, 1, 0);
DECLARE @usage bit = IIF(
	IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, @sizes,
		IIF(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE') = 1
			OR HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE') = 1, 1, 0)) = 1, 1, 0);

DECLARE @ix TABLE (object_id int, index_id int, PRIMARY KEY (object_id, index_id));
INSERT @ix
SELECT TOP (2000) i.object_id, i.index_id
FROM sys.indexes AS i
JOIN sys.tables AS t ON t.object_id = i.object_id
WHERE t.is_ms_shipped = 0 AND t.is_memory_optimized = 0 AND i.index_id > 0 AND i.type IN (1, 2)
	AND i.is_hypothetical = 0;

DECLARE @pages TABLE (object_id int, index_id int, page_count bigint, PRIMARY KEY (object_id, index_id));
IF @sizes = 1
	INSERT @pages
	SELECT p.object_id, p.index_id, SUM(p.used_page_count)
	FROM sys.dm_db_partition_stats AS p
	JOIN @ix AS x ON x.object_id = p.object_id AND x.index_id = p.index_id
	GROUP BY p.object_id, p.index_id;

DECLARE @frag TABLE (object_id int, index_id int, page_count bigint, fragmentation float,
	PRIMARY KEY (object_id, index_id));
IF @fragmentation = 1
	INSERT @frag
	SELECT x.object_id, x.index_id, SUM(ps.page_count),
		SUM(ps.avg_fragmentation_in_percent * ps.page_count) / NULLIF(SUM(ps.page_count), 0)
	FROM @ix AS x
	JOIN sys.indexes AS i ON i.object_id = x.object_id AND i.index_id = x.index_id
	CROSS APPLY sys.dm_db_index_physical_stats(DB_ID(), x.object_id, x.index_id, NULL, 'LIMITED') AS ps
	WHERE i.is_disabled = 0
		AND HAS_PERMS_BY_NAME(QUOTENAME(OBJECT_SCHEMA_NAME(x.object_id)) + N'.' + QUOTENAME(OBJECT_NAME(x.object_id)),
			N'OBJECT', N'CONTROL') = 1
		AND ps.alloc_unit_type_desc = N'IN_ROW_DATA' AND ps.index_level = 0
	GROUP BY x.object_id, x.index_id;

DECLARE @use TABLE (object_id int, index_id int, seeks bigint, scans bigint, lookups bigint, updates bigint,
	last_used datetime, PRIMARY KEY (object_id, index_id));
IF @usage = 1
	INSERT @use
	SELECT u.object_id, u.index_id, u.user_seeks, u.user_scans, u.user_lookups, u.user_updates,
		(SELECT MAX(v.x) FROM (VALUES (u.last_user_seek), (u.last_user_scan), (u.last_user_lookup)) AS v(x))
	FROM sys.dm_db_index_usage_stats AS u
	JOIN @ix AS x ON x.object_id = u.object_id AND x.index_id = u.index_id
	WHERE u.database_id = DB_ID();

SELECT
	OBJECT_SCHEMA_NAME(i.object_id) AS schema_name,
	OBJECT_NAME(i.object_id) AS table_name,
	i.name AS index_name,
	i.type_desc COLLATE DATABASE_DEFAULT AS index_type,
	i.is_primary_key,
	i.is_unique,
	i.is_disabled,
	i.allow_page_locks,
	COALESCE(f.page_count, p.page_count, 0) AS page_count,
	CAST(f.fragmentation AS decimal(5, 1)) AS fragmentation,
	ISNULL(u.seeks, 0) AS seeks,
	ISNULL(u.scans, 0) AS scans,
	ISNULL(u.lookups, 0) AS lookups,
	ISNULL(u.updates, 0) AS updates,
	CONVERT(nvarchar(19), u.last_used, 120) AS last_used
FROM @ix AS x
JOIN sys.indexes AS i ON i.object_id = x.object_id AND i.index_id = x.index_id
LEFT JOIN @pages AS p ON p.object_id = x.object_id AND p.index_id = x.index_id
LEFT JOIN @frag AS f ON f.object_id = x.object_id AND f.index_id = x.index_id
LEFT JOIN @use AS u ON u.object_id = x.object_id AND u.index_id = x.index_id
ORDER BY page_count DESC, schema_name, table_name, index_name;
SELECT @sizes AS sizes_visible, @usage AS usage_visible;
