-- name: agent.history
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: as agent.jobs (sp_help_jobhistory: own jobs, or every job for SQLAgentReaderRole and up)
-- params: @job_id uniqueidentifier
-- result: newest first (the adapter keeps 500): instance_id, step_id (0 = the job outcome), step_name, sql_message_id,
--         sql_severity, message, run_status (0 failed, 1 succeeded, 2 retry, 3 canceled, 4 in progress), run_date /
--         run_time (int yyyymmdd / hhmmss), run_duration (int hhmmss), retries_attempted
-- notes: sp_help_jobhistory reads sysjobhistory READ UNCOMMITTED, so it doesn't queue behind Agent's history cleanup
--        (sp_jobhistory_row_limiter takes TABLOCKX on every history write).
SET LOCK_TIMEOUT 5000;
EXEC msdb.dbo.sp_help_jobhistory @job_id = @job_id, @mode = N'FULL';
