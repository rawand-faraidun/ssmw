-- name: agent.status
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: none needed; without VIEW SERVER STATE (2022: VIEW SERVER PERFORMANCE STATE) only "stopped" and
--              "running" when certain, otherwise unknown
-- params: none
-- result: running bit NULL (1 running, 0 stopped, NULL unknown)
-- notes: Agent keeps sessions named 'SQLAgent - …' open while it runs (the Generic Refresher always), so they tell
--        it without reading the service list (sys.dm_server_services needs more and isn't on Managed Instance,
--        where Agent always runs). 'Agent XPs' (readable by everyone) is 0 after Agent stopped cleanly; after a crash
--        it stays 1, and then only a login that sees every session can tell. Express has no Agent (the UI says so).
SELECT CAST(CASE
	WHEN SERVERPROPERTY('EngineEdition') = 8 THEN 1
	WHEN EXISTS (SELECT 1 FROM sys.dm_exec_sessions WHERE program_name LIKE N'SQLAgent - %') THEN 1
	WHEN (SELECT CONVERT(int, value_in_use) FROM sys.configurations WHERE name = N'Agent XPs') = 0 THEN 0
	WHEN HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE') = 1 THEN 0
	-- 2022 and later; NULL before.
	WHEN HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE') = 1 THEN 0
END AS bit) AS running;
