-- name: reports.server_dashboard
-- min_version: 13
-- engines: onprem, azure_mi, azure_db (Azure SQL DB: what the database's own DMVs show)
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+; Azure SQL DB: VIEW DATABASE STATE — on Basic,
--              S0, S1 and elastic pools ##MS_ServerStateReader##). Without it result 1 says visible = 0 and nothing
--              follows.
-- result 1: visible
-- result 2: started (yyyy-mm-dd hh:mm:ss, server time), up_minutes, cpus, physical_memory_kb, committed_kb,
--           target_kb, sessions (user sessions), requests (user requests running now), blocked (of them, waiting on
--           another session), databases_online, databases
-- result 3: one row per database: database_name, cpu_ms and logical_reads (the plan cache's statements compiled in
--           it, since cached), read_bytes, written_bytes and io_stall_ms (its files, since the server started).
--           Most CPU first.
-- notes: like SSMS's Server Dashboard (its configuration part is the server's Properties here). CPU and reads per
--        database come from the plan cache: what was evicted or never cached (OPTION (RECOMPILE)) isn't counted, and a
--        statement counts for the database it was compiled in (the session's database for ad hoc batches). One pass
--        over the cache, then one dm_exec_plan_attributes call per plan for the 20000 plans that used most CPU (on a
--        cache of hundreds of thousands of ad hoc plans, the rest add next to nothing). Azure SQL DB: everything is the
--        database itself, so no attribute calls; its cpus and physical_memory_kb are the host's, not the service
--        tier's.
SET LOCK_TIMEOUT 5000;
DECLARE @azure_db bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0);
DECLARE @visible bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE'), 0)) AS bit);

DECLARE @facts TABLE (
	started datetime NULL,
	cpus int NULL,
	physical_memory_kb bigint NULL,
	committed_kb bigint NULL,
	target_kb bigint NULL,
	sessions int NULL,
	requests int NULL,
	blocked int NULL
);
DECLARE @plans TABLE (plan_handle varbinary(64) PRIMARY KEY, cpu_us bigint NOT NULL, reads bigint NOT NULL);
DECLARE @cpu TABLE (database_id int PRIMARY KEY, cpu_us bigint NOT NULL, reads bigint NOT NULL);
DECLARE @io TABLE (database_id int PRIMARY KEY, read_bytes bigint NOT NULL, written_bytes bigint NOT NULL,
	io_stall_ms bigint NOT NULL);

IF @visible = 1
BEGIN TRY
	INSERT @facts (started, cpus, physical_memory_kb, committed_kb, target_kb, sessions, requests, blocked)
	SELECT
		i.sqlserver_start_time, i.cpu_count, i.physical_memory_kb, i.committed_kb, i.committed_target_kb,
		(SELECT COUNT(*) FROM sys.dm_exec_sessions WHERE is_user_process = 1),
		(SELECT COUNT(*) FROM sys.dm_exec_requests AS r
			JOIN sys.dm_exec_sessions AS s ON s.session_id = r.session_id
			WHERE s.is_user_process = 1 AND r.session_id <> @@SPID),
		(SELECT COUNT(*) FROM sys.dm_exec_requests AS r
			JOIN sys.dm_exec_sessions AS s ON s.session_id = r.session_id
			WHERE s.is_user_process = 1 AND r.blocking_session_id > 0 AND r.blocking_session_id <> r.session_id)
	FROM sys.dm_os_sys_info AS i;

	INSERT @plans (plan_handle, cpu_us, reads)
	SELECT TOP (20000) qs.plan_handle, SUM(qs.total_worker_time), SUM(qs.total_logical_reads)
	FROM sys.dm_exec_query_stats AS qs
	GROUP BY qs.plan_handle
	ORDER BY SUM(qs.total_worker_time) DESC;

	IF @azure_db = 1
		INSERT @cpu (database_id, cpu_us, reads)
		SELECT DB_ID(), ISNULL(SUM(p.cpu_us), 0), ISNULL(SUM(p.reads), 0)
		FROM @plans AS p;
	ELSE
		INSERT @cpu (database_id, cpu_us, reads)
		SELECT CONVERT(int, a.value), SUM(p.cpu_us), SUM(p.reads)
		FROM @plans AS p
		CROSS APPLY sys.dm_exec_plan_attributes(p.plan_handle) AS a
		WHERE a.attribute = N'dbid'
		GROUP BY CONVERT(int, a.value);

	INSERT @io (database_id, read_bytes, written_bytes, io_stall_ms)
	SELECT f.database_id, SUM(f.num_of_bytes_read), SUM(f.num_of_bytes_written), SUM(f.io_stall)
	FROM sys.dm_io_virtual_file_stats(NULL, NULL) AS f
	GROUP BY f.database_id;
END TRY
BEGIN CATCH
	-- Azure SQL DB's smaller tiers: VIEW DATABASE STATE isn't enough for these DMVs.
	IF ERROR_NUMBER() NOT IN (262, 297, 300)
		THROW;
	SET @visible = 0;
END CATCH;

SELECT @visible AS visible;
IF @visible = 0
	RETURN;

SELECT
	CONVERT(nvarchar(19), f.started, 120) AS started,
	DATEDIFF(MINUTE, f.started, GETDATE()) AS up_minutes,
	f.cpus,
	f.physical_memory_kb,
	f.committed_kb,
	f.target_kb,
	f.sessions,
	f.requests,
	f.blocked,
	(SELECT COUNT(*) FROM sys.databases WHERE state = 0) AS databases_online,
	(SELECT COUNT(*) FROM sys.databases) AS databases
FROM @facts AS f;

SELECT
	CASE d.id
		WHEN 32767 THEN N'Resource'
		ELSE ISNULL(DB_NAME(d.id), CONCAT(N'#', d.id))
	END AS database_name,
	ISNULL(c.cpu_us, 0) / 1000.0 AS cpu_ms,
	ISNULL(c.reads, 0) AS logical_reads,
	ISNULL(i.read_bytes, 0) AS read_bytes,
	ISNULL(i.written_bytes, 0) AS written_bytes,
	ISNULL(i.io_stall_ms, 0) AS io_stall_ms
FROM @cpu AS c
FULL JOIN @io AS i ON i.database_id = c.database_id
CROSS APPLY (SELECT COALESCE(c.database_id, i.database_id) AS id) AS d
ORDER BY ISNULL(c.cpu_us, 0) DESC, ISNULL(i.read_bytes, 0) + ISNULL(i.written_bytes, 0) DESC, database_name;
