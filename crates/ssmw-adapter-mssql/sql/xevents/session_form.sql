-- name: xevents.session_form
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: server
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022 and later) for what can be added
-- params: @name sysname (NULL: a new session)
-- result 1 (one row when it exists): name, max_memory (KB), event_retention_mode (S single, M multiple, N none lost),
--   max_dispatch_latency (ms, 0 infinite), max_event_size (KB), memory_partition_mode (G none, N per node, C per CPU),
--   track_causality, startup_state, running
-- result 2: its events: event_id, package, name, predicate
-- result 3: their actions: event_id, package, name
-- result 4: its targets: target_id, package, name
-- result 5: the fields set on its events and targets: object_id, name, value, is_text
-- result 6: events that can be added: package, name, description
-- result 7: actions that can be added: package, name, description
-- result 8: every session: name
-- result 9: one row: log_folder (where an event file without a folder goes)
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
-- Without the right the DMVs fail one by one (and a session would read as missing): one clear message instead.
IF ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER PERFORMANCE STATE'),
	HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER STATE')) = 0
	THROW 50000, N'Extended Events need the VIEW SERVER STATE permission.', 1;
DECLARE @id int = (SELECT event_session_id FROM sys.server_event_sessions WHERE name = @name);

SELECT s.name, s.max_memory, s.event_retention_mode, s.max_dispatch_latency, s.max_event_size, s.memory_partition_mode,
	s.track_causality, s.startup_state,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.dm_xe_sessions AS r WHERE r.name = s.name), 1, 0) AS bit) AS running
FROM sys.server_event_sessions AS s
WHERE s.event_session_id = @id;

SELECT e.event_id, e.package, e.name, CAST(e.predicate AS nvarchar(max)) AS predicate
FROM sys.server_event_session_events AS e
WHERE e.event_session_id = @id
ORDER BY e.event_id;

SELECT a.event_id, a.package, a.name
FROM sys.server_event_session_actions AS a
WHERE a.event_session_id = @id
ORDER BY a.event_id, a.package, a.name;

SELECT t.target_id, t.package, t.name
FROM sys.server_event_session_targets AS t
WHERE t.event_session_id = @id
ORDER BY t.target_id;

SELECT f.object_id, f.name, CAST(f.value AS nvarchar(4000)) AS value,
	CAST(IIF(CAST(SQL_VARIANT_PROPERTY(f.value, 'BaseType') AS sysname) LIKE N'%char', 1, 0) AS bit) AS is_text
FROM sys.server_event_session_fields AS f
WHERE f.event_session_id = @id
ORDER BY f.object_id, f.name;

SELECT p.name AS package, o.name, o.description
FROM sys.dm_xe_objects AS o
JOIN sys.dm_xe_packages AS p ON p.guid = o.package_guid
WHERE o.object_type = N'event' AND ISNULL(o.capabilities, 0) & 1 = 0 AND ISNULL(p.capabilities, 0) & 1 = 0
ORDER BY p.name, o.name;

SELECT p.name AS package, o.name, o.description
FROM sys.dm_xe_objects AS o
JOIN sys.dm_xe_packages AS p ON p.guid = o.package_guid
WHERE o.object_type = N'action' AND ISNULL(o.capabilities, 0) & 1 = 0 AND ISNULL(p.capabilities, 0) & 1 = 0
ORDER BY p.name, o.name;

SELECT name FROM sys.server_event_sessions ORDER BY name;

DECLARE @log nvarchar(260) = CAST(SERVERPROPERTY('ErrorLogFileName') AS nvarchar(260));
DECLARE @sep nchar(1) = IIF(CHARINDEX(N'/', @log) > 0, N'/', N'\');
SELECT ISNULL(LEFT(@log, LEN(@log) - CHARINDEX(@sep, REVERSE(@log)) + 1), N'') AS log_folder;
