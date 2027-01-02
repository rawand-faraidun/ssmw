-- name: agent.job_form
-- min_version: 13
-- engines: onprem, azure_mi (SQL Server Agent)
-- scope: server
-- permissions: sysadmin, or db_owner in msdb (the Agent roles can't read msdb's job tables: a clear error for them)
-- params: @job_id nvarchar (a uniqueidentifier's text), @name sysname (the job by its id, else by its name; both NULL: a new job)
-- result 1 (one row when the job exists): job_id, version_number, running, owned (the reader owns it), then as
--   script.job's first result
-- result 2: its steps, as script.job's
-- result 3: its schedules: schedule_id, job_count (jobs sharing it), schedule_version, then as script.job's
-- result 4: job categories: name
-- result 5: operators: name
-- result 6: proxies: name, subsystem (one row per subsystem it may run)
-- result 7: subsystems Agent has: name
-- result 8: databases: name
-- result 9: logins that can own a job: name
-- result 10: one row: linux, managed_instance, me (the login reading), sysadmin
-- result 11: every job's name: name
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
IF ISNULL(HAS_PERMS_BY_NAME(N'msdb.dbo.sysjobsteps', N'OBJECT', N'SELECT'), 0) = 0
	OR ISNULL(HAS_PERMS_BY_NAME(N'msdb.dbo.sysschedules', N'OBJECT', N'SELECT'), 0) = 0
	THROW 50000, N'Changing jobs here needs sysadmin, or db_owner in msdb.', 1;
-- By name: the local job when one from a master server has the same name.
DECLARE @id uniqueidentifier = TRY_CONVERT(uniqueidentifier, @job_id);
IF @id IS NULL AND @name IS NOT NULL
	SET @id = (SELECT TOP (1) job_id FROM msdb.dbo.sysjobs WHERE name = @name ORDER BY originating_server_id);

SELECT CONVERT(nchar(36), j.job_id) AS job_id, CAST(j.version_number AS int) AS version_number,
	CAST(IIF(EXISTS (SELECT 1 FROM msdb.dbo.sysjobactivity AS a WHERE a.job_id = j.job_id
		AND a.session_id = (SELECT MAX(x.session_id) FROM msdb.dbo.syssessions AS x)
		AND a.start_execution_date IS NOT NULL AND a.stop_execution_date IS NULL), 1, 0) AS bit) AS running,
	CAST(IIF(j.owner_sid = SUSER_SID(), 1, 0) AS bit) AS owned, j.name, CAST(j.enabled AS bit) AS enabled, j.description, c.name AS category,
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
WHERE j.job_id = @id;

SELECT CAST(s.step_id AS int) AS step_id, s.step_name, s.subsystem, s.command,
	CAST(s.cmdexec_success_code AS int) AS cmdexec_success_code, CAST(s.on_success_action AS int) AS on_success_action,
	CAST(s.on_success_step_id AS int) AS on_success_step_id, CAST(s.on_fail_action AS int) AS on_fail_action,
	CAST(s.on_fail_step_id AS int) AS on_fail_step_id, CAST(s.retry_attempts AS int) AS retry_attempts,
	CAST(s.retry_interval AS int) AS retry_interval, CAST(s.os_run_priority AS int) AS os_run_priority,
	s.database_name, s.database_user_name, s.output_file_name, CAST(s.flags AS int) AS flags, x.name AS proxy, s.server
FROM msdb.dbo.sysjobsteps AS s
LEFT JOIN msdb.dbo.sysproxies AS x ON x.proxy_id = s.proxy_id
WHERE s.job_id = @id
ORDER BY s.step_id;

SELECT CAST(c.schedule_id AS int) AS schedule_id,
	(SELECT COUNT(*) FROM msdb.dbo.sysjobschedules AS o WHERE o.schedule_id = c.schedule_id) AS job_count,
	CAST(c.version_number AS int) AS schedule_version,
	c.name, CAST(c.enabled AS bit) AS enabled, CAST(c.freq_type AS int) AS freq_type,
	CAST(c.freq_interval AS int) AS freq_interval, CAST(c.freq_subday_type AS int) AS freq_subday_type,
	CAST(c.freq_subday_interval AS int) AS freq_subday_interval,
	CAST(c.freq_relative_interval AS int) AS freq_relative_interval,
	CAST(c.freq_recurrence_factor AS int) AS freq_recurrence_factor, CAST(c.active_start_date AS int) AS active_start_date,
	CAST(c.active_end_date AS int) AS active_end_date, CAST(c.active_start_time AS int) AS active_start_time,
	CAST(c.active_end_time AS int) AS active_end_time, CONVERT(nchar(36), c.schedule_uid) AS schedule_uid
FROM msdb.dbo.sysjobschedules AS js
JOIN msdb.dbo.sysschedules AS c ON c.schedule_id = js.schedule_id
WHERE js.job_id = @id
ORDER BY c.name, c.schedule_id;

SELECT name FROM msdb.dbo.syscategories WHERE category_class = 1 AND category_type IN (1, 3) ORDER BY name;
SELECT name FROM msdb.dbo.sysoperators ORDER BY name;
SELECT x.name, s.subsystem
FROM msdb.dbo.sysproxies AS x
LEFT JOIN msdb.dbo.sysproxysubsystem AS ps ON ps.proxy_id = x.proxy_id
LEFT JOIN msdb.dbo.syssubsystems AS s ON s.subsystem_id = ps.subsystem_id
ORDER BY x.name, s.subsystem;
SELECT subsystem AS name FROM msdb.dbo.syssubsystems ORDER BY subsystem_id;
SELECT name FROM sys.databases WHERE state_desc = N'ONLINE' ORDER BY name;
SELECT TOP (5000) name FROM sys.server_principals WHERE type IN ('S', 'U', 'G', 'E', 'X') AND name NOT LIKE N'##%'
ORDER BY name;
SELECT CAST(IIF(@@VERSION LIKE N'%Linux%', 1, 0) AS bit) AS linux,
	CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 8, 1, 0) AS bit) AS managed_instance,
	SUSER_SNAME() AS me, CAST(ISNULL(IS_SRVROLEMEMBER(N'sysadmin'), 0) AS bit) AS sysadmin;
SELECT name FROM msdb.dbo.sysjobs ORDER BY name;
