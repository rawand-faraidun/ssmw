-- name: files.list
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: 2017+: documented as VIEW SERVER STATE (2022+: VIEW SERVER PERFORMANCE STATE), not enforced on 2025
--              (SSMW's Operate role is the gate); 2016: sysadmin (xp_dirtree returns nothing to others, so the batch
--              says so). Shows only what the SQL Server service account can see
-- params: @path nvarchar(4000)
-- result: folders first, at most 5001 entries: name, is_directory, size_in_bytes, modified
-- notes: sys.dm_os_enumerate_filesystem (2017+) runs through sp_executesql: naming it on 2016 would fail the whole
--        batch at compile time. 2016 falls back to xp_dirtree, which gives names only (size 0, no modified time).
SET LOCK_TIMEOUT 5000;
IF OBJECT_ID(N'sys.dm_os_enumerate_filesystem') IS NOT NULL
	EXEC sys.sp_executesql N'SELECT TOP (5001)
	f.file_or_directory_name COLLATE DATABASE_DEFAULT AS name,
	CAST(f.is_directory AS bit) AS is_directory,
	CAST(f.size_in_bytes AS bigint) AS size_in_bytes,
	CONVERT(nvarchar(30), f.last_write_time, 120) AS modified
FROM sys.dm_os_enumerate_filesystem(@path, N''*'') AS f
WHERE f.level = 0
ORDER BY f.is_directory DESC, f.file_or_directory_name;', N'@path nvarchar(4000)', @path = @path;
ELSE
BEGIN
	IF ISNULL(IS_SRVROLEMEMBER(N'sysadmin'), 0) = 0
		THROW 50000, N'Browsing server folders on SQL Server 2016 needs the sysadmin role (xp_dirtree).', 1;
	DECLARE @entries TABLE (subdirectory nvarchar(512) NULL, depth int NULL, is_file int NULL);
	INSERT @entries (subdirectory, depth, is_file) EXEC master.sys.xp_dirtree @path, 1, 1;
	SELECT TOP (5001)
		e.subdirectory COLLATE DATABASE_DEFAULT AS name,
		CAST(IIF(e.is_file = 1, 0, 1) AS bit) AS is_directory,
		CAST(0 AS bigint) AS size_in_bytes,
		CAST(NULL AS nvarchar(30)) AS modified
	FROM @entries AS e
	WHERE e.depth = 1 AND e.subdirectory IS NOT NULL
	ORDER BY IIF(e.is_file = 1, 0, 1) DESC, e.subdirectory;
END;
