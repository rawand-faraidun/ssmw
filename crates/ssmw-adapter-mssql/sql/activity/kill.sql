-- name: activity.kill
-- min_version: 13
-- engines: onprem, azure_mi, azure_db
-- permissions: ALTER ANY CONNECTION (Azure SQL DB: KILL DATABASE CONNECTION)
-- params: @session_id int, @login_time nvarchar(30) (from activity.processes)
-- result: one row, outcome: 'killed', 'rolling_back' (killed before, still undoing its work), 'gone' (the session
--         ended, or its id now belongs to another login) or 'no_permission'
-- notes: KILL only the same user session (id + login time), never this one. Its open transaction rolls back.
SET LOCK_TIMEOUT 5000;
DECLARE @azure_db bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0);
DECLARE @can_kill bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'KILL DATABASE CONNECTION'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY CONNECTION'), 0)) AS bit);
DECLARE @outcome nvarchar(20) = N'gone';
IF @can_kill = 0
	SET @outcome = N'no_permission';
ELSE IF EXISTS (
	SELECT 1 FROM sys.dm_exec_requests AS r JOIN sys.dm_exec_sessions AS s ON s.session_id = r.session_id
	WHERE r.session_id = @session_id AND r.command = N'KILLED/ROLLBACK' AND CONVERT(char(23), s.login_time, 121) = @login_time
)
	SET @outcome = N'rolling_back';
ELSE IF @session_id BETWEEN 1 AND 32767 AND @session_id <> @@SPID AND EXISTS (
	SELECT 1 FROM sys.dm_exec_sessions AS s
	WHERE s.session_id = @session_id AND s.is_user_process = 1 AND CONVERT(char(23), s.login_time, 121) = @login_time
)
BEGIN
	DECLARE @kill nvarchar(30) = N'KILL ' + CAST(@session_id AS nvarchar(10)) + N';';
	BEGIN TRY
		EXEC (@kill);
		SET @outcome = N'killed';
	END TRY
	BEGIN CATCH
		-- The session ended meanwhile (6106), or KILL itself was refused (6102).
		SET @outcome = CASE ERROR_NUMBER() WHEN 6106 THEN N'gone' WHEN 6102 THEN N'no_permission' END;
		IF @outcome IS NULL
			THROW;
	END CATCH;
END;
SELECT @outcome AS outcome;
