-- name: reports.schema_changes
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL DB has no default trace: result 1 says supported = 0 and nothing follows)
-- permissions: ALTER TRACE (sys.traces and fn_trace_gettable). Without it result 1 says visible = 0.
-- result 1: supported, enabled ('default trace enabled' and the trace running), visible
-- result 2 (when all three): the 1000 newest changes the default trace kept: changed (yyyy-mm-dd hh:mm:ss.mmm, server
--           time), action ('created' | 'dropped' | 'altered'), database_name, object_name (NULL for a database),
--           object_type (sys.objects-style code decoded from the trace's ObjectType: 'U', 'P', 'IX', 'DB', …),
--           login_name, host_name, application_name
-- result 3 (with result 2): current_only: the older files couldn't be read, so only the current one was (SQL Server starts
--           a new one each time it starts)
-- notes: like SSMS's Schema Changes History report, which reads the same trace. The default trace keeps five files of
--        20 MB: on a busy server that is hours, not weeks. Asking for "log.trc" in the trace's folder reads every file
--        still kept (oldest first) even though no file has that name; should a server refuse it, the current file is
--        read instead (and if that fails too, nothing is listed). While SQL Server writes the end of the current file it
--        can't be read (568): tried again for up to 6 seconds, then the current file alone, for as long (an older one may
--        have been cut short by a crash, which gives the same error). tempdb and statistics (created by the optimizer) are left
--        out, and each change is listed once, by its commit row (the trace logs a begin and a commit row: DDL
--        rolled back has only the begin, so it isn't listed — SSMS lists the begin rows). Dynamic SQL: Azure SQL DB
--        doesn't know sys.traces.
SET LOCK_TIMEOUT 5000;
DECLARE @supported bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 0, 1);
DECLARE @visible bit = CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER TRACE'), 0) AS bit);
DECLARE @enabled bit = CAST(ISNULL(
	(SELECT CONVERT(int, value_in_use) FROM sys.configurations WHERE name = N'default trace enabled'), 0) AS bit);
DECLARE @path nvarchar(260);

IF @supported = 1 AND @visible = 1 AND @enabled = 1
BEGIN
	EXEC sys.sp_executesql N'SELECT @path = path FROM sys.traces WHERE is_default = 1;', N'@path nvarchar(260) OUTPUT',
		@path = @path OUTPUT;
	IF @path IS NULL
		SET @enabled = 0;
END;

SELECT @supported AS supported, @enabled AS enabled, @visible AS visible;
IF @supported = 0 OR @visible = 0 OR @enabled = 0
	RETURN;

DROP TABLE IF EXISTS #ssmw_schema_changes;
CREATE TABLE #ssmw_schema_changes (
	changed datetime NOT NULL,
	event_class int NOT NULL,
	database_name nvarchar(256) NULL,
	object_name nvarchar(256) NULL,
	object_type int NULL,
	login_name nvarchar(256) NULL,
	host_name nvarchar(256) NULL,
	application_name nvarchar(256) NULL
);

-- The folder: the path up to its last separator (\ on Windows, / on Linux).
DECLARE @cut int = (SELECT MIN(p) FROM (VALUES (CHARINDEX(N'\', REVERSE(@path))), (CHARINDEX(N'/', REVERSE(@path))))
	AS v (p) WHERE p > 0);
DECLARE @all nvarchar(260) = IIF(@cut IS NULL, @path, LEFT(@path, LEN(@path) - @cut + 1) + N'log.trc');
DECLARE @read nvarchar(max) = N'
INSERT #ssmw_schema_changes (changed, event_class, database_name, object_name, object_type, login_name, host_name,
	application_name)
SELECT TOP (1000) t.StartTime, t.EventClass, t.DatabaseName, t.ObjectName, t.ObjectType, t.LoginName, t.HostName,
	t.ApplicationName
FROM sys.fn_trace_gettable(@file, DEFAULT) AS t
WHERE t.EventClass IN (46, 47, 164) AND t.EventSubClass = 1 AND ISNULL(t.DatabaseID, 0) <> 2
	AND ISNULL(t.ObjectType, 0) <> 21587 AND t.StartTime IS NOT NULL
ORDER BY t.StartTime DESC;';

DECLARE @from nvarchar(260) = @all, @done bit = 0, @tries int = 0;
WHILE @done = 0
BEGIN
	BEGIN TRY
		EXEC sys.sp_executesql @read, N'@file nvarchar(260)', @file = @from;
		SET @done = 1;
	END TRY
	BEGIN CATCH
		TRUNCATE TABLE #ssmw_schema_changes;
		-- 568: the end of the current file is being written, which settles when SQL Server flushes it (seconds).
		IF ERROR_NUMBER() = 568 AND @tries < 12
		BEGIN
			SET @tries += 1;
			WAITFOR DELAY '00:00:00.5';
		END
		-- 19049 / 567: the file can't be opened; 568 for good: an older file was cut short. Then only the current one;
		-- when that can't be opened either, the report shows nothing kept.
		ELSE IF ERROR_NUMBER() IN (19049, 567, 568) AND @from <> @path
			SELECT @from = @path, @tries = 0;
		ELSE IF ERROR_NUMBER() IN (19049, 567)
			SET @done = 1;
		ELSE
			THROW;
	END CATCH;
END;

SELECT
	CONVERT(nvarchar(23), c.changed, 121) AS changed,
	CASE c.event_class WHEN 46 THEN N'created' WHEN 47 THEN N'dropped' ELSE N'altered' END AS action,
	c.database_name,
	c.object_name,
	RTRIM(CONCAT(CHAR(c.object_type % 256), CHAR(c.object_type / 256))) AS object_type,
	c.login_name,
	c.host_name,
	c.application_name
FROM #ssmw_schema_changes AS c
ORDER BY c.changed DESC;

SELECT CAST(IIF(@from = @path AND @all <> @path, 1, 0) AS bit) AS current_only;

DROP TABLE #ssmw_schema_changes;
