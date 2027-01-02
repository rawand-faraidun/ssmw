-- name: explorer.availability_groups
-- min_version: 11
-- engines: onprem
-- permissions: groups are server securables (a login without rights on them sees none); the role and health need
--              VIEW SERVER STATE (without it the detail is empty)
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SET LOCK_TIMEOUT 5000;
IF ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0) = 1
	SELECT g.name, CAST(NULL AS sysname) AS schema_name, CAST(NULL AS bigint) AS object_id,
		STUFF(CONCAT(N', ' + LOWER(r.role_desc), N', ' + LOWER(st.synchronization_health_desc)), 1, 2, N'') AS detail, CAST(0 AS tinyint) AS state
	FROM sys.availability_groups AS g
	LEFT JOIN sys.dm_hadr_availability_replica_states AS r ON r.group_id = g.group_id AND r.is_local = 1
	LEFT JOIN sys.dm_hadr_availability_group_states AS st ON st.group_id = g.group_id
	ORDER BY g.name;
ELSE
	SELECT g.name, CAST(NULL AS sysname) AS schema_name, CAST(NULL AS bigint) AS object_id,
		CAST(NULL AS nvarchar(1)) AS detail, CAST(0 AS tinyint) AS state
	FROM sys.availability_groups AS g
	ORDER BY g.name;
