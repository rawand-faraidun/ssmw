-- name: query.prepare_window
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- permissions: none
-- result: one row (spid, login_time); the own row of sys.dm_exec_sessions needs no permission
-- The SET options SSMS applies to a new query window (Tools > Options > Query Execution defaults; @@OPTIONS = 5496,
-- checked in tests/query.rs). One deviation: TEXTSIZE is 2 MB instead of 2 GB, so one huge (n)varchar(max) or
-- varbinary(max) cell can't exhaust SSMW's memory; the grid shows at most 65,535 characters anyway, like SSMS.
SET ROWCOUNT 0;
SET TEXTSIZE 2097152;
SET NOCOUNT OFF;
SET CONCAT_NULL_YIELDS_NULL ON;
SET ARITHABORT ON;
SET LOCK_TIMEOUT -1;
SET DEADLOCK_PRIORITY NORMAL;
SET TRANSACTION ISOLATION LEVEL READ COMMITTED;
SET ANSI_NULLS ON;
SET ANSI_NULL_DFLT_ON ON;
SET ANSI_PADDING ON;
SET ANSI_WARNINGS ON;
SET CURSOR_CLOSE_ON_COMMIT OFF;
SET IMPLICIT_TRANSACTIONS OFF;
SET QUOTED_IDENTIFIER ON;
-- Not sent by SSMS, but server `user options` could turn it on; the options dialog shows OFF.
SET XACT_ABORT OFF;
SELECT
	CAST(@@SPID AS int) AS spid,
	CONVERT(char(23), s.login_time, 121) AS login_time
FROM sys.dm_exec_sessions AS s
WHERE s.session_id = @@SPID;
