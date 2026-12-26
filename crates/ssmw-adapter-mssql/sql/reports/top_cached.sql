-- name: reports.top_cached
-- min_version: 13
-- engines: onprem, azure_mi, azure_db (Azure SQL DB: the plan cache of the database the session is in)
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+; Azure SQL DB: VIEW DATABASE STATE — on Basic,
--              S0, S1 and elastic pools ##MS_ServerStateReader##). Without it result 1 says visible = 0 and nothing
--              follows.
-- params: @rank nvarchar(20) ('avg_cpu' | 'total_cpu' | 'avg_io' | 'total_io' | 'avg_duration' | 'total_duration')
-- result 1: visible
-- result 2: the 50 statements in the plan cache that rank highest, grouped by query hash (the same statement with other
--           literals, or compiled more than once, counts once): query_text (≤ 4000, the statement of the entry that ran
--           last), database_name, object_id (NULL for ad hoc), object_name (schema.module; NULL for ad hoc, or when it
--           can't be read), executions, cpu_ms, duration_ms (totals since cached, with fractions), reads, writes
--           (logical), plans (distinct plan handles), cached_since, last_execution (yyyy-mm-dd hh:mm:ss, server time;
--           UTC on Azure SQL DB)
-- notes: like SSMS's Performance - Top Queries by Average / Total CPU Time and IO reports (IO = logical reads +
--        logical writes), but grouped by query hash where SSMS lists statements, so the numbers don't match it line for
--        line. Only what is still cached: a restart, memory pressure or DBCC FREEPROCCACHE empties it, and OPTION
--        (RECOMPILE) statements are never kept. A zero query hash groups unrelated statements (cursor fetches), so
--        those are left out. SSMW's own batches are left out too: they start with "-- name:", after the parameter list
--        when they have parameters. One scan of the cache: the representative statement is picked in the same pass.
--        Names are looked up one row at a time, in online databases the login can open, with a 1 s lock timeout: a
--        module locked by uncommitted DDL, or a database that can't be read, leaves that one name NULL.
SET LOCK_TIMEOUT 5000;
DECLARE @azure_db bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0);
DECLARE @visible bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE'), 0)) AS bit);

DECLARE @q TABLE (
	n int IDENTITY PRIMARY KEY,
	query_text nvarchar(4000) NULL,
	database_id int NULL,
	object_id int NULL,
	object_name nvarchar(257) NULL,
	executions bigint NOT NULL,
	cpu_us bigint NOT NULL,
	duration_us bigint NOT NULL,
	reads bigint NOT NULL,
	writes bigint NOT NULL,
	plans int NOT NULL,
	cached_since datetime NULL,
	last_execution datetime NULL
);

IF @visible = 1
BEGIN TRY
	WITH stmt AS (
		SELECT
			qs.query_hash, qs.sql_handle, qs.plan_handle, qs.statement_start_offset, qs.statement_end_offset,
			qs.execution_count, qs.total_worker_time, qs.total_elapsed_time, qs.total_logical_reads,
			qs.total_logical_writes, qs.creation_time, qs.last_execution_time,
			ROW_NUMBER() OVER (PARTITION BY qs.query_hash
				ORDER BY qs.last_execution_time DESC, qs.plan_handle, qs.statement_start_offset) AS rn
		FROM sys.dm_exec_query_stats AS qs
		WHERE qs.query_hash <> 0x0 AND qs.execution_count > 0
	), per_hash AS (
		SELECT
			query_hash,
			SUM(execution_count) AS executions,
			SUM(total_worker_time) AS cpu_us,
			SUM(total_elapsed_time) AS duration_us,
			SUM(total_logical_reads) AS reads,
			SUM(total_logical_writes) AS writes,
			COUNT(DISTINCT plan_handle) AS plans,
			MIN(creation_time) AS cached_since,
			MAX(last_execution_time) AS last_execution,
			MAX(IIF(rn = 1, sql_handle, NULL)) AS sql_handle,
			MAX(IIF(rn = 1, plan_handle, NULL)) AS plan_handle,
			MAX(IIF(rn = 1, statement_start_offset, NULL)) AS start_offset,
			MAX(IIF(rn = 1, statement_end_offset, NULL)) AS end_offset
		FROM stmt
		GROUP BY query_hash
	), ranked AS (
		-- Spare rows: SSMW's own batches are dropped below.
		SELECT TOP (100)
			h.*,
			CASE @rank
				WHEN N'total_cpu' THEN CAST(h.cpu_us AS float)
				WHEN N'avg_io' THEN (CAST(h.reads AS float) + CAST(h.writes AS float)) / h.executions
				WHEN N'total_io' THEN CAST(h.reads AS float) + CAST(h.writes AS float)
				WHEN N'avg_duration' THEN CAST(h.duration_us AS float) / h.executions
				WHEN N'total_duration' THEN CAST(h.duration_us AS float)
				ELSE CAST(h.cpu_us AS float) / h.executions
			END AS score
		FROM per_hash AS h
		ORDER BY score DESC, h.query_hash
	)
	INSERT @q (query_text, database_id, object_id, executions, cpu_us, duration_us, reads, writes, plans, cached_since,
		last_execution)
	SELECT TOP (50)
		LEFT(SUBSTRING(t.text, r.start_offset / 2 + 1,
			(IIF(r.end_offset = -1, DATALENGTH(t.text), r.end_offset) - r.start_offset) / 2 + 1), 4000),
		IIF(@azure_db = 1, DB_ID(), COALESCE(t.dbid, CONVERT(int, a.value))),
		t.objectid,
		r.executions, r.cpu_us, r.duration_us, r.reads, r.writes, r.plans, r.cached_since, r.last_execution
	FROM ranked AS r
	OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) AS t
	OUTER APPLY (
		SELECT pa.value FROM sys.dm_exec_plan_attributes(r.plan_handle) AS pa WHERE pa.attribute = N'dbid'
	) AS a
	WHERE t.text IS NULL OR NOT (t.text LIKE N'-- name: %'
		OR (t.text LIKE N'(@%' AND CHARINDEX(N')-- name: ', t.text) BETWEEN 1 AND 1000))
	ORDER BY r.score DESC, r.query_hash;
END TRY
BEGIN CATCH
	-- Azure SQL DB's smaller tiers: VIEW DATABASE STATE isn't enough for these DMVs.
	IF ERROR_NUMBER() NOT IN (262, 297, 300)
		THROW;
	SET @visible = 0;
	DELETE @q;
END CATCH;

SELECT @visible AS visible;
IF @visible = 0
	RETURN;

-- Names, best effort: one row at a time, so one locked module or unreadable database costs only its own name. The
-- resource database's modules (system procedures) are named through master.
SET LOCK_TIMEOUT 1000;
DECLARE @n int = 0;
WHILE 1 = 1
BEGIN
	SELECT TOP (1) @n = n FROM @q WHERE n > @n AND object_id IS NOT NULL ORDER BY n;
	IF @@ROWCOUNT = 0
		BREAK;
	BEGIN TRY
		UPDATE q
		SET object_name = CONCAT(OBJECT_SCHEMA_NAME(q.object_id, d.id), N'.', OBJECT_NAME(q.object_id, d.id))
		FROM @q AS q
		CROSS APPLY (SELECT IIF(q.database_id = 32767, 1, q.database_id) AS id) AS d
		JOIN sys.databases AS db ON db.database_id = d.id
		WHERE q.n = @n AND db.state = 0 AND HAS_DBACCESS(db.name) = 1 AND OBJECT_NAME(q.object_id, d.id) IS NOT NULL;
	END TRY
	BEGIN CATCH
	END CATCH;
END;

SELECT
	q.query_text,
	DB_NAME(q.database_id) AS database_name,
	q.object_id,
	q.object_name,
	q.executions,
	q.cpu_us / 1000.0 AS cpu_ms,
	q.duration_us / 1000.0 AS duration_ms,
	q.reads,
	q.writes,
	q.plans,
	CONVERT(nvarchar(19), q.cached_since, 120) AS cached_since,
	CONVERT(nvarchar(19), q.last_execution, 120) AS last_execution
FROM @q AS q
ORDER BY q.n;
