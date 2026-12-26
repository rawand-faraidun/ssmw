-- name: xevents.ring_buffer
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: server
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022 and later)
-- params: @name sysname
-- result 1: one row: running, target_data (the ring buffer's XML; NULL: stopped or no ring buffer), has_file,
--   has_ring
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
-- Without the right the DMVs fail one by one (and a session would read as missing): one clear message instead.
IF ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER PERFORMANCE STATE'),
	HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER STATE')) = 0
	THROW 50000, N'Extended Events need the VIEW SERVER STATE permission.', 1;
SELECT CAST(IIF(s.address IS NULL, 0, 1) AS bit) AS running, CAST(t.target_data AS nvarchar(max)) AS target_data,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.server_event_session_targets AS t JOIN sys.server_event_sessions AS s
		ON s.event_session_id = t.event_session_id WHERE s.name = @name AND t.name = N'event_file'), 1, 0) AS bit) AS has_file,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.server_event_session_targets AS t JOIN sys.server_event_sessions AS s
		ON s.event_session_id = t.event_session_id WHERE s.name = @name AND t.name = N'ring_buffer'), 1, 0) AS bit) AS has_ring
FROM (SELECT 1 AS one) AS x
LEFT JOIN sys.dm_xe_sessions AS s ON s.name = @name
LEFT JOIN sys.dm_xe_session_targets AS t ON t.event_session_address = s.address AND t.target_name = N'ring_buffer';
