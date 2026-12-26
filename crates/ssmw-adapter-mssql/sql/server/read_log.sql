-- name: server.read_log
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: securityadmin (2016–2019); 2022+: securityadmin, VIEW SERVER STATE or VIEW ANY ERROR LOG
-- params: @log_type int (1: SQL Server, 2: Agent), @archive int (0 = current), @search nvarchar(255) (NULL: all;
--         otherwise entries whose text contains it, case-insensitive), @since_days int (only entries of the last N days;
--         NULL: the whole file), @cap int
-- result: newest first, at most @cap + 1 rows (one more tells the adapter there were more): log_date, source
--         (ProcessInfo for SQL Server, the error level for Agent), text
-- notes: xp_readerrorlog reads only the time window (a log can be gigabytes); captured with INSERT … EXEC (the driver
--        can't read the extended procedure's own done tokens when it answers the client directly). Its own text
--        search matches nothing once a time window or sort order is given, so the text is filtered here; and its
--        'desc' order drops the file's first entry, so it reads in file order and the newest come first here.
SET LOCK_TIMEOUT 5000;
DECLARE @log TABLE (n int IDENTITY PRIMARY KEY, log_date datetime, source nvarchar(64), text nvarchar(max));
-- Exactly typed locals: the extended procedure trips over the parameters' declared types otherwise.
DECLARE @a int = @archive, @t int = @log_type, @none nvarchar(4000) = NULL,
	@f datetime = IIF(@since_days IS NULL, NULL, DATEADD(day, -CAST(@since_days AS int), GETDATE()));
INSERT @log (log_date, source, text)
EXEC master.sys.xp_readerrorlog @a, @t, @none, @none, @f, NULL, N'asc';
SELECT TOP (@cap + 1) CONVERT(nvarchar(23), log_date, 121) AS log_date, source, text
FROM @log
WHERE @search IS NULL
	OR CHARINDEX(CAST(@search AS nvarchar(255)) COLLATE Latin1_General_100_CI_AS, text COLLATE Latin1_General_100_CI_AS) > 0
ORDER BY log_date DESC, n DESC
OPTION (RECOMPILE);
