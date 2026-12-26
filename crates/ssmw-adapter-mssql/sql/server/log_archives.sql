-- name: server.log_archives
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: securityadmin (2016–2019); 2022+: securityadmin, VIEW SERVER STATE or VIEW ANY ERROR LOG
-- params: @log_type int (1: SQL Server error log, 2: SQL Server Agent log)
-- result: archive (0 = the current log), log_date (as the server writes it: mm/dd/yyyy  hh:mi), size_bytes
SET LOCK_TIMEOUT 5000;
DECLARE @logs TABLE (archive int, log_date nvarchar(64), size_bytes bigint);
-- The sp_ wrapper, not the xp_ directly: the driver can't read the extended procedure's done tokens.
INSERT @logs EXEC sys.sp_enumerrorlogs @log_type;
SELECT archive, log_date, size_bytes FROM @logs ORDER BY archive;
