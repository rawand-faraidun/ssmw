-- name: xevents.event_file
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: server
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022 and later)
-- params: @name sysname, @file nvarchar(260) (NULL: from the start), @offset bigint, @skip int (events of the next
--   buffer already read), @limit int
-- result 1: one row: running, path (the files read; NULL: the session has no event file), has_file, has_ring
-- result 2: at most @skip + @limit + 1 events, oldest first: event_data (XML), file_name, file_offset. When @file is
--   gone (rolled over, or the session writes elsewhere now) an empty set comes first and the read starts again from
--   the oldest file: the events are the last set but one.
-- last result: restarted (bit: the read started again, so events may be missing)
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
-- Without the right the DMVs fail one by one (and a session would read as missing): one clear message instead.
IF ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER PERFORMANCE STATE'),
	HAS_PERMS_BY_NAME(NULL, NULL, 'VIEW SERVER STATE')) = 0
	THROW 50000, N'Extended Events need the VIEW SERVER STATE permission.', 1;
DECLARE @configured nvarchar(260) = (
	SELECT CAST(f.value AS nvarchar(260))
	FROM sys.server_event_sessions AS s
	JOIN sys.server_event_session_targets AS t ON t.event_session_id = s.event_session_id AND t.name = N'event_file'
	JOIN sys.server_event_session_fields AS f ON f.event_session_id = s.event_session_id AND f.object_id = t.target_id
		AND f.name = N'filename'
	WHERE s.name = @name);
DECLARE @log nvarchar(260) = CAST(SERVERPROPERTY('ErrorLogFileName') AS nvarchar(260));
DECLARE @sep nchar(1) = IIF(CHARINDEX(N'/', @log) > 0, N'/', N'\');
-- A name without a folder is in the error log's folder. The files are `name_0_<number>.xel`, on disk and in blob
-- storage alike: only this session's, not those of another whose name starts the same.
DECLARE @path nvarchar(400) = CASE
	WHEN @configured LIKE N'https://%' OR @configured LIKE N'%[\/]%' THEN @configured
	ELSE LEFT(@log, LEN(@log) - CHARINDEX(@sep, REVERSE(@log)) + 1) + @configured END;
IF RIGHT(@path, 4) = N'.xel' SET @path = LEFT(@path, LEN(@path) - 4);
SET @path += N'_0_*.xel';
DECLARE @restarted bit = 0;

SELECT CAST(IIF(EXISTS (SELECT 1 FROM sys.dm_xe_sessions WHERE name = @name), 1, 0) AS bit) AS running, @path AS path,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.server_event_session_targets AS t JOIN sys.server_event_sessions AS s
		ON s.event_session_id = t.event_session_id WHERE s.name = @name AND t.name = N'event_file'), 1, 0) AS bit) AS has_file,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.server_event_session_targets AS t JOIN sys.server_event_sessions AS s
		ON s.event_session_id = t.event_session_id WHERE s.name = @name AND t.name = N'ring_buffer'), 1, 0) AS bit) AS has_ring;

IF @path IS NOT NULL
BEGIN
	BEGIN TRY
		SELECT TOP (@skip + @limit + 1) CAST(event_data AS nvarchar(max)) AS event_data, file_name, file_offset
		FROM sys.fn_xe_file_target_read_file(@path, NULL, @file, @offset);
	END TRY
	BEGIN CATCH
		-- 25717 / 25718: the file the read was in is gone. 25722: the offset isn't in it (what 2017 says then).
		IF ERROR_NUMBER() NOT IN (25717, 25718, 25722) OR @file IS NULL THROW;
		SET @restarted = 1;
		SELECT TOP (@limit + 1) CAST(event_data AS nvarchar(max)) AS event_data, file_name, file_offset
		FROM sys.fn_xe_file_target_read_file(@path, NULL, NULL, NULL);
	END CATCH;
END
ELSE
	SELECT CAST(NULL AS nvarchar(max)) AS event_data, CAST(NULL AS nvarchar(260)) AS file_name,
		CAST(NULL AS bigint) AS file_offset
	WHERE 1 = 0;
SELECT @restarted AS restarted;
