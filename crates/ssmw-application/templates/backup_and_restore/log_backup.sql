-- Only for databases in the FULL or BULK_LOGGED recovery model, after a full backup. A file name alone goes to the
-- server's default backup folder.
BACKUP LOG [<database_name, sysname, SampleDb>]
	TO DISK = N'<backup_file, nvarchar(260), SampleDb.trn>'
	WITH CHECKSUM, STATS = 10;
GO
