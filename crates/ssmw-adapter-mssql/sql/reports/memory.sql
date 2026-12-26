-- name: reports.memory
-- min_version: 13
-- engines: onprem, azure_mi, azure_db (Azure SQL DB: what the database's own DMVs show)
-- permissions: VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on 2022+; Azure SQL DB: VIEW DATABASE STATE — on Basic,
--              S0, S1 and elastic pools ##MS_ServerStateReader##). Without it result 1 says visible = 0 and nothing
--              follows.
-- params: @buffers int (1: also count the buffer pool's pages per database)
-- result 1: visible
-- result 2: total_kb, target_kb, stolen_kb, database_cache_kb, page_life_expectancy (s), grants_pending,
--           grants_outstanding (the Memory Manager and Buffer Manager counters; NULL when one is missing)
-- result 3: the 15 memory clerk types holding most memory: clerk, kb
-- result 4 (only with @buffers = 1): database_name, pages, dirty_pages (8 KB pages in the buffer pool now), most first
-- notes: like SSMS's Memory Consumption report. Clerks rank by pages_kb + virtual_memory_committed_kb (awe_allocated_kb
--        overlaps pages_kb with locked pages in memory). Counting buffers reads one row per page in memory
--        (sys.dm_os_buffer_descriptors): minutes on a server with hundreds of GB, so the page asks for it (and the
--        call's deadline and cancel stop it).
SET LOCK_TIMEOUT 5000;
DECLARE @azure_db bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 1, 0);
DECLARE @visible bit = CAST(IIF(@azure_db = 1,
	ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(DB_NAME(), N'DATABASE', N'VIEW DATABASE PERFORMANCE STATE'), 0),
	ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE'), 0)
		| ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER PERFORMANCE STATE'), 0)) AS bit);

DECLARE @counters TABLE (counter nvarchar(128) PRIMARY KEY, value bigint NOT NULL);
DECLARE @clerks TABLE (clerk nvarchar(60) PRIMARY KEY, kb bigint NOT NULL);
DECLARE @pages TABLE (database_id int PRIMARY KEY, pages bigint NOT NULL, dirty_pages bigint NOT NULL);

IF @visible = 1
BEGIN TRY
	-- Each counter once: Buffer Node repeats page life expectancy per NUMA node, Buffer Manager has the server's.
	INSERT @counters (counter, value)
	SELECT RTRIM(c.counter_name), MAX(c.cntr_value)
	FROM sys.dm_os_performance_counters AS c
	WHERE (c.object_name LIKE N'%:Memory Manager%' AND c.counter_name IN (N'Total Server Memory (KB)',
			N'Target Server Memory (KB)', N'Stolen Server Memory (KB)', N'Database Cache Memory (KB)',
			N'Memory Grants Pending', N'Memory Grants Outstanding'))
		OR (c.object_name LIKE N'%:Buffer Manager%' AND c.counter_name = N'Page life expectancy')
	GROUP BY RTRIM(c.counter_name);

	INSERT @clerks (clerk, kb)
	SELECT TOP (15) m.type, SUM(m.pages_kb + m.virtual_memory_committed_kb)
	FROM sys.dm_os_memory_clerks AS m
	GROUP BY m.type
	ORDER BY SUM(m.pages_kb + m.virtual_memory_committed_kb) DESC, m.type;

	IF @buffers = 1
		INSERT @pages (database_id, pages, dirty_pages)
		SELECT b.database_id, COUNT_BIG(*), SUM(CAST(b.is_modified AS bigint))
		FROM sys.dm_os_buffer_descriptors AS b
		GROUP BY b.database_id;
END TRY
BEGIN CATCH
	-- Azure SQL DB's smaller tiers: VIEW DATABASE STATE isn't enough for these DMVs.
	IF ERROR_NUMBER() NOT IN (262, 297, 300)
		THROW;
	SET @visible = 0;
END CATCH;

SELECT @visible AS visible;
IF @visible = 0
	RETURN;

SELECT
	MAX(IIF(counter = N'Total Server Memory (KB)', value, NULL)) AS total_kb,
	MAX(IIF(counter = N'Target Server Memory (KB)', value, NULL)) AS target_kb,
	MAX(IIF(counter = N'Stolen Server Memory (KB)', value, NULL)) AS stolen_kb,
	MAX(IIF(counter = N'Database Cache Memory (KB)', value, NULL)) AS database_cache_kb,
	MAX(IIF(counter = N'Page life expectancy', value, NULL)) AS page_life_expectancy,
	MAX(IIF(counter = N'Memory Grants Pending', value, NULL)) AS grants_pending,
	MAX(IIF(counter = N'Memory Grants Outstanding', value, NULL)) AS grants_outstanding
FROM @counters;

SELECT clerk, kb FROM @clerks ORDER BY kb DESC, clerk;

IF @buffers = 1
	SELECT
		CASE p.database_id
			WHEN 32767 THEN N'Resource'
			ELSE ISNULL(DB_NAME(p.database_id), CONCAT(N'#', p.database_id))
		END AS database_name,
		p.pages,
		p.dirty_pages
	FROM @pages AS p
	ORDER BY p.pages DESC, database_name;
