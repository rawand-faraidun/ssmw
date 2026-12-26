-- name: query.kill
-- min_version: 13
-- engines: onprem, azure_mi (not used on Azure SQL Database, where session ids are per database)
-- permissions: ALTER ANY CONNECTION and VIEW SERVER STATE (processadmin, sysadmin); without them nothing happens
-- params: @spid bigint, @login_time char(23)
-- result: one row (killed bit)
-- Session ids are reused, so only the session that logged in at @login_time is ended. KILL takes no variables: the
-- statement is built from the integer parameter, never from text.
DECLARE @killed bit = 0;
IF @spid BETWEEN 1 AND 32767 AND EXISTS (
	SELECT 1
	FROM sys.dm_exec_sessions
	WHERE session_id = @spid AND CONVERT(char(23), login_time, 121) = @login_time
)
BEGIN
	DECLARE @sql nvarchar(40) = N'KILL ' + CAST(@spid AS nvarchar(11));
	EXEC (@sql);
	SET @killed = 1;
END;
SELECT @killed AS killed;
