-- name: server.server_properties
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL Database has a logical server, not these)
-- permissions: SERVERPROPERTY for anyone; CPUs and memory need VIEW SERVER STATE (VIEW SERVER PERFORMANCE STATE on
--              2022+); the registry (SQL Server on Windows) is read with xp_instance_regread, NULL where refused
-- params: none
-- result: one row: name, edition, version, level, update_level, collation, clustered, hadr, full_text,
--         windows_only (the running authentication: Windows only), login_mode (registry: 1 Windows, 2 mixed; NULL
--         unread or not on Windows), audit_level (registry: 0 none, 1 successful, 2 failed, 3 both), linux,
--         host (the operating system), cpus, memory_mb, started (UTC), data_path, log_path, backup_path,
--         sysadmin (may change the registry), managed_instance
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @edition int = CAST(SERVERPROPERTY('EngineEdition') AS int), @linux bit = IIF(@@VERSION LIKE N'%Linux%', 1, 0);
DECLARE @login_mode int, @audit_level int, @data nvarchar(4000), @log nvarchar(4000), @backup nvarchar(4000);
-- The registry: boxed SQL Server on Windows (Linux keeps these in mssql.conf).
IF @edition IN (1, 2, 3, 4) AND @linux = 0
BEGIN TRY
	EXEC master.dbo.xp_instance_regread N'HKEY_LOCAL_MACHINE', N'Software\Microsoft\MSSQLServer\MSSQLServer',
		N'LoginMode', @login_mode OUTPUT, N'no_output';
	EXEC master.dbo.xp_instance_regread N'HKEY_LOCAL_MACHINE', N'Software\Microsoft\MSSQLServer\MSSQLServer',
		N'AuditLevel', @audit_level OUTPUT, N'no_output';
	-- The default folders as the registry has them (SERVERPROPERTY keeps what the service started with).
	EXEC master.dbo.xp_instance_regread N'HKEY_LOCAL_MACHINE', N'Software\Microsoft\MSSQLServer\MSSQLServer',
		N'DefaultData', @data OUTPUT, N'no_output';
	EXEC master.dbo.xp_instance_regread N'HKEY_LOCAL_MACHINE', N'Software\Microsoft\MSSQLServer\MSSQLServer',
		N'DefaultLog', @log OUTPUT, N'no_output';
	EXEC master.dbo.xp_instance_regread N'HKEY_LOCAL_MACHINE', N'Software\Microsoft\MSSQLServer\MSSQLServer',
		N'BackupDirectory', @backup OUTPUT, N'no_output';
END TRY
BEGIN CATCH
	SELECT @login_mode = NULL, @audit_level = NULL;
END CATCH;

DECLARE @cpus int, @memory bigint, @host nvarchar(256), @started varchar(19);
BEGIN TRY
	SELECT @cpus = cpu_count, @memory = physical_memory_kb / 1024,
		-- Counted back from now in UTC (the local start time would be off across a daylight saving change).
		@started = CONVERT(varchar(19),
			DATEADD(SECOND, -CAST((ms_ticks - sqlserver_start_time_ms_ticks) / 1000 AS int), SYSUTCDATETIME()), 120)
	FROM sys.dm_os_sys_info;
END TRY
BEGIN CATCH
	SELECT @cpus = NULL, @memory = NULL, @started = NULL;
END CATCH;
-- sys.dm_os_host_info is 2017+: one scope down, where its absence is caught.
BEGIN TRY
	EXEC sys.sp_executesql N'SELECT @h = CONCAT(host_distribution, N'' '', host_release) FROM sys.dm_os_host_info;',
		N'@h nvarchar(256) OUTPUT', @h = @host OUTPUT;
END TRY
BEGIN CATCH
	SET @host = NULL;
END CATCH;

SELECT CAST(SERVERPROPERTY('ServerName') AS sysname) AS name, CAST(SERVERPROPERTY('Edition') AS nvarchar(128)) AS edition,
	CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)) AS version,
	CAST(SERVERPROPERTY('ProductLevel') AS nvarchar(128)) AS level,
	CAST(SERVERPROPERTY('ProductUpdateLevel') AS nvarchar(128)) AS update_level,
	CAST(SERVERPROPERTY('Collation') AS sysname) AS collation,
	CAST(ISNULL(SERVERPROPERTY('IsClustered'), 0) AS bit) AS [clustered],
	CAST(ISNULL(SERVERPROPERTY('IsHadrEnabled'), 0) AS bit) AS hadr,
	CAST(ISNULL(SERVERPROPERTY('IsFullTextInstalled'), 0) AS bit) AS full_text,
	CAST(ISNULL(SERVERPROPERTY('IsIntegratedSecurityOnly'), 0) AS bit) AS windows_only,
	@login_mode AS login_mode, @audit_level AS audit_level, @linux AS linux, NULLIF(@host, N' ') AS host,
	@cpus AS cpus, @memory AS memory_mb,
	@started AS started,
	ISNULL(@data, CAST(SERVERPROPERTY('InstanceDefaultDataPath') AS nvarchar(4000))) AS data_path,
	ISNULL(@log, CAST(SERVERPROPERTY('InstanceDefaultLogPath') AS nvarchar(4000))) AS log_path,
	ISNULL(@backup, CAST(SERVERPROPERTY('InstanceDefaultBackupPath') AS nvarchar(4000))) AS backup_path,
	CAST(ISNULL(IS_SRVROLEMEMBER(N'sysadmin'), 0) AS bit) AS sysadmin, CAST(IIF(@edition = 8, 1, 0) AS bit) AS managed_instance;
