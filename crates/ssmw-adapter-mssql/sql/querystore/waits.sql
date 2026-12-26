-- name: querystore.waits
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the [db].sys.sp_executesql hop)
-- permissions: VIEW DATABASE STATE (VIEW DATABASE PERFORMANCE STATE on 2022+)
-- params: @hours int, @category int (NULL: only the categories; else also the queries that waited on it most)
-- result 1: as querystore.top
-- result 2: available (bit): whether Query Store keeps wait statistics here (SQL Server 2017+, Azure SQL DB and MI);
--           capturing (bit): whether it is capturing them now (WAIT_STATS_CAPTURE_MODE = ON)
-- result 3: the wait categories waited on in the last @hours, most first: wait_category, wait_category_desc, total_ms,
--           queries
-- result 4 (with @category): the 25 queries that waited on it most: the columns of querystore.top over the window,
--           with total = their wait in the category (ms)
-- notes: like SSMS's Query Wait Statistics. sys.query_store_wait_stats is per interval, plan, category and execution
--        type; an interval belongs to the window it ends in. The view is only compiled where it exists (dynamic SQL),
--        so 2016 answers available = 0 instead of error 208. The interval id bound lets the v2 tables (2022+, keyed by
--        interval) seek. Names are resolved last: a module locked by uncommitted DDL leaves its name NULL (error 1222
--        is swallowed). When the session is already in the database, @category arrives as bigint (or nvarchar NULL).
--        Every execution type counts (aborted and timed-out runs carry the lock waits people look for), as in SSMS.
--        Without the permission the report fails (inside the INSERT … EXEC, after results 1–2) rather than coming back
--        partial. Never call this batch through INSERT … EXEC itself (error 8164: it nests one).
SET LOCK_TIMEOUT 5000;
SELECT
	o.actual_state_desc COLLATE DATABASE_DEFAULT AS state,
	o.readonly_reason,
	o.current_storage_size_mb AS current_storage_mb,
	o.max_storage_size_mb AS max_storage_mb
FROM sys.database_query_store_options AS o;

DECLARE @available bit = IIF(
	CAST(SERVERPROPERTY('EngineEdition') AS int) IN (5, 8)
		OR CAST(SERVERPROPERTY('ProductMajorVersion') AS int) >= 14,
	1, 0
);
DECLARE @capturing bit = 0;
IF @available = 1
	EXEC sys.sp_executesql
		N'SELECT @c = IIF(o.wait_stats_capture_mode = 1, 1, 0) FROM sys.database_query_store_options AS o;',
		N'@c bit OUTPUT',
		@c = @capturing OUTPUT;
SELECT @available AS available, @capturing AS capturing;

DECLARE @since datetimeoffset = DATEADD(hour, -@hours, SYSUTCDATETIME());
DECLARE @first_interval bigint = (
	SELECT MIN(runtime_stats_interval_id) FROM sys.query_store_runtime_stats_interval WHERE end_time >= @since
);
-- Per category and query. The name can be NULL (a category the engine has no name for yet).
DECLARE @waits TABLE (
	query_id bigint NOT NULL,
	wait_category smallint NOT NULL,
	wait_category_desc nvarchar(60) NULL,
	wait_ms float NOT NULL,
	PRIMARY KEY (wait_category, query_id)
);
IF @available = 1 AND @first_interval IS NOT NULL
	INSERT @waits
	EXEC sys.sp_executesql
		N'SELECT p.query_id, w.wait_category, MIN(w.wait_category_desc), SUM(w.total_query_wait_time_ms)
		FROM sys.query_store_wait_stats AS w
		JOIN sys.query_store_runtime_stats_interval AS i ON i.runtime_stats_interval_id = w.runtime_stats_interval_id
		JOIN sys.query_store_plan AS p ON p.plan_id = w.plan_id
		WHERE w.runtime_stats_interval_id >= @first_interval AND i.end_time >= @since
		GROUP BY p.query_id, w.wait_category
		HAVING SUM(w.total_query_wait_time_ms) > 0
		OPTION (RECOMPILE);',
		N'@first_interval bigint, @since datetimeoffset',
		@first_interval = @first_interval,
		@since = @since;

SELECT
	w.wait_category,
	ISNULL(MIN(w.wait_category_desc), CONCAT(N'Category ', w.wait_category)) AS wait_category_desc,
	SUM(w.wait_ms) AS total_ms,
	COUNT(*) AS queries
FROM @waits AS w
GROUP BY w.wait_category
ORDER BY total_ms DESC, w.wait_category;

IF @category IS NOT NULL
BEGIN
	DECLARE @r TABLE (
		query_id bigint PRIMARY KEY,
		object_id int NOT NULL,
		object_name nvarchar(257) NULL,
		wait_ms float NOT NULL,
		executions bigint NULL,
		duration_ms float NULL,
		cpu_ms float NULL,
		reads float NULL,
		last_execution datetimeoffset NULL
	);
	INSERT @r (query_id, object_id, wait_ms)
	SELECT TOP (25) w.query_id, q.object_id, w.wait_ms
	FROM @waits AS w
	JOIN sys.query_store_query AS q ON q.query_id = w.query_id
	WHERE w.wait_category = @category
	ORDER BY w.wait_ms DESC, w.query_id;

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
			JOIN sys.query_store_runtime_stats_interval AS i
				ON i.runtime_stats_interval_id = rs.runtime_stats_interval_id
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
		r.wait_ms AS total,
		ISNULL(r.duration_ms / NULLIF(r.executions, 0), 0) AS avg_duration_ms,
		ISNULL(r.cpu_ms / NULLIF(r.executions, 0), 0) AS avg_cpu_ms,
		ISNULL(r.reads / NULLIF(r.executions, 0), 0) AS avg_reads,
		CONVERT(nvarchar(19), SWITCHOFFSET(r.last_execution, 0), 120) AS last_execution,
		(SELECT TOP (1) p.plan_id FROM sys.query_store_plan AS p WHERE p.query_id = r.query_id AND p.is_forced_plan = 1)
			AS forced_plan_id
	FROM @r AS r
	JOIN sys.query_store_query AS q ON q.query_id = r.query_id
	JOIN sys.query_store_query_text AS t ON t.query_text_id = q.query_text_id
	ORDER BY r.wait_ms DESC, r.query_id;
END;
