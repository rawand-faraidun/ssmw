-- name: server.governor_form
-- min_version: 13
-- engines: onprem, azure_mi (Enterprise and Developer editions, Standard from 2025, Managed Instance)
-- permissions: VIEW ANY DEFINITION (without it the catalog views are empty, and so is result 1); VIEW SERVER STATE for
--              the pending flag (without it: not pending); CONTROL SERVER to change
-- result: 1) one row: enabled, classifier ([schema].[function] in master, NULL: none), pending, can_change
--         2) pools: pool_id, name, min_cpu, max_cpu, cap_cpu, min_memory, max_memory, min_iops, max_iops
--         3) workload groups: group_id, name, pool, importance, max_memory_grant, max_cpu_time_s, grant_timeout_s,
--            max_dop, max_requests
--         4) functions in master that can classify (schema bound, returning sysname): name
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @master int = DB_ID(N'master');
DECLARE @pending bit = 0;
IF HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER STATE') = 1
	SET @pending = (SELECT TOP (1) is_reconfiguration_pending FROM sys.dm_resource_governor_configuration);

SELECT c.is_enabled AS enabled,
	IIF(c.classifier_function_id = 0, NULL,
		QUOTENAME(OBJECT_SCHEMA_NAME(c.classifier_function_id, @master)) + N'.'
		+ QUOTENAME(OBJECT_NAME(c.classifier_function_id, @master))) AS classifier,
	ISNULL(@pending, CAST(0 AS bit)) AS pending,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, 'CONTROL SERVER'), 0) AS bit) AS can_change
FROM sys.resource_governor_configuration AS c;

SELECT p.pool_id, p.name, p.min_cpu_percent AS min_cpu, p.max_cpu_percent AS max_cpu, p.cap_cpu_percent AS cap_cpu,
	p.min_memory_percent AS min_memory, p.max_memory_percent AS max_memory, p.min_iops_per_volume AS min_iops,
	p.max_iops_per_volume AS max_iops
FROM sys.resource_governor_resource_pools AS p
ORDER BY p.pool_id;

SELECT g.group_id, g.name, p.name AS pool, UPPER(CAST(g.importance AS nvarchar(10))) AS importance,
	CAST(g.request_max_memory_grant_percent AS int) AS max_memory_grant, g.request_max_cpu_time_sec AS max_cpu_time_s,
	g.request_memory_grant_timeout_sec AS grant_timeout_s, g.max_dop, g.group_max_requests AS max_requests
FROM sys.resource_governor_workload_groups AS g
JOIN sys.resource_governor_resource_pools AS p ON p.pool_id = g.pool_id
ORDER BY g.group_id;

SELECT QUOTENAME(s.name) + N'.' + QUOTENAME(o.name) AS name
FROM master.sys.objects AS o
JOIN master.sys.schemas AS s ON s.schema_id = o.schema_id
JOIN master.sys.parameters AS r ON r.object_id = o.object_id AND r.parameter_id = 0
JOIN master.sys.sql_modules AS m ON m.object_id = o.object_id
WHERE o.type = 'FN' AND m.is_schema_bound = 1 AND r.user_type_id = TYPE_ID(N'sysname')
ORDER BY name;
