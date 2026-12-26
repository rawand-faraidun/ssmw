-- name: activity.processes
-- min_version: 13
-- engines: onprem, azure_mi, azure_db (Azure SQL DB: the database's own sessions)
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+; Azure SQL DB: VIEW DATABASE STATE) for every
--              session — without it the list is empty (result 1 says so); ALTER ANY CONNECTION (Azure SQL DB: KILL
--              DATABASE CONNECTION) to kill.
-- params: none
-- result 1: can_view_all, can_kill
-- result 2: user sessions (and system sessions that block), active first, 5000 at most: session_id, login_name,
--           host_name, program_name, database_name, status, command, wait_type, wait_ms, wait_resource, blocked_by
--           (0 when not blocked by a session), blocker_kind (orphaned_dtc / deferred_recovery / latch when blocked by
--           something other than a session), head_blocker, cpu_ms, reads, writes, open_transactions, percent_complete,
--           requests (MARS), login_time (the kill token with the session id), last_batch, statement (running, or for
--           an idle session holding a transaction / blocking, its last batch), statement_is_last; and for a running
--           request (NULL when idle) its counters so far: request_start (yyyy-mm-dd hh:mi:ss.mmm), request_elapsed_ms,
--           request_cpu_ms, request_reads (logical), request_writes, request_rows, request_memory_kb (granted)
-- notes: requests and waiting tasks are read once into table variables (one consistent snapshot, no per-session
--        rescans). Waiting tasks catch parallel queries, whose request shows the coordinator's exchange wait.
SET LOCK_TIMEOUT 5000;
DECLARE @azure_db bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0);
DECLARE @can_view_all bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE'), 0)) AS bit);
DECLARE @can_kill bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'KILL DATABASE CONNECTION'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY CONNECTION'), 0)) AS bit);
SELECT @can_view_all AS can_view_all, @can_kill AS can_kill;

DECLARE @r TABLE (
	session_id smallint PRIMARY KEY, database_id int, status nvarchar(30), command nvarchar(32), wait_type nvarchar(60),
	wait_ms bigint, wait_resource nvarchar(256), blocking_session_id smallint, sql_handle varbinary(64),
	statement_start_offset int, statement_end_offset int, percent_complete real, requests int, start_time datetime,
	total_elapsed_time bigint, cpu_time bigint, logical_reads bigint, writes bigint, row_count bigint,
	granted_query_memory int
);
INSERT @r
SELECT session_id, database_id, status, command, wait_type, wait_time, wait_resource, blocking_session_id, sql_handle,
	statement_start_offset, statement_end_offset, percent_complete, requests, start_time,
	-- Both are int ms and wrap: elapsed after 24.8 days (sp_server_diagnostics, CDC, log readers run that long), CPU
	-- after 596 CPU-hours (a high-DOP rebuild). One wrap of CPU is undone; past that it is unknown.
	IIF(total_elapsed_time < 0, DATEDIFF_BIG(millisecond, start_time, GETDATE()), total_elapsed_time),
	IIF(cpu_time < 0, CAST(cpu_time AS bigint) + 4294967296, cpu_time),
	logical_reads, writes, row_count, granted_query_memory
FROM (
	SELECT r.*, COUNT(*) OVER (PARTITION BY r.session_id) AS requests,
		ROW_NUMBER() OVER (PARTITION BY r.session_id ORDER BY IIF(r.blocking_session_id > 0, 0, 1), r.request_id) AS rn
	FROM sys.dm_exec_requests AS r
	WHERE r.session_id <> @@SPID
) AS x
WHERE rn = 1;

DECLARE @w TABLE (session_id smallint PRIMARY KEY, blocking_session_id smallint, wait_type nvarchar(60),
	wait_ms bigint, resource nvarchar(3072));
IF @can_view_all = 1
	INSERT @w
	SELECT session_id, blocking_session_id, wait_type, wait_duration_ms, resource_description
	FROM (
		SELECT w.*, ROW_NUMBER() OVER (PARTITION BY w.session_id
			ORDER BY IIF(w.blocking_session_id > 0, 0, 1), w.wait_duration_ms DESC) AS rn
		FROM sys.dm_os_waiting_tasks AS w
		WHERE w.session_id IS NOT NULL AND w.blocking_session_id IS NOT NULL AND w.blocking_session_id <> w.session_id
	) AS x
	WHERE rn = 1;

-- Who blocks whom: a positive id that isn't the session itself, from the request or a waiting task.
DECLARE @b TABLE (session_id smallint PRIMARY KEY, blocked_by smallint, blocker_kind nvarchar(30));
INSERT @b
SELECT s.session_id,
	COALESCE(IIF(r.blocking_session_id > 0 AND r.blocking_session_id <> s.session_id, r.blocking_session_id, NULL),
		-- A waiting task only counts for a request of the same snapshot (it may have started just after).
		IIF(w.blocking_session_id > 0 AND r.session_id IS NOT NULL, w.blocking_session_id, NULL), 0),
	CASE COALESCE(NULLIF(r.blocking_session_id, 0), w.blocking_session_id)
		WHEN -2 THEN N'orphaned_dtc' WHEN -3 THEN N'deferred_recovery' WHEN -4 THEN N'latch' WHEN -5 THEN N'latch'
	END
FROM sys.dm_exec_sessions AS s
LEFT JOIN @r AS r ON r.session_id = s.session_id
LEFT JOIN @w AS w ON w.session_id = s.session_id;

SELECT TOP (5000)
	s.session_id,
	s.login_name COLLATE DATABASE_DEFAULT AS login_name,
	s.host_name COLLATE DATABASE_DEFAULT AS host_name,
	s.program_name COLLATE DATABASE_DEFAULT AS program_name,
	DB_NAME(COALESCE(r.database_id, s.database_id)) AS database_name,
	COALESCE(r.status, s.status) COLLATE DATABASE_DEFAULT AS status,
	r.command COLLATE DATABASE_DEFAULT AS command,
	COALESCE(w.wait_type, r.wait_type) COLLATE DATABASE_DEFAULT AS wait_type,
	COALESCE(w.wait_ms, r.wait_ms) AS wait_ms,
	LEFT(COALESCE(NULLIF(r.wait_resource, N''), w.resource), 256) COLLATE DATABASE_DEFAULT AS wait_resource,
	b.blocked_by,
	b.blocker_kind,
	CAST(IIF(b.blocked_by = 0 AND EXISTS (SELECT 1 FROM @b AS x WHERE x.blocked_by = s.session_id), 1, 0) AS bit)
		AS head_blocker,
	CAST(s.cpu_time AS bigint) AS cpu_ms,
	CAST(s.reads AS bigint) AS reads,
	CAST(s.writes AS bigint) AS writes,
	s.open_transaction_count AS open_transactions,
	CAST(NULLIF(r.percent_complete, 0) AS float) AS percent_complete,
	ISNULL(r.requests, 0) AS requests,
	CONVERT(char(23), s.login_time, 121) AS login_time,
	CONVERT(nvarchar(30), s.last_request_start_time, 120) AS last_batch,
	COALESCE(
		SUBSTRING(t.text, r.statement_start_offset / 2 + 1, CASE
			WHEN r.statement_end_offset = -1 THEN 4000
			WHEN (r.statement_end_offset - r.statement_start_offset) / 2 + 1 > 4000 THEN 4000
			ELSE (r.statement_end_offset - r.statement_start_offset) / 2 + 1
		END),
		LEFT(lt.text, 4000)
	) AS statement,
	CAST(IIF(t.text IS NULL AND lt.text IS NOT NULL, 1, 0) AS bit) AS statement_is_last,
	CONVERT(char(23), r.start_time, 121) AS request_start,
	r.total_elapsed_time AS request_elapsed_ms,
	r.cpu_time AS request_cpu_ms,
	r.logical_reads AS request_reads,
	r.writes AS request_writes,
	r.row_count AS request_rows,
	CAST(r.granted_query_memory AS bigint) * 8 AS request_memory_kb
FROM sys.dm_exec_sessions AS s
JOIN @b AS b ON b.session_id = s.session_id
LEFT JOIN @r AS r ON r.session_id = s.session_id
LEFT JOIN @w AS w ON w.session_id = s.session_id
OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) AS t
-- An idle session holding a transaction (the classic head blocker): its last batch, from its main connection.
OUTER APPLY (
	SELECT TOP (1) c.most_recent_sql_handle
	FROM sys.dm_exec_connections AS c
	WHERE @can_view_all = 1 AND r.sql_handle IS NULL AND s.open_transaction_count > 0
		AND c.session_id = s.session_id AND c.parent_connection_id IS NULL
) AS c
OUTER APPLY sys.dm_exec_sql_text(c.most_recent_sql_handle) AS lt
WHERE s.session_id <> @@SPID
	AND (s.is_user_process = 1 OR EXISTS (SELECT 1 FROM @b AS x WHERE x.blocked_by = s.session_id))
ORDER BY IIF(r.session_id IS NULL, 1, 0), s.cpu_time DESC, s.session_id;
