-- name: activity.live_plan
-- min_version: 13 (13.0.4001, SQL Server 2016 SP1: sys.dm_exec_query_statistics_xml)
-- engines: onprem, azure_mi, azure_db
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+; Azure SQL DB: VIEW DATABASE STATE)
-- params: @session_id int
-- result: at most one row, plan_xml: the running request's plan with its run-time counters so far
--         (sys.dm_exec_query_statistics_xml). NULL/no row when the session runs nothing, when profiling is off —
--         lightweight profiling is on by default from SQL Server 2019; before that the query needs SET STATISTICS
--         XML/PROFILE ON or the query_thread_profile event — or on 2016 RTM, which lacks the function.
-- notes: the function is compiled only where it exists (dynamic SQL), so 2016 RTM gets no row instead of error 208.
SET LOCK_TIMEOUT 5000;
IF CAST(SERVERPROPERTY('EngineEdition') AS int) IN (5, 8)
	OR CAST(SERVERPROPERTY('ProductMajorVersion') AS int) > 13
	OR CAST(PARSENAME(CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), 2) AS int) >= 4001
	EXEC sys.sp_executesql
		N'SELECT TOP (1) CAST(q.query_plan AS nvarchar(max)) AS plan_xml
		FROM sys.dm_exec_query_statistics_xml(@session_id) AS q
		WHERE q.query_plan IS NOT NULL;',
		N'@session_id int',
		@session_id = @session_id;
