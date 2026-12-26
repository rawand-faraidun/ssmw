-- name: script.job
-- min_version: 13
-- engines: onprem, azure_mi (SQL Server Agent)
-- scope: server
-- permissions: sysadmin, or db_owner in msdb (the Agent roles can't read msdb's job tables: a clear error for them)
-- params: @name sysname
-- result 1 (one row when the job exists): name, enabled, description, category, owner (NULL: its login is gone),
--         notify_level_eventlog, notify_level_email, notify_level_page, email_operator, page_operator, delete_level,
--         start_step_id, on_local_server (targets this server), multi_server (targets other servers, or a
--         multiserver category or a master server's job: not scripted)
-- result 2: its steps by step_id: step_id, step_name, subsystem, command, cmdexec_success_code, on_success_action,
--         on_success_step_id, on_fail_action, on_fail_step_id, retry_attempts, retry_interval, os_run_priority,
--         database_name, database_user_name, output_file_name, flags, proxy, server
-- result 3: its schedules by name: name, enabled, freq_type, freq_interval, freq_subday_type, freq_subday_interval,
--         freq_relative_interval, freq_recurrence_factor, active_start_date, active_end_date, active_start_time,
--         active_end_time, schedule_uid
-- notes: two jobs can share a name when one came from a master server (MSX): the local one is scripted.
IF HAS_PERMS_BY_NAME(N'msdb.dbo.sysjobsteps', N'OBJECT', N'SELECT') = 0
	OR HAS_PERMS_BY_NAME(N'msdb.dbo.sysschedules', N'OBJECT', N'SELECT') = 0
	THROW 50000, N'Scripting a job needs sysadmin, or db_owner in msdb.', 1;

DECLARE @job_id uniqueidentifier;
SELECT TOP (1) @job_id = job_id FROM msdb.dbo.sysjobs WHERE name = @name ORDER BY originating_server_id;

SELECT j.name, CAST(j.enabled AS bit) AS enabled, j.description, c.name AS category,
	SUSER_SNAME(j.owner_sid) AS owner, CAST(j.notify_level_eventlog AS int) AS notify_level_eventlog,
	CAST(j.notify_level_email AS int) AS notify_level_email, CAST(j.notify_level_page AS int) AS notify_level_page,
	e.name AS email_operator, p.name AS page_operator, CAST(j.delete_level AS int) AS delete_level,
	CAST(j.start_step_id AS int) AS start_step_id,
	CAST(IIF(EXISTS (SELECT 1 FROM msdb.dbo.sysjobservers AS s WHERE s.job_id = j.job_id AND s.server_id = 0), 1, 0)
		AS bit) AS on_local_server,
	CAST(IIF(j.originating_server_id <> 0 OR c.category_type = 2
		OR EXISTS (SELECT 1 FROM msdb.dbo.sysjobservers AS s WHERE s.job_id = j.job_id AND s.server_id <> 0), 1, 0)
		AS bit) AS multi_server
FROM msdb.dbo.sysjobs AS j
LEFT JOIN msdb.dbo.syscategories AS c ON c.category_id = j.category_id
LEFT JOIN msdb.dbo.sysoperators AS e ON e.id = j.notify_email_operator_id
LEFT JOIN msdb.dbo.sysoperators AS p ON p.id = j.notify_page_operator_id
WHERE j.job_id = @job_id;

SELECT CAST(s.step_id AS int) AS step_id, s.step_name, s.subsystem, s.command,
	CAST(s.cmdexec_success_code AS int) AS cmdexec_success_code, CAST(s.on_success_action AS int) AS on_success_action,
	CAST(s.on_success_step_id AS int) AS on_success_step_id, CAST(s.on_fail_action AS int) AS on_fail_action,
	CAST(s.on_fail_step_id AS int) AS on_fail_step_id, CAST(s.retry_attempts AS int) AS retry_attempts,
	CAST(s.retry_interval AS int) AS retry_interval, CAST(s.os_run_priority AS int) AS os_run_priority,
	s.database_name, s.database_user_name, s.output_file_name, CAST(s.flags AS int) AS flags, x.name AS proxy, s.server
FROM msdb.dbo.sysjobsteps AS s
LEFT JOIN msdb.dbo.sysproxies AS x ON x.proxy_id = s.proxy_id
WHERE s.job_id = @job_id
ORDER BY s.step_id;

SELECT c.name, CAST(c.enabled AS bit) AS enabled, CAST(c.freq_type AS int) AS freq_type,
	CAST(c.freq_interval AS int) AS freq_interval, CAST(c.freq_subday_type AS int) AS freq_subday_type,
	CAST(c.freq_subday_interval AS int) AS freq_subday_interval,
	CAST(c.freq_relative_interval AS int) AS freq_relative_interval,
	CAST(c.freq_recurrence_factor AS int) AS freq_recurrence_factor, CAST(c.active_start_date AS int) AS active_start_date,
	CAST(c.active_end_date AS int) AS active_end_date, CAST(c.active_start_time AS int) AS active_start_time,
	CAST(c.active_end_time AS int) AS active_end_time, CONVERT(nchar(36), c.schedule_uid) AS schedule_uid
FROM msdb.dbo.sysjobschedules AS js
JOIN msdb.dbo.sysschedules AS c ON c.schedule_id = js.schedule_id
WHERE js.job_id = @job_id
ORDER BY c.name, c.schedule_id;
