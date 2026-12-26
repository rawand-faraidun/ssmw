-- A SQL Server Agent job with one T-SQL step, run every day. Double any ' in the command.
USE [msdb];
GO
DECLARE @jobId uniqueidentifier;
EXEC msdb.dbo.sp_add_job @job_name = N'<job_name, sysname, Nightly work>', @job_id = @jobId OUTPUT;
EXEC msdb.dbo.sp_add_jobstep @job_id = @jobId, @step_name = N'<step_name, sysname, Run>', @subsystem = N'TSQL',
	@database_name = N'<database_name, sysname, SampleDb>', @command = N'<command, nvarchar(max), EXEC dbo.DoWork;>';
EXEC msdb.dbo.sp_add_jobschedule @job_id = @jobId, @name = N'<schedule_name, sysname, Daily>', @freq_type = 4,
	@freq_interval = 1, @active_start_time = <start_time_hhmmss, int, 20000>;
EXEC msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'(local)';
GO
