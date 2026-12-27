-- name: security.effective_server_permissions
-- min_version: 13
-- engines: onprem, azure_mi
-- scope: server
-- permissions: IMPERSONATE (or CONTROL) on the login; sysadmin has it
-- params: @grantee sysname, @class nvarchar(60) (SERVER / LOGIN / SERVER ROLE / ENDPOINT / AVAILABILITY GROUP),
--   @schema sysname (never set: the same parameters as security.effective_permissions), @name sysname
-- result: the sets of security.effective_permissions; column_name is always NULL
--
-- sys.fn_my_permissions under EXECUTE AS LOGIN, with the same care as security.effective_permissions: the batch ends
-- the impersonation on success and on error, rows go back only after REVERT, and only the system function runs while
-- acting as the login.
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @found bit = IIF(
	EXISTS (SELECT 1 FROM sys.server_principals WHERE name = @grantee AND type IN ('S', 'U', 'E')), 1, 0);
DECLARE @securable nvarchar(600) = IIF(@class = N'SERVER', NULL, QUOTENAME(@name));
DECLARE @seen TABLE (permission_name nvarchar(128) NOT NULL);
DECLARE @acting bit = 0, @reason int = NULL;
IF @found = 1
BEGIN
	BEGIN TRY
		EXECUTE AS LOGIN = @grantee;
		SET @acting = 1;
		INSERT INTO @seen (permission_name)
		SELECT permission_name FROM sys.fn_my_permissions(@securable, @class);
		REVERT;
		SET @acting = 0;
	END TRY
	BEGIN CATCH
		IF @acting = 1 REVERT;
		-- 15406: a login this connection can't act as (no IMPERSONATE); 15404: a Windows account not resolved.
		IF ERROR_NUMBER() NOT IN (15406, 15404) THROW;
		SET @reason = ERROR_NUMBER();
	END CATCH;
END;

SELECT permission_name, CAST(NULL AS sysname) AS column_name FROM @seen ORDER BY permission_name;

SELECT @found AS found, CAST(IIF(@reason IS NULL, 1, 0) AS bit) AS impersonated, @reason AS reason,
	(SELECT COUNT(*) FROM @seen) AS total;
