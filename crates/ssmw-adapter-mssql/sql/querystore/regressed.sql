-- name: querystore.regressed
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: VIEW DATABASE STATE (VIEW DATABASE PERFORMANCE STATE on 2022+)
-- params: @metric nvarchar(10) ('duration' | 'cpu' | 'reads'), @hours int (the recent window),
--         @history_hours int (the history before it)
-- result 1: as querystore.top
-- result 2: the 25 queries whose @metric grew most from the history to the recent window (both must have runs),
--           ranked by the extra work it cost — (recent_avg − history_avg) × recent executions, as SSMS's Total
--           statistic and Microsoft's "recently regressed" sample do, so a one-off slow run doesn't outrank a small
--           regression that runs all day: the columns of querystore.top over the recent window, and recent_avg,
--           history_avg (in the metric's unit), recent_executions, history_executions
-- notes: like SSMS's Regressed Queries, but the windows don't overlap: an interval belongs to the window it ends in
--        (end_time ≥ the window's start, as querystore.top), so with 60-minute intervals "the last hour" is the open
--        interval and the one before it. Runtime stats are per interval and plan; averages are weighted by
--        executions. Durations are stored in µs. One pass over the runtime stats, grouped by plan before the join;
--        the interval id bound lets the v2 table (2022+, keyed by interval) seek instead of scanning. Primary and
--        readable-secondary runs (2022+, replica_group_id) are counted together.
--        Names are resolved after the TOP: a module locked by uncommitted DDL leaves its name NULL (error 1222 is
--        swallowed) instead of failing the report.
SET LOCK_TIMEOUT 5000;
SELECT
	o.actual_state_desc COLLATE DATABASE_DEFAULT AS state,
	o.readonly_reason,
	o.current_storage_size_mb AS current_storage_mb,
	o.max_storage_size_mb AS max_storage_mb
FROM sys.database_query_store_options AS o;

DECLARE @now datetime2 = SYSUTCDATETIME();
DECLARE @recent_start datetimeoffset = DATEADD(hour, -@hours, @now);
DECLARE @history_start datetimeoffset = DATEADD(hour, -(@hours + @history_hours), @now);
DECLARE @first_interval bigint = (
	SELECT MIN(runtime_stats_interval_id) FROM sys.query_store_runtime_stats_interval WHERE end_time >= @history_start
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
	recent_avg float NOT NULL,
	history_avg float NOT NULL,
	history_executions bigint NOT NULL
);

WITH per_plan AS (
	SELECT
		rs.plan_id,
		SUM(IIF(i.end_time >= @recent_start, rs.count_executions, 0)) AS r_n,
		SUM(IIF(i.end_time >= @recent_start, 0, rs.count_executions)) AS h_n,
		SUM(IIF(i.end_time >= @recent_start, rs.avg_duration * rs.count_executions, 0)) / 1000.0 AS duration_ms,
		SUM(IIF(i.end_time >= @recent_start, rs.avg_cpu_time * rs.count_executions, 0)) / 1000.0 AS cpu_ms,
		SUM(IIF(i.end_time >= @recent_start, rs.avg_logical_io_reads * rs.count_executions, 0)) AS reads,
		SUM(IIF(i.end_time >= @recent_start, 0, rs.count_executions * CASE @metric
			WHEN N'cpu' THEN rs.avg_cpu_time / 1000.0
			WHEN N'reads' THEN rs.avg_logical_io_reads
			ELSE rs.avg_duration / 1000.0 END)) AS h_metric,
		MAX(IIF(i.end_time >= @recent_start, rs.last_execution_time, NULL)) AS last_execution
	FROM sys.query_store_runtime_stats AS rs
	JOIN sys.query_store_runtime_stats_interval AS i ON i.runtime_stats_interval_id = rs.runtime_stats_interval_id
	WHERE i.end_time >= @history_start AND rs.runtime_stats_interval_id >= @first_interval
	GROUP BY rs.plan_id
), per_query AS (
	SELECT
		p.query_id,
		SUM(pp.r_n) AS executions,
		SUM(pp.h_n) AS history_executions,
		SUM(pp.duration_ms) AS duration_ms,
		SUM(pp.cpu_ms) AS cpu_ms,
		SUM(pp.reads) AS reads,
		SUM(pp.h_metric) AS h_metric,
		MAX(pp.last_execution) AS last_execution
	FROM per_plan AS pp
	JOIN sys.query_store_plan AS p ON p.plan_id = pp.plan_id
	GROUP BY p.query_id
	HAVING SUM(pp.r_n) > 0 AND SUM(pp.h_n) > 0
), compared AS (
	SELECT
		pq.*,
		CAST(CASE @metric WHEN N'cpu' THEN pq.cpu_ms WHEN N'reads' THEN pq.reads ELSE pq.duration_ms END AS float)
			/ NULLIF(pq.executions, 0) AS recent_avg,
		CAST(pq.h_metric AS float) / NULLIF(pq.history_executions, 0) AS history_avg
	FROM per_query AS pq
)
INSERT @r
SELECT TOP (25)
	c.query_id,
	q.object_id,
	NULL,
	c.executions,
	c.duration_ms,
	c.cpu_ms,
	c.reads,
	c.last_execution,
	c.recent_avg,
	c.history_avg,
	c.history_executions
FROM compared AS c
JOIN sys.query_store_query AS q ON q.query_id = c.query_id
WHERE c.recent_avg > c.history_avg
ORDER BY (c.recent_avg - c.history_avg) * c.executions DESC, c.query_id;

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
	CASE @metric WHEN N'cpu' THEN r.cpu_ms WHEN N'reads' THEN r.reads ELSE r.duration_ms END AS total,
	r.duration_ms / NULLIF(r.executions, 0) AS avg_duration_ms,
	r.cpu_ms / NULLIF(r.executions, 0) AS avg_cpu_ms,
	r.reads / NULLIF(r.executions, 0) AS avg_reads,
	CONVERT(nvarchar(19), SWITCHOFFSET(r.last_execution, 0), 120) AS last_execution,
	(SELECT TOP (1) p.plan_id FROM sys.query_store_plan AS p WHERE p.query_id = r.query_id AND p.is_forced_plan = 1)
		AS forced_plan_id,
	r.recent_avg,
	r.history_avg,
	r.executions AS recent_executions,
	r.history_executions
FROM @r AS r
JOIN sys.query_store_query AS q ON q.query_id = r.query_id
JOIN sys.query_store_query_text AS t ON t.query_text_id = q.query_text_id
ORDER BY (r.recent_avg - r.history_avg) * r.executions DESC, r.query_id;
