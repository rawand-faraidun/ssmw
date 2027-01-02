-- name: agent.jobs
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: msdb SQLAgentUserRole (own jobs), SQLAgentReaderRole / SQLAgentOperatorRole (all jobs) or sysadmin.
--              Only the msdb procedures those roles are granted are used; the msdb tables are sysadmin-only.
-- params: none
-- result 1 (sp_help_job): job_id, name, enabled, description, category, owner, last_run_date / last_run_time
--          (int yyyymmdd / hhmmss, 0 = never), last_run_outcome (0 failed, 1 succeeded, 3 canceled, 5 unknown; from
--          sysjobservers, so it survives history cleanup), next_run_date / next_run_time, current_execution_status
--          (1 executing, 2 waiting for thread, 3 between retries, 4 idle, 5 suspended, 7 performing completion
--          actions; live from Agent), current_execution_step ('2 (name)', '0 (unknown)')
-- result 2: job_id, duration_s of the last run since Agent started (sp_help_jobactivity, current Agent session)
-- notes: sp_help_job reads the live state through xp_sqlagent_enum_jobs, like the SSMS Job Activity Monitor. It nests
--        an INSERT … EXEC, so it can't be captured: it comes back as is and the adapter joins both by job_id.
--        Times are the server's local time.
SET LOCK_TIMEOUT 5000;
EXEC msdb.dbo.sp_help_job;
DECLARE @a TABLE (
	session_id int, job_id uniqueidentifier, job_name sysname, run_requested_date datetime,
	run_requested_source sysname NULL, queued_date datetime, start_execution_date datetime,
	last_executed_step_id int, last_executed_step_date datetime, stop_execution_date datetime,
	next_scheduled_run_date datetime, job_history_id int, message nvarchar(4000), run_status int,
	operator_id_emailed int, operator_id_netsent int, operator_id_paged int
);
INSERT @a EXEC msdb.dbo.sp_help_jobactivity;
SELECT CAST(job_id AS nvarchar(36)) AS job_id, DATEDIFF(second, start_execution_date, stop_execution_date) AS duration_s
FROM @a
WHERE start_execution_date IS NOT NULL AND stop_execution_date IS NOT NULL;
