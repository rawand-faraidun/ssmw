-- Restore a backup under another name, its files in the server's default folders. First see which backups the file
-- holds (HEADERONLY: pick one by its Position) and their files' logical names (FILELISTONLY).
RESTORE HEADERONLY FROM DISK = N'<backup_file, nvarchar(260), SampleDb.bak>';
RESTORE FILELISTONLY FROM DISK = N'<backup_file, nvarchar(260), SampleDb.bak>' WITH FILE = <backup_set, int, 1>;
GO
DECLARE @mdf nvarchar(260) = CAST(SERVERPROPERTY('InstanceDefaultDataPath') AS nvarchar(260))
		+ N'<new_name, sysname, SampleDb_copy>.mdf',
	@ldf nvarchar(260) = CAST(SERVERPROPERTY('InstanceDefaultLogPath') AS nvarchar(260))
		+ N'<new_name, sysname, SampleDb_copy>_log.ldf';
RESTORE DATABASE [<new_name, sysname, SampleDb_copy>]
	FROM DISK = N'<backup_file, nvarchar(260), SampleDb.bak>'
	WITH FILE = <backup_set, int, 1>,
		MOVE N'<data_file, sysname, SampleDb>' TO @mdf,
		MOVE N'<log_file, sysname, SampleDb_log>' TO @ldf,
		RECOVERY, STATS = 10;
GO
