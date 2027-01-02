-- name: activity.locks
-- min_version: 13
-- engines: onprem, azure_mi, azure_db (Azure SQL DB: the database's own locks, names from it only)
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+; Azure SQL DB: VIEW DATABASE STATE) — without
--              it, or when reading the locks is refused anyway (small Azure SQL DB tiers), nothing is listed and
--              result 1 says so. Table and index names need access to their database and follow metadata visibility;
--              a database that can't be read keeps its locks without names.
-- params: none
-- result 1: visible
-- result 2: at most 2001 rows (one more tells the adapter there were more): waiting locks first, then the locks of the
--           sessions holding them up, then the rest (shared database locks last): session_id, database_name,
--           resource_type (with its subtype: METADATA.STATS, DATABASE.BULKOP_BACKUP_LOG, …), schema_name, object_name,
--           index_name, mode, status (GRANT, WAIT, CONVERT, LOW_PRIORITY_WAIT, LOW_PRIORITY_CONVERT, ABORT_BLOCKERS),
--           lock_count, resource (the resource description, for a single lock, an application lock or a metadata
--           lock), blocked_by (for a lock waited for: the session holding it up)
-- notes: locks are counted per session, database, resource type, object (or heap / index), mode and status, so a
--        statement holding 100 000 key locks is one row; a table lock taken on every lock partition (16+ schedulers)
--        counts once. Application and metadata locks keep their resource apart (their entity id is 0).
--        Names are read inside each database, at READ UNCOMMITTED and waiting at most 1 s for a lock: a lock monitor
--        must not wait on the locks it shows (DDL holds Sch-M exactly when one looks), and OBJECT_NAME() would wait
--        regardless of isolation level, so it isn't used. Both settings end with the sp_executesql call.
--        sys.databases isn't read (it waits behind CREATE / RESTORE / ALTER DATABASE). The temp table is dropped at
--        the end so a pooled session doesn't keep it.
SET LOCK_TIMEOUT 5000;
DECLARE @azure_db bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0);
DECLARE @visible bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE'), 0)) AS bit);

DROP TABLE IF EXISTS #ssmw_locks;
CREATE TABLE #ssmw_locks (
	session_id int NOT NULL, database_id int NOT NULL, resource_type nvarchar(60) NOT NULL,
	resource_subtype nvarchar(60) NOT NULL, entity_id bigint NULL, mode nvarchar(60) NOT NULL,
	status nvarchar(60) NOT NULL, lock_count bigint NOT NULL, resource nvarchar(256) NULL, blocked_by int NULL,
	object_id int NULL, schema_name sysname NULL, object_name sysname NULL, index_name sysname NULL
);
IF @visible = 1
BEGIN
BEGIN TRY
	INSERT #ssmw_locks (session_id, database_id, resource_type, resource_subtype, entity_id, mode, status, lock_count,
		resource, blocked_by, object_id)
	SELECT l.request_session_id, l.resource_database_id, l.resource_type, l.resource_subtype,
		l.resource_associated_entity_id, l.request_mode, l.request_status,
		IIF(l.resource_type = N'OBJECT', 1, COUNT_BIG(*)),
		IIF(COUNT_BIG(*) = 1 OR l.resource_type IN (N'APPLICATION', N'METADATA'),
			LEFT(MIN(l.resource_description), 256), NULL),
		MAX(w.blocking_session_id),
		CAST(IIF(l.resource_type = N'OBJECT', l.resource_associated_entity_id, NULL) AS int)
	FROM sys.dm_tran_locks AS l
	-- One waiting lock can wait for several holders (several waiting-task rows): one each, or the count would grow.
	LEFT JOIN (
		SELECT resource_address, MIN(blocking_session_id) AS blocking_session_id
		FROM sys.dm_os_waiting_tasks
		WHERE blocking_session_id IS NOT NULL AND blocking_session_id <> session_id
		GROUP BY resource_address
	) AS w ON l.request_status <> N'GRANT' AND w.resource_address = l.lock_owner_address
	WHERE l.request_session_id <> @@SPID
	GROUP BY l.request_session_id, l.resource_database_id, l.resource_type, l.resource_subtype,
		l.resource_associated_entity_id, l.request_mode, l.request_status,
		IIF(l.resource_type IN (N'APPLICATION', N'METADATA'), l.resource_description, NULL);
END TRY
BEGIN CATCH
	SET @visible = 0;
END CATCH;
END;
SELECT @visible AS visible;

-- Name the objects, heaps and indexes in their own database.
DECLARE @name nvarchar(max) = N'SET LOCK_TIMEOUT 1000;
SET TRANSACTION ISOLATION LEVEL READ UNCOMMITTED;
UPDATE l SET object_id = p.object_id, index_name = i.name
FROM #ssmw_locks AS l
JOIN #db#.sys.partitions AS p ON p.hobt_id = l.entity_id
LEFT JOIN #db#.sys.indexes AS i ON i.object_id = p.object_id AND i.index_id = p.index_id AND i.index_id > 0
WHERE l.database_id = @database_id AND l.resource_type IN (N''KEY'', N''PAGE'', N''RID'', N''HOBT'');
UPDATE l SET object_id = p.object_id, index_name = i.name
FROM #ssmw_locks AS l
JOIN #db#.sys.allocation_units AS a ON a.allocation_unit_id = l.entity_id
JOIN #db#.sys.partitions AS p ON p.partition_id = a.container_id
LEFT JOIN #db#.sys.indexes AS i ON i.object_id = p.object_id AND i.index_id = p.index_id AND i.index_id > 0
WHERE l.database_id = @database_id AND l.resource_type = N''ALLOCATION_UNIT'';
UPDATE l SET schema_name = s.name, object_name = o.name
FROM #ssmw_locks AS l
JOIN #db#.sys.objects AS o ON o.object_id = l.object_id
JOIN #db#.sys.schemas AS s ON s.schema_id = o.schema_id
WHERE l.database_id = @database_id;';
DECLARE @database_id int = 0, @sql nvarchar(max);
WHILE 1 = 1
BEGIN
	SET @database_id = (
		SELECT MIN(l.database_id) FROM #ssmw_locks AS l
		WHERE l.database_id > @database_id
			AND l.resource_type IN (N'OBJECT', N'KEY', N'PAGE', N'RID', N'HOBT', N'ALLOCATION_UNIT')
	);
	IF @database_id IS NULL
		BREAK;
	IF DATABASEPROPERTYEX(DB_NAME(@database_id), N'Status') = N'ONLINE' AND HAS_DBACCESS(DB_NAME(@database_id)) = 1
		AND (@azure_db = 0 OR @database_id = DB_ID())
	BEGIN
		SET @sql = REPLACE(@name, N'#db#.', IIF(@azure_db = 1, N'', QUOTENAME(DB_NAME(@database_id)) + N'.'));
		BEGIN TRY
			EXEC sys.sp_executesql @sql, N'@database_id int', @database_id;
		END TRY
		BEGIN CATCH
		END CATCH;
	END;
END;

SELECT TOP (2001)
	l.session_id,
	DB_NAME(l.database_id) AS database_name,
	CONCAT(l.resource_type, IIF(l.resource_subtype = N'', N'', N'.' + l.resource_subtype)) AS resource_type,
	l.schema_name,
	l.object_name,
	l.index_name,
	l.mode,
	l.status,
	l.lock_count,
	l.resource,
	l.blocked_by
FROM #ssmw_locks AS l
ORDER BY
	IIF(l.status <> N'GRANT', 0, IIF(EXISTS (SELECT 1 FROM #ssmw_locks AS b WHERE b.blocked_by = l.session_id), 1, 2)),
	IIF(l.resource_type = N'DATABASE', 1, 0), l.session_id, l.database_id, l.object_id, l.resource_type, l.mode;

DROP TABLE #ssmw_locks;
