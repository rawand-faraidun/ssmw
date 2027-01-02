-- SSMW test fixtures: server-level objects (logins, server role, agent job). Idempotent.
SET NOCOUNT ON;
USE master;
GO
-- Low-privilege login used by permission tests.
IF SUSER_ID(N'ssmw_reader') IS NULL
	CREATE LOGIN [ssmw_reader] WITH PASSWORD = N'Ssmw-Reader-Passw0rd!', CHECK_POLICY = OFF,
		DEFAULT_DATABASE = [SsmwFixtures];
GO
USE [SsmwFixtures];
GO
IF USER_ID(N'ssmw_reader') IS NULL
	CREATE USER [ssmw_reader] FOR LOGIN [ssmw_reader];
ALTER ROLE [sales_reader] ADD MEMBER [ssmw_reader];
GO
USE master;
GO
IF NOT EXISTS (SELECT 1 FROM sys.server_principals WHERE name = N'ssmw_operators' AND type = 'R')
	CREATE SERVER ROLE [ssmw_operators];
GRANT VIEW SERVER STATE TO [ssmw_operators];
GO
-- SQL Server Agent job (the dev containers set MSSQL_AGENT_ENABLED=true).
IF OBJECT_ID(N'msdb.dbo.sp_add_job') IS NOT NULL
BEGIN
	IF EXISTS (SELECT 1 FROM msdb.dbo.sysjobs WHERE name = N'SSMW fixture job')
		EXEC msdb.dbo.sp_delete_job @job_name = N'SSMW fixture job';
	EXEC msdb.dbo.sp_add_job @job_name = N'SSMW fixture job', @enabled = 0,
		@description = N'Created by SSMW test fixtures.';
	EXEC msdb.dbo.sp_add_jobstep @job_name = N'SSMW fixture job', @step_name = N'Count orders', @subsystem = N'TSQL',
		@database_name = N'SsmwFixtures', @command = N'SELECT COUNT(*) FROM sales.[Order];';
	EXEC msdb.dbo.sp_add_jobschedule @job_name = N'SSMW fixture job', @name = N'Nightly', @freq_type = 4,
		@freq_interval = 1, @active_start_time = 20000;
	EXEC msdb.dbo.sp_add_jobserver @job_name = N'SSMW fixture job';
END
GO
