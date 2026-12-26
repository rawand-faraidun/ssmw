-- name: backup.progress
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+) to see other sessions — without it only
--              this (explorer) session is visible, so the list is empty; ALTER ANY CONNECTION to stop one.
-- params: none
-- result 1: can_view_all, can_stop (bits)
-- result 2: running BACKUP / RESTORE requests: session_id, command, database_name (the restore target comes from
--           the session's exclusive database lock: dm_exec_requests.database_id is the session's own database),
--           permille (tenths of a percent), eta_seconds (NULL when unknown), started (yyyy-mm-dd hh:mm:ss.fff, the
--           stop token with the session id), user_process (system sessions can't be stopped), login_name,
--           host_name, program_name
-- notes: RESTORE VERIFYONLY shows as RESTORE HEADERONLY. percent_complete covers the data copy only: 0 while files
--        are zeroed, 100 during recovery.
SET LOCK_TIMEOUT 5000;
SELECT
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0)
		| IIF(CAST(SERVERPROPERTY('ProductMajorVersion') AS int) >= 16,
			ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE'), 0), 0) AS bit) AS can_view_all,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY CONNECTION'), 0) AS bit) AS can_stop;
SELECT
	r.session_id,
	r.command COLLATE DATABASE_DEFAULT AS command,
	COALESCE(t.target_db, DB_NAME(r.database_id)) AS database_name,
	CAST(ROUND(r.percent_complete * 10, 0) AS int) AS permille,
	IIF(r.estimated_completion_time > 0, r.estimated_completion_time / 1000, NULL) AS eta_seconds,
	CONVERT(char(23), r.start_time, 121) AS started,
	s.is_user_process AS user_process,
	s.login_name COLLATE DATABASE_DEFAULT AS login_name,
	s.host_name COLLATE DATABASE_DEFAULT AS host_name,
	s.program_name COLLATE DATABASE_DEFAULT AS program_name
FROM sys.dm_exec_requests AS r
JOIN sys.dm_exec_sessions AS s ON s.session_id = r.session_id
OUTER APPLY (
	SELECT TOP (1) DB_NAME(l.resource_database_id) AS target_db
	FROM sys.dm_tran_locks AS l
	WHERE r.command IN (N'RESTORE DATABASE', N'RESTORE LOG')
		AND l.request_session_id = r.session_id
		AND l.resource_type = N'DATABASE'
		AND l.request_mode = N'X'
) AS t
WHERE r.command IN (N'BACKUP DATABASE', N'BACKUP LOG', N'RESTORE DATABASE', N'RESTORE LOG', N'RESTORE HEADERONLY')
	AND r.session_id <> @@SPID
ORDER BY r.start_time;
