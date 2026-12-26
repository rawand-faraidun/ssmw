-- name: querystore.plans
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: VIEW DATABASE STATE (VIEW DATABASE PERFORMANCE STATE on 2022+)
-- params: @query_id bigint, @hours int (the same window as querystore.top)
-- result: the query's 50 newest plans: plan_id, is_forced, force_failures, last_force_failure, executions,
--         avg_duration_ms, avg_cpu_ms, avg_reads (pages) — over plans' runs in the last @hours; last_execution
--         (yyyy-mm-dd hh:mm:ss UTC), plan_xml (showplan text; the adapter drops what doesn't parse)
-- notes: statistics are aggregated before the plan text is joined, so the nvarchar(max) plan isn't carried through the
--        aggregate.
SET LOCK_TIMEOUT 5000;
WITH s AS (
	SELECT
		rs.plan_id,
		SUM(rs.count_executions) AS executions,
		SUM(rs.avg_duration * rs.count_executions) / NULLIF(SUM(rs.count_executions), 0) / 1000.0 AS avg_duration_ms,
		SUM(rs.avg_cpu_time * rs.count_executions) / NULLIF(SUM(rs.count_executions), 0) / 1000.0 AS avg_cpu_ms,
		SUM(rs.avg_logical_io_reads * rs.count_executions) / NULLIF(SUM(rs.count_executions), 0) AS avg_reads,
		MAX(rs.last_execution_time) AS last_execution
	FROM sys.query_store_runtime_stats AS rs
	JOIN sys.query_store_runtime_stats_interval AS i ON i.runtime_stats_interval_id = rs.runtime_stats_interval_id
	JOIN sys.query_store_plan AS p ON p.plan_id = rs.plan_id
	WHERE p.query_id = @query_id AND i.end_time >= DATEADD(hour, -@hours, SYSUTCDATETIME())
	GROUP BY rs.plan_id
)
SELECT TOP (50)
	p.plan_id,
	p.is_forced_plan AS is_forced,
	p.force_failure_count AS force_failures,
	p.last_force_failure_reason_desc COLLATE DATABASE_DEFAULT AS last_force_failure,
	ISNULL(s.executions, 0) AS executions,
	CAST(s.avg_duration_ms AS float) AS avg_duration_ms,
	CAST(s.avg_cpu_ms AS float) AS avg_cpu_ms,
	CAST(s.avg_reads AS float) AS avg_reads,
	CONVERT(nvarchar(19), SWITCHOFFSET(s.last_execution, 0), 120) AS last_execution,
	p.query_plan AS plan_xml
FROM sys.query_store_plan AS p
LEFT JOIN s ON s.plan_id = p.plan_id
WHERE p.query_id = @query_id
ORDER BY p.plan_id DESC;
