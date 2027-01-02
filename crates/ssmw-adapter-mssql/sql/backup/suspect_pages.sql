-- name: backup.suspect_pages
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: SELECT on msdb.dbo.suspect_pages (public in msdb by default)
-- params: @database sysname
-- result: pages still to fix (event 1 = 823/824 error, 2 = bad checksum, 3 = torn page; not 4 restored,
--         5 repaired, 7 deallocated by DBCC): file_id, page_id, event, error_count, last_update_date
-- notes: msdb keeps at most 1000 rows; SQL Server records them, a restore or repair marks them fixed.
SET LOCK_TIMEOUT 5000;
SELECT
	p.file_id,
	CAST(p.page_id AS bigint) AS page_id,
	CASE p.event_type WHEN 1 THEN N'823/824 error' WHEN 2 THEN N'bad checksum' ELSE N'torn page' END AS event,
	p.error_count,
	CONVERT(nvarchar(30), p.last_update_date, 120) AS last_update_date
FROM msdb.dbo.suspect_pages AS p
WHERE p.database_id = DB_ID(@database)
	AND p.event_type IN (1, 2, 3)
	-- Rows of an earlier database that had the same id don't count.
	AND p.last_update_date >= (SELECT d.create_date FROM sys.databases AS d WHERE d.database_id = DB_ID(@database))
ORDER BY p.file_id, p.page_id;
