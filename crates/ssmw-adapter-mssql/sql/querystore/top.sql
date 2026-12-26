-- name: querystore.top
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: VIEW DATABASE STATE (VIEW DATABASE PERFORMANCE STATE on 2022+)
-- params: @metric nvarchar(10) ('duration' | 'cpu' | 'reads'), @hours int
-- result 1: state (actual_state_desc: OFF, READ_ONLY, READ_WRITE, ERROR), readonly_reason, current_storage_mb,
--           max_storage_mb
-- result 2: the 25 queries with the highest total of @metric over plans executed in the last @hours: query_id,
--           object_name (schema.module; NULL for ad hoc, or a module dropped / not visible), query_text (≤ 4000), plans, executions,
--           total (in the metric's unit: ms, or 8 KB pages for reads — SSMS shows KB), avg_duration_ms, avg_cpu_ms, avg_reads, last_execution
--           (yyyy-mm-dd hh:mm:ss UTC), forced_plan_id
-- notes: runtime stats are per interval and plan; averages are weighted by executions. Durations are stored in µs.
--        An interval belongs to the window it ends in. The interval id bound lets the v2 runtime stats table (2022+,
--        keyed by interval) seek instead of scanning. Names are resolved after the TOP: a module locked by uncommitted
--        DDL leaves its name NULL (error 1222 is swallowed) instead of failing the report.
SET LOCK_TIMEOUT 5000;
SELECT
	o.actual_state_desc COLLATE DATABASE_DEFAULT AS state,
	o.readonly_reason,
	o.current_storage_size_mb AS current_storage_mb,
	o.max_storage_size_mb AS max_storage_mb
FROM sys.database_query_store_options AS o;

DECLARE @since datetimeoffset = DATEADD(hour, -@hours, SYSUTCDATETIME());
DECLARE @first_interval bigint = (
	SELECT MIN(runtime_stats_interval_id) FROM sys.query_store_runtime_stats_interval WHERE end_time >= @since
);
DECLARE @r TABLE (
	query_id bigint PRIMARY KEY,
	object_id int NOT NULL,
	object_name nvarchar(257) NULL,
	executions bigint NOT NULL,
	duration_ms float NOT NULL,
	cpu_ms float NOT NULL,
	reads float NOT NULL,
	last_execution datetimeoffset NULL,
	total float NULL
);

WITH stats AS (
	SELECT
		p.query_id,
		SUM(rs.count_executions) AS executions,
		SUM(rs.avg_duration * rs.count_executions) / 1000.0 AS duration_ms,
		SUM(rs.avg_cpu_time * rs.count_executions) / 1000.0 AS cpu_ms,
		SUM(rs.avg_logical_io_reads * rs.count_executions) AS reads,
		MAX(rs.last_execution_time) AS last_execution
	FROM sys.query_store_runtime_stats AS rs
	JOIN sys.query_store_runtime_stats_interval AS i ON i.runtime_stats_interval_id = rs.runtime_stats_interval_id
	JOIN sys.query_store_plan AS p ON p.plan_id = rs.plan_id
	WHERE i.end_time >= @since AND rs.runtime_stats_interval_id >= @first_interval
	GROUP BY p.query_id
)
INSERT @r
SELECT TOP (25)
	s.query_id,
	q.object_id,
	NULL,
	s.executions,
	s.duration_ms,
	s.cpu_ms,
	s.reads,
	s.last_execution,
	CASE @metric WHEN N'cpu' THEN s.cpu_ms WHEN N'reads' THEN s.reads ELSE s.duration_ms END
FROM stats AS s
JOIN sys.query_store_query AS q ON q.query_id = s.query_id
ORDER BY CASE @metric WHEN N'cpu' THEN s.cpu_ms WHEN N'reads' THEN s.reads ELSE s.duration_ms END DESC, s.query_id;

BEGIN TRY
	UPDATE r SET object_name = CONCAT(OBJECT_SCHEMA_NAME(r.object_id), N'.', OBJECT_NAME(r.object_id))
	FROM @r AS r
	WHERE r.object_id <> 0 AND OBJECT_NAME(r.object_id) IS NOT NULL;
END TRY
BEGIN CATCH
	IF ERROR_NUMBER() <> 1222 THROW;
END CATCH;

SELECT
	r.query_id,
	r.object_name,
	LEFT(t.query_sql_text, 4000) AS query_text,
	(SELECT COUNT(*) FROM sys.query_store_plan AS p WHERE p.query_id = r.query_id) AS plans,
	r.executions,
	r.total,
	r.duration_ms / NULLIF(r.executions, 0) AS avg_duration_ms,
	r.cpu_ms / NULLIF(r.executions, 0) AS avg_cpu_ms,
	r.reads / NULLIF(r.executions, 0) AS avg_reads,
	CONVERT(nvarchar(19), SWITCHOFFSET(r.last_execution, 0), 120) AS last_execution,
	(SELECT TOP (1) p.plan_id FROM sys.query_store_plan AS p WHERE p.query_id = r.query_id AND p.is_forced_plan = 1)
		AS forced_plan_id
FROM @r AS r
JOIN sys.query_store_query AS q ON q.query_id = r.query_id
JOIN sys.query_store_query_text AS t ON t.query_text_id = q.query_text_id
ORDER BY r.total DESC, r.query_id;
