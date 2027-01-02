-- A file name alone goes to the server's default backup folder. COPY_ONLY keeps the differential base of scheduled
-- backups; INIT replaces the backups already in the file. CHECKSUM verifies pages as they are read. Add COMPRESSION
-- where the edition has it (not Express or Web). Not on Azure SQL Database; Managed Instance backs up only to URL.
BACKUP DATABASE [<database_name, sysname, SampleDb>]
	TO DISK = N'<backup_file, nvarchar(260), SampleDb.bak>'
	WITH COPY_ONLY, INIT, CHECKSUM, STATS = 10;
GO
