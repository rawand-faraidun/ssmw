-- name: intellisense.databases
-- min_version: 13
-- engines: onprem, azure_mi; azure_db (only the connection's own database: no three-part names to others there)
-- scope: server (run as is on the session that loaded a database's metadata)
-- permissions: none beyond connecting; with VIEW ANY DATABASE denied sys.databases shows master, tempdb, the
--              login's own databases and the current one (a shorter list, no error — like SSMS)
-- params: none
-- result 1: database_name — online databases the login can open, for `Db.schema.object` completion
-- Auto-close databases aren't probed (HAS_DBACCESS would start each one); the CASE keeps the probe off databases that
-- aren't online. By name on Azure SQL Database: DB_ID() can differ from database_id there.
SET LOCK_TIMEOUT 5000;

SELECT d.name AS database_name
FROM sys.databases AS d
WHERE CASE
		WHEN d.state <> 0 THEN 0
		WHEN CAST(SERVERPROPERTY('EngineEdition') AS int) = 5 THEN IIF(d.name = DB_NAME(), 1, 0)
		WHEN d.is_auto_close_on = 1 THEN 1
		ELSE HAS_DBACCESS(d.name)
	END = 1
ORDER BY d.name;
