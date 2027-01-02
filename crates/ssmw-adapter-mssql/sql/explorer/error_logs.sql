-- name: explorer.error_logs
-- min_version: 11
-- engines: onprem, azure_mi
-- permissions: securityadmin (sp_enumerrorlogs); the folder shows empty without it
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SET NOCOUNT ON;
DECLARE @logs TABLE (archive int, log_date nvarchar(64), log_size bigint);
INSERT INTO @logs EXEC sys.sp_enumerrorlogs;
SELECT
	CASE WHEN archive = 0 THEN CONCAT(N'Current - ', log_date) ELSE CONCAT(N'Archive #', archive, N' - ', log_date) END AS name,
	CAST(NULL AS sysname) AS schema_name, CAST(archive AS bigint) AS object_id,
	CONCAT(log_size / 1024, N' KB') AS detail, CAST(0 AS tinyint) AS state
FROM @logs
ORDER BY archive;
