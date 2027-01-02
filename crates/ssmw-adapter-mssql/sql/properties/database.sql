-- name: properties.database
-- min_version: 11
-- engines: onprem, azure_db, azure_mi
-- params: @name sysname
-- result: property, value
SELECT p.property, p.value
FROM sys.databases AS d
CROSS APPLY (VALUES
	(1, N'Name', d.name COLLATE DATABASE_DEFAULT),
	(2, N'Status', d.state_desc COLLATE DATABASE_DEFAULT),
	(3, N'Owner', SUSER_SNAME(d.owner_sid) COLLATE DATABASE_DEFAULT),
	(4, N'Created', CONVERT(nvarchar(30), d.create_date, 120)),
	(5, N'Recovery model', d.recovery_model_desc COLLATE DATABASE_DEFAULT),
	(6, N'Compatibility level', CAST(d.compatibility_level AS nvarchar(10))),
	(7, N'Collation', d.collation_name COLLATE DATABASE_DEFAULT),
	(8, N'Access', d.user_access_desc COLLATE DATABASE_DEFAULT),
	(9, N'Read-only', IIF(d.is_read_only = 1, N'Yes', N'No')),
	(10, N'Size (MB)', (SELECT CAST(CAST(SUM(CAST(f.size AS bigint)) * 8 / 1024.0 AS decimal(18, 2)) AS nvarchar(30)) FROM sys.master_files AS f WHERE f.database_id = d.database_id)),
	(11, N'Query Store', CASE WHEN d.is_query_store_on = 1 THEN N'On' ELSE N'Off' END),
	(12, N'Snapshot isolation', d.snapshot_isolation_state_desc COLLATE DATABASE_DEFAULT),
	(13, N'Read committed snapshot', IIF(d.is_read_committed_snapshot_on = 1, N'On', N'Off'))
) AS p (ord, property, value)
WHERE d.name = @name
ORDER BY p.ord;
