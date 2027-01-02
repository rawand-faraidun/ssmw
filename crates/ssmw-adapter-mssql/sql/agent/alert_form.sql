-- name: agent.alert_form
-- min_version: 13
-- engines: onprem (SQL Server Agent; Managed Instance refuses alerts, 41914)
-- scope: server
-- permissions: sysadmin (msdb's alert procedures take nobody else)
-- params: @name sysname (NULL: a new alert)
-- result 1 (one row when it exists): name, enabled, message_id, severity, database_name, event_description_keyword,
--   performance_condition, wmi (event_id 8: database_name is the WMI namespace, performance_condition its query),
--   job_id (NULL: none), delay_between_responses, include_event_description, notification_message
-- result 2: who it tells: operator, notification_method (1 e-mail, 2 pager, 4 net send, or'ed)
-- result 3: operators: name
-- result 4: jobs it may start (local ones: sp_verify_alert refuses others, 14527): job_id, name
-- result 5: databases: name
-- result 6: performance counters: object_name (without the instance's prefix), counter_name, instance_name
--   (NULL: none)
-- result 7: one row: counter_prefix (`SQLServer:`, `MSSQL$NAME:`), managed_instance, linux
-- result 8: every alert: name
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
IF ISNULL(IS_SRVROLEMEMBER(N'sysadmin'), 0) = 0
	THROW 50000, N'Alerts are changed by sysadmin.', 1;
DECLARE @id int = (SELECT id FROM msdb.dbo.sysalerts WHERE name = @name);

SELECT a.name, CAST(a.enabled AS bit) AS enabled, a.message_id, a.severity, a.database_name, a.event_description_keyword,
	a.performance_condition, CAST(IIF(a.event_id = 8, 1, 0) AS bit) AS wmi,
	CONVERT(nchar(36), NULLIF(a.job_id, CONVERT(uniqueidentifier, 0x00))) AS job_id, a.delay_between_responses,
	CAST(a.include_event_description AS int) AS include_event_description, a.notification_message
FROM msdb.dbo.sysalerts AS a
WHERE a.id = @id;

SELECT o.name AS operator, CAST(n.notification_method AS int) AS notification_method
FROM msdb.dbo.sysnotifications AS n
JOIN msdb.dbo.sysoperators AS o ON o.id = n.operator_id
WHERE n.alert_id = @id
ORDER BY o.name;

SELECT name FROM msdb.dbo.sysoperators ORDER BY name;

SELECT CONVERT(nchar(36), j.job_id) AS job_id, j.name
FROM msdb.dbo.sysjobs AS j
WHERE EXISTS (SELECT 1 FROM msdb.dbo.sysjobservers AS s WHERE s.job_id = j.job_id AND s.server_id = 0)
ORDER BY j.name;

SELECT name FROM sys.databases ORDER BY name;

SELECT DISTINCT object_name, counter_name, NULLIF(instance_name, N'') AS instance_name
FROM msdb.dbo.sysalerts_performance_counters_view
ORDER BY object_name, counter_name, instance_name;

SELECT ISNULL((SELECT TOP (1) LEFT(object_name, CHARINDEX(N':', object_name)) FROM sys.dm_os_performance_counters
		WHERE object_name LIKE N'%:General Statistics%'), N'SQLServer:') AS counter_prefix,
	CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 8, 1, 0) AS bit) AS managed_instance,
	CAST(IIF(@@VERSION LIKE N'%Linux%', 1, 0) AS bit) AS linux;

SELECT name FROM msdb.dbo.sysalerts ORDER BY name;
