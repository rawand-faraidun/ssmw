-- name: agent.control
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: owners of the job, SQLAgentOperatorRole (start/stop any local job) or sysadmin
-- params: @job_id uniqueidentifier, @action nvarchar(10) ('start' | 'stop' | 'enable' | 'disable'), @step_name sysname
--         (start at this step; NULL = the first)
-- result: none; errors (job already running, not running, no permission) come from the msdb procedures
-- notes: no LOCK_TIMEOUT: it would apply inside the msdb procedures' own transactions, which handle errors @@ERROR-style.
IF @action = N'start'
	EXEC msdb.dbo.sp_start_job @job_id = @job_id, @step_name = @step_name;
ELSE IF @action = N'stop'
	EXEC msdb.dbo.sp_stop_job @job_id = @job_id;
ELSE IF @action IN (N'enable', N'disable')
BEGIN
	DECLARE @enabled tinyint = IIF(@action = N'enable', 1, 0);
	EXEC msdb.dbo.sp_update_job @job_id = @job_id, @enabled = @enabled;
END
ELSE
	THROW 50000, N'Unknown job action.', 1;
