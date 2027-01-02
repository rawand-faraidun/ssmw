-- name: server.info
-- min_version: 11
-- engines: onprem, azure_db, azure_mi
-- permissions: none (SERVERPROPERTY, @@VERSION and SUSER_SNAME are public)
-- result: one row
-- Also gives the (Object Explorer) session a 5 s lock timeout: catalog queries must not wait forever behind
-- someone's uncommitted DDL. Query windows reset it to SSMS's -1 in query/prepare_window.sql.
SET LOCK_TIMEOUT 5000;
SELECT
	CAST(SERVERPROPERTY('ServerName') AS nvarchar(256)) AS server_name,
	CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)) AS product_version,
	CAST(SERVERPROPERTY('Edition') AS nvarchar(256)) AS edition,
	CAST(SERVERPROPERTY('EngineEdition') AS int) AS engine_edition,
	CAST(SERVERPROPERTY('ProductLevel') AS nvarchar(128)) AS product_level,
	CASE WHEN @@VERSION LIKE N'%Linux%' THEN N'Linux' ELSE N'Windows' END AS host_platform,
	SUSER_SNAME() AS login_name;
