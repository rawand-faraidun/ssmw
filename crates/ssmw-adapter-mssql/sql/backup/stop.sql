-- name: backup.stop
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: ALTER ANY CONNECTION (KILL)
-- params: @session_id int, @started nvarchar(30) (from backup.progress)
-- result: one row, outcome: 'stopped', 'gone' (that request isn't running any more, or the session was reused) or
--         'no_permission'
-- notes: KILL only if the same user request (session, start time) is still a BACKUP / RESTORE, never a system
--        session or this one. A stopped RESTORE leaves its database restoring; a stopped BACKUP … WITH INIT
--        leaves its file empty.
SET LOCK_TIMEOUT 5000;
DECLARE @outcome nvarchar(20) = N'gone';
IF ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY CONNECTION'), 0) = 0
	SET @outcome = N'no_permission';
ELSE IF @session_id BETWEEN 1 AND 32767 AND EXISTS (
	SELECT 1
	FROM sys.dm_exec_requests AS r
	JOIN sys.dm_exec_sessions AS s ON s.session_id = r.session_id
	WHERE r.session_id = @session_id
		AND r.session_id <> @@SPID
		AND s.is_user_process = 1
		AND CONVERT(char(23), r.start_time, 121) = @started
		AND r.command IN (N'BACKUP DATABASE', N'BACKUP LOG', N'RESTORE DATABASE', N'RESTORE LOG', N'RESTORE HEADERONLY')
)
BEGIN
	DECLARE @kill nvarchar(30) = N'KILL ' + CAST(@session_id AS nvarchar(10)) + N';';
	EXEC (@kill);
	SET @outcome = N'stopped';
END;
SELECT @outcome AS outcome;
