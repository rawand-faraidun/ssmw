-- name: backup.marks
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: SELECT on msdb.dbo.logmarkhistory (public in msdb by default)
-- params: @database sysname
-- result: the last 500 marked transactions (BEGIN TRANSACTION … WITH MARK) of a database, newest first:
--         mark_name, description, user_name, lsn, mark_time (ISO 8601 with milliseconds, as RESTORE … AFTER reads it)
-- notes: written on the server where the transaction ran, so a backup from elsewhere has no marks here.
--        A dropped database leaves its marks, and a new one of that name starts its log sequence numbers again: the
--        caller matches LSN and time with the backup sets.
--        Deleting backup history removes the marks of the deleted log backups too.
SET LOCK_TIMEOUT 5000;
SELECT TOP (500)
	m.mark_name,
	m.description,
	m.user_name,
	CAST(m.lsn AS nvarchar(30)) AS lsn,
	CONVERT(nvarchar(30), m.mark_time, 126) AS mark_time
FROM msdb.dbo.logmarkhistory AS m
WHERE m.database_name = @database
ORDER BY m.mark_time DESC, m.lsn DESC;
