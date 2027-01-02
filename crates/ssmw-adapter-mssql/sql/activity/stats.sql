-- name: activity.stats
-- min_version: 13
-- engines: onprem, azure_mi, azure_db (Azure SQL DB: the database's own waits, files, queries and resource stats)
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+; Azure SQL DB: VIEW DATABASE STATE — on Basic,
--              S0, S1 and elastic pools the dm_os views also need ##MS_ServerStateReader##). Without it only result 1
--              comes back, with visible = 0. A section the login can't read comes back empty; the others still do.
-- params: @expensive bit (1: also the recent expensive queries — a plan cache scan, so only while that pane is open)
-- result 1: visible, sampled_ms (UTC milliseconds since 1970), cpu_ms (all resource pools' CPU time since start; NULL on
--           Azure SQL DB), schedulers (visible online), cpu_percent (Azure SQL DB only: the latest dm_db_resource_stats
--           sample), batch_requests, compilations (cumulative counters), waiting_tasks (user sessions waiting now)
-- result 2 (resource waits by category, cumulative since start, idle/background waits left out): category,
--           waiting_tasks, wait_ms
-- result 3 (data file I/O, cumulative since start): database_id, file_id, database_name, file_name, type (ROWS / LOG /
--           FILESTREAM), reads, read_bytes, read_stall_ms, writes, write_bytes, write_stall_ms
-- result 4 (recent expensive queries — only with @expensive = 1, else empty): statements of plans that ran in the
--           last 10 minutes grouped by query hash, top 25 by CPU since cached, SSMW's own activity batches left out:
--           query_text (≤ 4000), database_name, executions, cpu_ms, duration_ms, reads, writes, plans,
--           last_execution (yyyy-mm-dd hh:mm:ss, server time)
-- notes: every section reads into a table variable inside TRY/CATCH, so one failing DMV (permissions, lock timeout)
--        leaves its result empty instead of failing the snapshot, and the result sets keep their order. The client
--        turns two snapshots into per-second rates and CPU % (Δcpu_ms / (Δms × schedulers)), like SSMS. Azure-only
--        objects and sys.master_files (missing on Azure SQL DB) run through sp_executesql: naming a missing object
--        fails the whole batch at compile time.
SET LOCK_TIMEOUT 5000;
DECLARE @azure_db bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0);
DECLARE @visible bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE'), 0)) AS bit);
DECLARE @cpu_ms bigint, @schedulers int, @cpu int, @batches bigint, @compilations bigint, @waiting int;
DECLARE @waits TABLE (wait_type nvarchar(60), waiting_tasks bigint, wait_ms bigint);
DECLARE @files TABLE (
	database_id int, file_id int, database_name sysname NULL, file_name sysname NULL, type nvarchar(10), reads bigint,
	read_bytes bigint, read_stall_ms bigint, writes bigint, write_bytes bigint, write_stall_ms bigint
);
DECLARE @queries TABLE (
	query_text nvarchar(4000), database_name sysname NULL, executions bigint, cpu_ms bigint, duration_ms bigint,
	reads bigint, writes bigint, plans bigint, last_execution nvarchar(19), cpu_us bigint
);

IF @visible = 1
BEGIN
	BEGIN TRY
		IF @azure_db = 1
			EXEC sys.sp_executesql
				N'SELECT TOP (1) @cpu = CAST(avg_cpu_percent AS int) FROM sys.dm_db_resource_stats ORDER BY end_time DESC;',
				N'@cpu int OUTPUT', @cpu = @cpu OUTPUT;
		ELSE
		BEGIN
			SELECT @cpu_ms = SUM(p.total_cpu_usage_ms) FROM sys.dm_resource_governor_resource_pools AS p;
			SELECT @schedulers = COUNT(*) FROM sys.dm_os_schedulers AS s WHERE s.status = N'VISIBLE ONLINE';
		END
	END TRY
	BEGIN CATCH
	END CATCH
	BEGIN TRY
		-- One scan of the counters.
		SELECT
			@batches = SUM(IIF(c.counter_name = N'Batch Requests/sec', c.cntr_value, 0)),
			@compilations = SUM(IIF(c.counter_name = N'SQL Compilations/sec', c.cntr_value, 0))
		FROM sys.dm_os_performance_counters AS c
		WHERE c.object_name LIKE N'%SQL Statistics%' AND c.counter_name IN (N'Batch Requests/sec', N'SQL Compilations/sec');
		SELECT @waiting = COUNT(DISTINCT w.session_id)
		FROM sys.dm_os_waiting_tasks AS w
		JOIN sys.dm_exec_sessions AS s ON s.session_id = w.session_id AND s.is_user_process = 1
		WHERE w.wait_type NOT IN (N'WAITFOR', N'BROKER_RECEIVE_WAITFOR', N'CXCONSUMER');
	END TRY
	BEGIN CATCH
	END CATCH
	BEGIN TRY
		IF @azure_db = 1
			INSERT @waits EXEC sys.sp_executesql
				N'SELECT wait_type, waiting_tasks_count, wait_time_ms FROM sys.dm_db_wait_stats WHERE wait_time_ms > 0;';
		ELSE
			INSERT @waits
			SELECT wait_type, waiting_tasks_count, wait_time_ms FROM sys.dm_os_wait_stats WHERE wait_time_ms > 0;
	END TRY
	BEGIN CATCH
	END CATCH
	BEGIN TRY
		IF @azure_db = 1
			INSERT @files EXEC sys.sp_executesql N'
				SELECT v.database_id, v.file_id, DB_NAME(), f.name, CASE f.type WHEN 1 THEN N''LOG'' WHEN 2 THEN N''FILESTREAM''
					ELSE N''ROWS'' END, v.num_of_reads, v.num_of_bytes_read, v.io_stall_read_ms, v.num_of_writes,
					v.num_of_bytes_written, v.io_stall_write_ms
				FROM sys.dm_io_virtual_file_stats(DB_ID(), NULL) AS v
				JOIN sys.database_files AS f ON f.file_id = v.file_id;';
		ELSE
			-- sys.master_files shows rows only with VIEW ANY DEFINITION (or CREATE / ALTER ANY DATABASE): without it the
			-- files still count, under their ids.
			INSERT @files EXEC sys.sp_executesql N'
				SELECT v.database_id, v.file_id, DB_NAME(v.database_id), COALESCE(f.name, CONCAT(N''file '', v.file_id)),
					CASE COALESCE(f.type, IIF(v.file_id = 2, 1, 0)) WHEN 1 THEN N''LOG'' WHEN 2 THEN N''FILESTREAM''
					ELSE N''ROWS'' END, v.num_of_reads, v.num_of_bytes_read, v.io_stall_read_ms, v.num_of_writes,
					v.num_of_bytes_written, v.io_stall_write_ms
				FROM sys.dm_io_virtual_file_stats(NULL, NULL) AS v
				LEFT JOIN sys.master_files AS f ON f.database_id = v.database_id AND f.file_id = v.file_id;';
	END TRY
	BEGIN CATCH
	END CATCH
	IF @expensive = 1
	BEGIN TRY
		WITH s AS (
			SELECT
				qs.sql_handle, qs.plan_handle, qs.statement_start_offset, qs.statement_end_offset,
				SUM(qs.execution_count) OVER (PARTITION BY qs.query_hash) AS executions,
				SUM(qs.total_worker_time) OVER (PARTITION BY qs.query_hash) AS cpu_us,
				SUM(qs.total_elapsed_time) OVER (PARTITION BY qs.query_hash) AS duration_us,
				SUM(qs.total_logical_reads) OVER (PARTITION BY qs.query_hash) AS reads,
				SUM(qs.total_logical_writes) OVER (PARTITION BY qs.query_hash) AS writes,
				COUNT(*) OVER (PARTITION BY qs.query_hash) AS plans,
				MAX(qs.last_execution_time) OVER (PARTITION BY qs.query_hash) AS last_execution,
				ROW_NUMBER() OVER (PARTITION BY qs.query_hash ORDER BY qs.last_execution_time DESC) AS rn
			FROM sys.dm_exec_query_stats AS qs
			-- A zero hash groups unrelated statements (cursor fetches).
			WHERE qs.last_execution_time >= DATEADD(minute, -10, GETDATE()) AND qs.query_hash <> 0x0
		), top_queries AS (
			-- Some extra: SSMW's own activity batches are dropped below.
			SELECT TOP (40) * FROM s WHERE s.rn = 1 ORDER BY s.cpu_us DESC
		)
		INSERT @queries
		SELECT TOP (25)
			LEFT(SUBSTRING(t.text, q.statement_start_offset / 2 + 1,
				(IIF(q.statement_end_offset = -1, DATALENGTH(t.text), q.statement_end_offset) - q.statement_start_offset) / 2
				+ 1), 4000),
			DB_NAME(CONVERT(int, a.value)),
			q.executions, q.cpu_us / 1000, q.duration_us / 1000, q.reads, q.writes, q.plans,
			CONVERT(nvarchar(19), q.last_execution, 120),
			q.cpu_us
		FROM top_queries AS q
		OUTER APPLY sys.dm_exec_sql_text(q.sql_handle) AS t
		OUTER APPLY (SELECT pa.value FROM sys.dm_exec_plan_attributes(q.plan_handle) AS pa WHERE pa.attribute = N'dbid') AS a
		WHERE t.text IS NULL OR t.text NOT LIKE N'-- name: activity.%'
		ORDER BY q.cpu_us DESC;
	END TRY
	BEGIN CATCH
	END CATCH
END

SELECT
	@visible AS visible,
	DATEDIFF_BIG(millisecond, '19700101', SYSUTCDATETIME()) AS sampled_ms,
	@cpu_ms AS cpu_ms,
	@schedulers AS schedulers,
	@cpu AS cpu_percent,
	@batches AS batch_requests,
	@compilations AS compilations,
	@waiting AS waiting_tasks;
IF @visible = 0
	RETURN;

SELECT category, SUM(waiting_tasks) AS waiting_tasks, SUM(wait_ms) AS wait_ms
FROM (
	SELECT w.waiting_tasks, w.wait_ms,
		CASE
			WHEN w.wait_type = N'SOS_SCHEDULER_YIELD' THEN N'CPU'
			WHEN w.wait_type = N'THREADPOOL' THEN N'Worker Thread'
			WHEN w.wait_type = N'RESOURCE_SEMAPHORE_QUERY_COMPILE' THEN N'Compilation'
			WHEN w.wait_type LIKE N'LCK[_]%' THEN N'Lock'
			WHEN w.wait_type LIKE N'PAGEIOLATCH[_]%' THEN N'Buffer I/O'
			WHEN w.wait_type LIKE N'PAGELATCH[_]%' THEN N'Buffer Latch'
			WHEN w.wait_type LIKE N'LATCH[_]%' THEN N'Latch'
			WHEN w.wait_type IN (N'WRITELOG', N'LOGBUFFER', N'LOGMGR_RESERVE_APPEND')
				OR w.wait_type LIKE N'%LOG[_]RATE[_]GOVERNOR' OR w.wait_type LIKE N'HADR[_]SYNC[_]COMMIT%' THEN N'Logging'
			WHEN w.wait_type IN (N'ASYNC_NETWORK_IO', N'NET_WAITFOR_PACKET') THEN N'Network I/O'
			WHEN w.wait_type LIKE N'CX%' OR w.wait_type = N'EXCHANGE' THEN N'Parallelism'
			WHEN w.wait_type IN (N'RESOURCE_SEMAPHORE', N'CMEMTHREAD') OR w.wait_type LIKE N'MEMORY[_]%' THEN N'Memory'
			WHEN w.wait_type IN (N'IO_COMPLETION', N'ASYNC_IO_COMPLETION', N'WRITE_COMPLETION', N'IO_QUEUE_LIMIT')
				THEN N'Other I/O'
			WHEN w.wait_type LIKE N'BACKUP%' THEN N'Backup'
			WHEN w.wait_type LIKE N'PREEMPTIVE[_]%' THEN N'Preemptive'
			ELSE N'Other'
		END AS category
	FROM @waits AS w
	-- Resource-governance waits count even though they look like queues; idle and background waits (sleeps, queues,
	-- timers, availability-group plumbing) say nothing about load. CXCONSUMER is benign and double-counts CXPACKET.
	WHERE w.wait_type LIKE N'HADR[_]SYNC[_]COMMIT%' OR w.wait_type LIKE N'%LOG[_]RATE[_]GOVERNOR'
		OR w.wait_type = N'IO_QUEUE_LIMIT'
		OR (w.wait_type NOT LIKE N'%SLEEP%' AND w.wait_type NOT LIKE N'%QUEUE%' AND w.wait_type NOT LIKE N'%IDLE%'
			AND w.wait_type NOT LIKE N'BROKER[_]%' AND w.wait_type NOT LIKE N'XE[_]%'
			AND w.wait_type NOT LIKE N'SQLTRACE[_]%' AND w.wait_type NOT LIKE N'PREEMPTIVE[_]XE[_]%'
			AND w.wait_type NOT LIKE N'PARALLEL[_]REDO[_]%' AND w.wait_type NOT LIKE N'HADR[_]%'
			AND w.wait_type NOT LIKE N'PWAIT[_]HADR[_]%'
			AND w.wait_type NOT IN (N'WAITFOR', N'DIRTY_PAGE_POLL', N'CHECKPOINT_QUEUE', N'KSOURCE_WAKEUP',
				N'CLR_AUTO_EVENT', N'CLR_MANUAL_EVENT', N'REQUEST_FOR_DEADLOCK_SEARCH', N'SOS_WORK_DISPATCHER',
				N'PWAIT_ALL_COMPONENTS_INITIALIZED', N'PWAIT_EXTENSIBILITY_CLEANUP_TASK', N'SERVER_IDLE_CHECK',
				N'ONDEMAND_TASK_QUEUE', N'CXCONSUMER', N'VDI_CLIENT_OTHER', N'WAIT_XTP_OFFLINE_CKPT_NEW_LOG',
				N'PVS_PREALLOCATE', N'PWAIT_DIRECTLOGCONSUMER_GETNEXT', N'SHUTDOWN', N'STARTUP_DEPENDENCY_MANAGER'))
) AS c
GROUP BY category
HAVING SUM(wait_ms) > 0
ORDER BY wait_ms DESC;

SELECT database_id, file_id, database_name, file_name, type, reads, read_bytes, read_stall_ms, writes, write_bytes,
	write_stall_ms
FROM @files
ORDER BY read_stall_ms + write_stall_ms DESC;

SELECT query_text, database_name, executions, cpu_ms, duration_ms, reads, writes, plans, last_execution
FROM @queries
ORDER BY cpu_us DESC;
