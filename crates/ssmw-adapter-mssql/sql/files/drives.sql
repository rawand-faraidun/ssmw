-- name: files.drives
-- min_version: 13
-- engines: onprem (Windows; Linux has a single root "/")
-- permissions: 2017+: documented as VIEW SERVER STATE, not enforced on 2025; 2016: sysadmin (xp_fixeddrives returns
--              nothing to others: they get no drives)
-- result: fixed_drive_path, free_space_in_bytes
-- notes: sys.dm_os_enumerate_fixed_drives (2017+) runs through sp_executesql (naming it on 2016 fails the batch at
--        compile time); 2016 falls back to xp_fixeddrives (drive letter and free MB).
SET LOCK_TIMEOUT 5000;
IF OBJECT_ID(N'sys.dm_os_enumerate_fixed_drives') IS NOT NULL
	EXEC sys.sp_executesql N'SELECT
	d.fixed_drive_path COLLATE DATABASE_DEFAULT AS fixed_drive_path,
	CAST(d.free_space_in_bytes AS bigint) AS free_space_in_bytes
FROM sys.dm_os_enumerate_fixed_drives AS d
ORDER BY d.fixed_drive_path;';
ELSE
BEGIN
	DECLARE @drives TABLE (drive nchar(1) NOT NULL, free_mb bigint NULL);
	INSERT @drives (drive, free_mb) EXEC master.sys.xp_fixeddrives;
	SELECT
		CAST(d.drive + N':\' AS nvarchar(260)) COLLATE DATABASE_DEFAULT AS fixed_drive_path,
		d.free_mb * 1048576 AS free_space_in_bytes
	FROM @drives AS d
	ORDER BY d.drive;
END;
