-- name: reports.disk_usage
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: files: any user of the database. Tables: VIEW DATABASE STATE (or VIEW DATABASE PERFORMANCE STATE on
--              2022+); without it result 2 is empty and result 3 says so.
-- params: none
-- result 1 (files): name, type (ROWS / LOG / FILESTREAM / …), size_mb, used_mb (NULL when unknown), max_size_mb
--           (-1 unlimited), growth ("64 MB", "512 KB", "10 %", "None")
-- result 2 (tables, largest first, 1000 at most): schema_name, table_name, row_count, reserved_kb, data_kb,
--           index_kb, unused_kb — as sp_spaceused counts them, internal tables (XML indexes, full-text, …) included
--           in their parent's reserved / index space
-- result 3: tables_visible bit
SET LOCK_TIMEOUT 5000;
SELECT
	f.name COLLATE DATABASE_DEFAULT AS name,
	f.type_desc COLLATE DATABASE_DEFAULT AS type,
	CAST(f.size / 128.0 AS decimal(18, 2)) AS size_mb,
	CAST(FILEPROPERTY(f.name, 'SpaceUsed') / 128.0 AS decimal(18, 2)) AS used_mb,
	IIF(f.max_size = -1, -1, CAST(f.max_size / 128 AS bigint)) AS max_size_mb,
	CASE
		WHEN f.growth = 0 THEN N'None'
		WHEN f.is_percent_growth = 1 THEN CONCAT(f.growth, N' %')
		WHEN f.growth % 128 = 0 THEN CONCAT(f.growth / 128, N' MB')
		ELSE CONCAT(f.growth * 8, N' KB')
	END AS growth
FROM sys.database_files AS f
ORDER BY f.type, f.file_id;

DECLARE @visible bit = IIF(HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DATABASE STATE') = 1
	OR HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE') = 1, 1, 0);
IF @visible = 1
	SELECT TOP (1000)
		SCHEMA_NAME(t.schema_id) AS schema_name,
		t.name AS table_name,
		SUM(IIF(it.object_id IS NULL AND ps.index_id IN (0, 1), ps.row_count, 0)) AS row_count,
		SUM(ps.reserved_page_count) * 8 AS reserved_kb,
		SUM(IIF(it.object_id IS NULL AND ps.index_id IN (0, 1),
			ps.in_row_data_page_count + ps.lob_used_page_count + ps.row_overflow_used_page_count, 0)) * 8 AS data_kb,
		(SUM(ps.used_page_count) - SUM(IIF(it.object_id IS NULL AND ps.index_id IN (0, 1),
			ps.in_row_data_page_count + ps.lob_used_page_count + ps.row_overflow_used_page_count, 0))) * 8 AS index_kb,
		(SUM(ps.reserved_page_count) - SUM(ps.used_page_count)) * 8 AS unused_kb
	FROM sys.dm_db_partition_stats AS ps
	-- The internal tables sp_spaceused adds to their parent.
	LEFT JOIN sys.internal_tables AS it ON it.object_id = ps.object_id
		AND it.internal_type IN (202, 204, 207, 211, 212, 213, 214, 215, 216, 221, 222, 236)
	JOIN sys.tables AS t ON t.object_id = COALESCE(it.parent_object_id, ps.object_id)
	WHERE t.is_ms_shipped = 0
	GROUP BY t.schema_id, t.name
	ORDER BY reserved_kb DESC, schema_name, table_name;
ELSE
	SELECT TOP (0) CAST(NULL AS sysname) AS schema_name, CAST(NULL AS sysname) AS table_name,
		CAST(NULL AS bigint) AS row_count, CAST(NULL AS bigint) AS reserved_kb, CAST(NULL AS bigint) AS data_kb,
		CAST(NULL AS bigint) AS index_kb, CAST(NULL AS bigint) AS unused_kb;
SELECT @visible AS tables_visible;
