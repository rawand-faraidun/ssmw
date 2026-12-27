-- name: security.effective_permissions
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database
-- permissions: IMPERSONATE (or CONTROL) on the user; db_owner and sysadmin have it
-- params: @grantee sysname, @class nvarchar(60) as sys.fn_builtin_permissions names it (DATABASE, SCHEMA, OBJECT, …),
--   @schema sysname (an object's, a type's), @name sysname (NULL for the database)
-- result: 1) permission_name, column_name (NULL: the securable itself), the securable's first, columns in table
--   order; 2) found, impersonated, reason (15517 / 15404 when not), total (rows before any cut)
--
-- sys.fn_my_permissions under EXECUTE AS USER. Tested on SQL Server 2022: an EXECUTE AS in a batch run through
-- sp_executesql still holds after that batch ends, so this batch ends it on success and on error, and rows go back
-- only after REVERT: a pooled session never stays as the user (a cancelled call marks its session broken; the use
-- case also closes the session on any error). Only the system function runs while acting as the user: never call
-- a user-defined object inside that block, or a reader could run code as any user. The impersonation is the
-- database's only: permissions from the login's server roles and grants don't show.
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @found bit = IIF(
	EXISTS (
		SELECT 1 FROM sys.database_principals WHERE name = @grantee AND type IN ('S', 'U', 'E') AND sid IS NOT NULL
	), 1, 0);
DECLARE @securable nvarchar(600) = CASE @class
	WHEN N'DATABASE' THEN NULL
	ELSE ISNULL(QUOTENAME(@schema) + N'.', N'') + QUOTENAME(@name) END;
DECLARE @seen TABLE (permission_name nvarchar(128) NOT NULL, subentity_name sysname NULL);
DECLARE @acting bit = 0, @reason int = NULL;
IF @found = 1
BEGIN
	BEGIN TRY
		EXECUTE AS USER = @grantee;
		SET @acting = 1;
		INSERT INTO @seen (permission_name, subentity_name)
		SELECT permission_name, subentity_name FROM sys.fn_my_permissions(@securable, @class);
		REVERT;
		SET @acting = 0;
	END TRY
	BEGIN CATCH
		IF @acting = 1 REVERT;
		-- 15517: a principal this connection can't act as (no IMPERSONATE); 15404: a Windows account not resolved.
		IF ERROR_NUMBER() NOT IN (15517, 15404) THROW;
		SET @reason = ERROR_NUMBER();
	END CATCH;
END;

SELECT s.permission_name, NULLIF(s.subentity_name, N'') AS column_name
FROM @seen AS s
LEFT JOIN sys.columns AS c
	ON @class = N'OBJECT' AND c.object_id = OBJECT_ID(@securable) AND c.name = s.subentity_name
ORDER BY IIF(ISNULL(s.subentity_name, N'') = N'', 0, 1), c.column_id, s.subentity_name, s.permission_name;

SELECT @found AS found, CAST(IIF(@reason IS NULL, 1, 0) AS bit) AS impersonated, @reason AS reason,
	(SELECT COUNT(*) FROM @seen) AS total;
