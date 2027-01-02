-- name: agent.operator_form
-- min_version: 13
-- engines: onprem, azure_mi (SQL Server Agent)
-- scope: server
-- permissions: sysadmin (msdb's operator procedures take nobody else)
-- params: @name sysname (NULL: a new operator)
-- result 1 (one row when it exists): name, enabled, email_address, pager_address, pager_days, the pager's hours
-- result 2: the alerts telling it: name, notification_method (1 e-mail, 2 pager, 3 both)
-- result 3: the jobs telling it: name
-- result 4: every operator: name
-- result 5: one row: managed_instance
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
IF ISNULL(IS_SRVROLEMEMBER(N'sysadmin'), 0) = 0
	THROW 50000, N'Operators are changed by sysadmin.', 1;
DECLARE @id int = (SELECT id FROM msdb.dbo.sysoperators WHERE name = @name);

SELECT o.name, CAST(o.enabled AS bit) AS enabled, o.email_address, o.pager_address, CAST(o.pager_days AS int) AS pager_days,
	o.weekday_pager_start_time, o.weekday_pager_end_time, o.saturday_pager_start_time, o.saturday_pager_end_time,
	o.sunday_pager_start_time, o.sunday_pager_end_time
FROM msdb.dbo.sysoperators AS o
WHERE o.id = @id;

SELECT a.name, CAST(n.notification_method & 3 AS int) AS notification_method
FROM msdb.dbo.sysnotifications AS n
JOIN msdb.dbo.sysalerts AS a ON a.id = n.alert_id
WHERE n.operator_id = @id AND n.notification_method & 3 <> 0
ORDER BY a.name;

SELECT j.name
FROM msdb.dbo.sysjobs AS j
WHERE (j.notify_email_operator_id = @id AND j.notify_level_email <> 0)
	OR (j.notify_page_operator_id = @id AND j.notify_level_page <> 0)
ORDER BY j.name;

SELECT name FROM msdb.dbo.sysoperators ORDER BY name;

SELECT CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 8, 1, 0) AS bit) AS managed_instance;
