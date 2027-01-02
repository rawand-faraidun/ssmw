-- name: querystore.queries
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: VIEW DATABASE STATE (VIEW DATABASE PERFORMANCE STATE on 2022+)
-- params: @metric nvarchar(10) ('duration' | 'cpu' | 'reads'), @hours int, @query_id bigint (NULL: the queries with a
--         forced plan; else that one query)
-- result 1: as querystore.top
-- result 2: the queries with a forced plan (the 100 run most lately), or the one query: the columns of
--           querystore.top, with their statistics over the last @hours — executions 0 and no last_execution when they
--           didn't run in it
-- notes: Queries With Forced Plans and Tracked Queries. Unlike querystore.top, a query is listed whether it ran in the
--        window or not: a forced plan nobody runs any more is still worth seeing (and unforcing). The runtime stats
--        are read per plan (APPLY), so a few queries don't cost a scan of them all. When the session is already in the
--        database, @query_id arrives untyped (nvarchar NULL for Forced); it is only tested for NULL and compared.
--        Names are resolved last: a module locked by uncommitted DDL leaves its name NULL (error 1222 is swallowed).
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
	executions bigint NULL,
	duration_ms float NULL,
	cpu_ms float NULL,
	reads float NULL,
	last_execution datetimeoffset NULL
);

IF @query_id IS NULL
	INSERT @r (query_id, object_id)
	SELECT TOP (100) q.query_id, q.object_id
	FROM sys.query_store_plan AS p
	JOIN sys.query_store_query AS q ON q.query_id = p.query_id
	WHERE p.is_forced_plan = 1
	GROUP BY q.query_id, q.object_id
	ORDER BY MAX(p.last_execution_time) DESC, q.query_id;
ELSE
	INSERT @r (query_id, object_id)
	SELECT q.query_id, q.object_id FROM sys.query_store_query AS q WHERE q.query_id = @query_id;

WITH stats AS (
	SELECT
		p.query_id,
		SUM(a.n) AS executions,
		SUM(a.duration_ms) AS duration_ms,
		SUM(a.cpu_ms) AS cpu_ms,
		SUM(a.reads) AS reads,
		MAX(a.last_execution) AS last_execution
	FROM @r AS w
	JOIN sys.query_store_plan AS p ON p.query_id = w.query_id
	CROSS APPLY (
		SELECT
			SUM(rs.count_executions) AS n,
			SUM(rs.avg_duration * rs.count_executions) / 1000.0 AS duration_ms,
			SUM(rs.avg_cpu_time * rs.count_executions) / 1000.0 AS cpu_ms,
			SUM(rs.avg_logical_io_reads * rs.count_executions) AS reads,
			MAX(rs.last_execution_time) AS last_execution
		FROM sys.query_store_runtime_stats AS rs
		JOIN sys.query_store_runtime_stats_interval AS i ON i.runtime_stats_interval_id = rs.runtime_stats_interval_id
		WHERE rs.plan_id = p.plan_id AND rs.runtime_stats_interval_id >= @first_interval AND i.end_time >= @since
	) AS a
	GROUP BY p.query_id
)
UPDATE r
SET executions = s.executions, duration_ms = s.duration_ms, cpu_ms = s.cpu_ms, reads = s.reads,
	last_execution = s.last_execution
FROM @r AS r
JOIN stats AS s ON s.query_id = r.query_id
OPTION (RECOMPILE);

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
	ISNULL(r.executions, 0) AS executions,
	ISNULL(CASE @metric WHEN N'cpu' THEN r.cpu_ms WHEN N'reads' THEN r.reads ELSE r.duration_ms END, 0) AS total,
	ISNULL(r.duration_ms / NULLIF(r.executions, 0), 0) AS avg_duration_ms,
	ISNULL(r.cpu_ms / NULLIF(r.executions, 0), 0) AS avg_cpu_ms,
	ISNULL(r.reads / NULLIF(r.executions, 0), 0) AS avg_reads,
	CONVERT(nvarchar(19), SWITCHOFFSET(r.last_execution, 0), 120) AS last_execution,
	(SELECT TOP (1) p.plan_id FROM sys.query_store_plan AS p WHERE p.query_id = r.query_id AND p.is_forced_plan = 1)
		AS forced_plan_id
FROM @r AS r
JOIN sys.query_store_query AS q ON q.query_id = r.query_id
JOIN sys.query_store_query_text AS t ON t.query_text_id = q.query_text_id
ORDER BY total DESC, r.query_id;
