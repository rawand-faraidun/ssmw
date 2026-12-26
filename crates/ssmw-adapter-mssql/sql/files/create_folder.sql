-- name: files.create_folder
-- min_version: 13
-- engines: onprem (Managed Instance backs up to URLs only)
-- permissions: sysadmin (xp_create_subdir); creates the folder and any missing parents as the SQL Server service
--              account. An existing folder is not an error
-- params: @path nvarchar(4000)
SET LOCK_TIMEOUT 5000;
IF ISNULL(IS_SRVROLEMEMBER(N'sysadmin'), 0) = 0
	THROW 50000, N'Creating a folder on the server needs the sysadmin role (xp_create_subdir).', 1;
-- xp_create_subdir reports a failure (access denied, a file of that name) as a message and return code 1, which
-- CATCH doesn't see: the return code decides.
DECLARE @rc int;
EXEC @rc = master.sys.xp_create_subdir @path;
IF @rc <> 0
	THROW 50000, N'SQL Server could not create the folder: check the path and the service account''s rights to it.', 1;
