-- name: explorer.databases
-- min_version: 11
-- engines: onprem, azure_db, azure_mi
-- permissions: none (sys.databases lists what the login may see; sizes need CREATE or ALTER ANY DATABASE, or VIEW ANY DEFINITION)
-- params: @filter tinyint (0 = user, 1 = system, 2 = snapshots)
-- result: name, schema_name, object_id, detail (the state when not online), size_kb (files; NULL when not online, for snapshots and when the login may not see them), state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SET NOCOUNT ON;
DECLARE @files table (database_id int NOT NULL PRIMARY KEY, size_kb bigint NULL);
-- The list matters, the sizes are extra: whatever goes wrong here leaves them out.
SET LOCK_TIMEOUT 2000;
IF @filter <> 2
BEGIN TRY
	-- Azure SQL Database has no sys.master_files: only the connection's own database says its size there. DB_ID() can
	-- differ from sys.databases.database_id there, so it is found by name.
	IF CAST(SERVERPROPERTY(N'EngineEdition') AS int) = 5
		INSERT @files (database_id, size_kb)
		SELECT d.database_id, (SELECT SUM(CAST(f.size AS bigint)) * 8 FROM sys.database_files AS f)
		FROM sys.databases AS d
		WHERE d.name = DB_NAME();
	ELSE
	BEGIN
		-- DISTINCT: from 2025 a file in Azure storage can come once per matching credential.
		INSERT @files (database_id, size_kb)
		SELECT f.database_id, SUM(CAST(f.size AS bigint)) * 8
		FROM (
			SELECT DISTINCT m.database_id, m.file_id, m.size
			FROM sys.master_files AS m
			WHERE m.size IS NOT NULL AND m.database_id <> 2
		) AS f
		GROUP BY f.database_id;
		-- sys.master_files has the size tempdb starts with, not what it grew to.
		INSERT @files (database_id, size_kb)
		EXEC sys.sp_executesql N'SELECT 2, SUM(CAST(f.size AS bigint)) * 8 FROM tempdb.sys.database_files AS f;';
	END
END TRY
BEGIN CATCH
	SET LOCK_TIMEOUT 5000;
END CATCH;
SET LOCK_TIMEOUT 5000;
SELECT d.name, CAST(NULL AS sysname) AS schema_name, CAST(d.database_id AS bigint) AS object_id,
	CASE WHEN d.state_desc <> N'ONLINE' THEN LOWER(d.state_desc) END AS detail,
	-- A snapshot's files are sparse: their size says nothing.
	CASE WHEN d.state_desc = N'ONLINE' AND d.source_database_id IS NULL THEN NULLIF(f.size_kb, 0) END AS size_kb,
	CAST(CASE
		WHEN d.state_desc = N'RESTORING' THEN 3
		WHEN d.state_desc <> N'ONLINE' THEN 2
		WHEN d.is_read_only = 1 THEN 4
		WHEN d.user_access_desc = N'SINGLE_USER' THEN 5
		ELSE 0 END AS tinyint) AS state
FROM sys.databases AS d
LEFT JOIN @files AS f ON f.database_id = d.database_id
WHERE (@filter = 0 AND d.database_id > 4 AND d.source_database_id IS NULL)
	OR (@filter = 1 AND d.database_id <= 4)
	OR (@filter = 2 AND d.source_database_id IS NOT NULL)
ORDER BY d.name;
