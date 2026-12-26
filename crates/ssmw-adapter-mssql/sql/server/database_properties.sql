-- name: server.database_properties
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: server (from master; on Azure SQL Database in the database itself, where sys.databases shows it and master)
-- permissions: sys.databases rows show for databases this login may see (VIEW ANY DATABASE, owner, or a user in it);
--              file sizes from sys.master_files (VIEW ANY DEFINITION) or sys.database_files in the database;
--              backups from msdb (not on Azure SQL Database); sessions need VIEW SERVER STATE
-- params: @name sysname
-- result: 1) the database, one row (no row: no such database, or not visible): name, database_id, state, user_access,
--            read_only, recovery, compatibility, containment, owner, collation, created, the options (flags as bits,
--            the rest as SQL Server's keywords), target_recovery_seconds, delayed_durability, replica (in an
--            availability group), mirrored, published, snapshot_of (a snapshot: its source), has_snapshots, system,
--            cdc (change data capture on)
--         2) files: file_id (1: primary), name, type (ROWS / LOG / FILESTREAM / FULLTEXT), filegroup (NULL when not
--            online), path, size_mb, max_size_mb (NULL: unlimited), growth, growth_percent, state
--         3) one row: size_mb, used_mb (NULL: not read, the database isn't online here), last_full, last_diff,
--            last_log (msdb; NULL: none or unreadable; Managed Instance's own backups aren't there), sessions (NULL:
--            needs VIEW SERVER STATE, or VIEW DATABASE STATE on Azure SQL Database), engine_edition; change tracking
--            (ct_on, ct_retention, ct_units, ct_cleanup, tracked_tables) and Query Store (qs_desired, qs_actual,
--            qs_used_mb, qs_max_mb, qs_flush_seconds, qs_interval_minutes, qs_stale_days, qs_max_plans, qs_capture,
--            qs_size_cleanup, qs_wait_stats: NULL before 2017), all NULL when the database couldn't be entered
--         4) logins that can own it: name (SQL, Windows and Entra logins, disabled ones too, not SQL Server's ##…##
--            ones; on Azure SQL Database only what the user database shows)
--         5) filegroups: name, type, is_default, is_read_only, autogrow_all, files (empty when it couldn't be entered)
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @id int = DB_ID(@name), @edition int = CAST(SERVERPROPERTY('EngineEdition') AS int);

SELECT d.name, d.database_id, d.state_desc AS state, d.user_access_desc AS user_access, d.is_read_only AS read_only,
	d.recovery_model_desc AS recovery, d.compatibility_level AS compatibility, d.containment_desc AS containment,
	SUSER_SNAME(d.owner_sid) AS owner, d.collation_name AS collation, CONVERT(varchar(19), d.create_date, 120) AS created,
	d.is_auto_close_on AS auto_close, d.is_auto_shrink_on AS auto_shrink,
	d.is_auto_create_stats_on AS auto_create_stats, d.is_auto_create_stats_incremental_on AS auto_create_stats_incremental,
	d.is_auto_update_stats_on AS auto_update_stats, d.is_auto_update_stats_async_on AS auto_update_stats_async,
	d.page_verify_option_desc AS page_verify, d.is_read_committed_snapshot_on AS read_committed_snapshot,
	d.snapshot_isolation_state_desc AS snapshot_isolation, d.is_ansi_null_default_on AS ansi_null_default,
	d.is_ansi_nulls_on AS ansi_nulls, d.is_ansi_padding_on AS ansi_padding, d.is_ansi_warnings_on AS ansi_warnings,
	d.is_arithabort_on AS arithabort, d.is_concat_null_yields_null_on AS concat_null_yields_null,
	d.is_numeric_roundabort_on AS numeric_roundabort, d.is_quoted_identifier_on AS quoted_identifier,
	d.is_recursive_triggers_on AS recursive_triggers, d.is_cursor_close_on_commit_on AS cursor_close_on_commit,
	d.is_local_cursor_default AS cursor_default_local, d.is_parameterization_forced AS parameterization_forced,
	d.target_recovery_time_in_seconds AS target_recovery_seconds, d.delayed_durability_desc AS delayed_durability,
	CAST(IIF(d.replica_id IS NULL, 0, 1) AS bit) AS replica,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.database_mirroring AS m WHERE m.database_id = d.database_id
		AND m.mirroring_guid IS NOT NULL), 1, 0) AS bit) AS mirrored,
	CAST(IIF(d.is_published = 1 OR d.is_merge_published = 1 OR d.is_distributor = 1, 1, 0) AS bit) AS published,
	DB_NAME(d.source_database_id) AS snapshot_of,
	CAST(IIF(EXISTS (SELECT 1 FROM sys.databases AS s WHERE s.source_database_id = d.database_id), 1, 0) AS bit)
		AS has_snapshots,
	CAST(IIF(d.database_id <= 4 OR d.is_distributor = 1, 1, 0) AS bit) AS [system], d.is_cdc_enabled AS cdc
FROM sys.databases AS d
WHERE d.database_id = @id;

DECLARE @files TABLE (
	file_id int, name sysname, type nvarchar(60), filegroup sysname NULL, path nvarchar(260), size bigint, max_size bigint,
	growth bigint, growth_percent bit, state nvarchar(60)
);
-- Inside the database for filegroup names (Azure SQL Database has only sys.database_files); sys.master_files for one
-- that isn't online or can't be entered.
DECLARE @inside nvarchar(max) = IIF(@edition = 5, N'', N'USE ' + QUOTENAME(@name) + N'; ')
	+ N'SELECT f.file_id, f.name, f.type_desc, g.name, f.physical_name, f.size, f.max_size, f.growth, f.is_percent_growth,
		f.state_desc
	FROM sys.database_files AS f LEFT JOIN sys.filegroups AS g ON g.data_space_id = f.data_space_id;';
IF @edition = 5 OR (SELECT state_desc FROM sys.databases WHERE database_id = @id) = N'ONLINE'
BEGIN TRY
	INSERT @files
	EXEC sys.sp_executesql @inside;
END TRY
BEGIN CATCH
	DELETE @files;
END CATCH;
IF NOT EXISTS (SELECT 1 FROM @files) AND @edition <> 5
	INSERT @files
	EXEC sys.sp_executesql N'SELECT f.file_id, f.name, f.type_desc, NULL, f.physical_name, f.size, f.max_size, f.growth,
		f.is_percent_growth, f.state_desc
	FROM sys.master_files AS f WHERE f.database_id = @id;', N'@id int', @id;
SELECT file_id, name, type, filegroup, path, CAST(size / 128.0 AS decimal(19, 2)) AS size_mb,
	CAST(CASE WHEN max_size = -1 OR (type = N'LOG' AND max_size = 268435456) THEN NULL ELSE max_size / 128.0 END
		AS decimal(19, 2)) AS max_size_mb,
	-- Megabytes rounded up, so a growth under 1 MB doesn't read as off.
	CAST(IIF(growth_percent = 1, growth, CEILING(growth / 128.0)) AS bigint) AS growth, growth_percent, state
FROM @files
ORDER BY IIF(type = N'LOG', 1, 0), name;

DECLARE @used decimal(19, 2), @full varchar(19), @diff varchar(19), @log varchar(19), @sessions int;
IF @edition = 5 OR (SELECT state_desc FROM sys.databases WHERE database_id = @id) = N'ONLINE'
BEGIN TRY
	DECLARE @sql nvarchar(max) = IIF(@edition = 5, N'', N'USE ' + QUOTENAME(@name) + N'; ')
		+ N'SELECT @used = SUM(CAST(FILEPROPERTY(name, ''SpaceUsed'') AS bigint)) / 128.0 FROM sys.database_files;';
	EXEC sys.sp_executesql @sql, N'@used decimal(19, 2) OUTPUT', @used OUTPUT;
END TRY
BEGIN CATCH
	SET @used = NULL;
END CATCH;
IF @edition <> 5
BEGIN TRY
	EXEC sys.sp_executesql N'SELECT @full = CONVERT(varchar(19), MAX(IIF(type = ''D'', backup_finish_date, NULL)), 120),
		@diff = CONVERT(varchar(19), MAX(IIF(type = ''I'', backup_finish_date, NULL)), 120),
		@log = CONVERT(varchar(19), MAX(IIF(type = ''L'', backup_finish_date, NULL)), 120)
	FROM msdb.dbo.backupset WHERE database_name = @name;',
		N'@name sysname, @full varchar(19) OUTPUT, @diff varchar(19) OUTPUT, @log varchar(19) OUTPUT',
		@name, @full OUTPUT, @diff OUTPUT, @log OUTPUT;
END TRY
BEGIN CATCH
	SET @full = NULL;
END CATCH;
IF HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW SERVER STATE') = 1
	OR (@edition = 5 AND HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DATABASE STATE') = 1)
	SET @sessions = (SELECT COUNT(*) FROM sys.dm_exec_sessions
		WHERE database_id = @id AND session_id <> @@SPID AND is_user_process = 1);
-- Change tracking and Query Store, from inside the database (both are per database).
DECLARE @ct_on bit, @ct_retention int, @ct_units nvarchar(60), @ct_cleanup bit, @tracked int, @qs_desired nvarchar(60),
	@qs_actual nvarchar(60), @qs_used bigint, @qs_max bigint, @qs_flush bigint, @qs_interval bigint, @qs_stale bigint,
	@qs_plans bigint, @qs_capture nvarchar(60), @qs_cleanup nvarchar(60), @qs_wait nvarchar(60);
IF @edition = 5 OR (SELECT state_desc FROM sys.databases WHERE database_id = @id) = N'ONLINE'
BEGIN TRY
	DECLARE @per nvarchar(max) = IIF(@edition = 5, N'', N'USE ' + QUOTENAME(@name) + N'; ') + N'
SELECT @ct_on = CAST(IIF(c.database_id IS NULL, 0, 1) AS bit), @ct_retention = c.retention_period,
	@ct_units = c.retention_period_units_desc, @ct_cleanup = c.is_auto_cleanup_on
FROM (SELECT 1 AS one) AS x LEFT JOIN sys.change_tracking_databases AS c ON c.database_id = DB_ID();
SELECT @tracked = COUNT(*) FROM sys.change_tracking_tables;
BEGIN TRY
SELECT @qs_desired = desired_state_desc, @qs_actual = actual_state_desc, @qs_used = current_storage_size_mb,
	@qs_max = max_storage_size_mb, @qs_flush = flush_interval_seconds, @qs_interval = interval_length_minutes,
	@qs_stale = stale_query_threshold_days, @qs_plans = max_plans_per_query, @qs_capture = query_capture_mode_desc,
	@qs_cleanup = size_based_cleanup_mode_desc'
		-- WAIT_STATS_CAPTURE_MODE: SQL Server 2017+.
		+ IIF(COL_LENGTH(N'sys.database_query_store_options', N'wait_stats_capture_mode_desc') IS NULL, N'',
			N', @qs_wait = wait_stats_capture_mode_desc')
		+ N' FROM sys.database_query_store_options;
END TRY
BEGIN CATCH
	SET @qs_desired = NULL;
END CATCH;';
	EXEC sys.sp_executesql @per,
		N'@ct_on bit OUTPUT, @ct_retention int OUTPUT, @ct_units nvarchar(60) OUTPUT, @ct_cleanup bit OUTPUT,
		@tracked int OUTPUT, @qs_desired nvarchar(60) OUTPUT, @qs_actual nvarchar(60) OUTPUT, @qs_used bigint OUTPUT,
		@qs_max bigint OUTPUT, @qs_flush bigint OUTPUT, @qs_interval bigint OUTPUT, @qs_stale bigint OUTPUT,
		@qs_plans bigint OUTPUT, @qs_capture nvarchar(60) OUTPUT, @qs_cleanup nvarchar(60) OUTPUT,
		@qs_wait nvarchar(60) OUTPUT',
		@ct_on OUTPUT, @ct_retention OUTPUT, @ct_units OUTPUT, @ct_cleanup OUTPUT, @tracked OUTPUT, @qs_desired OUTPUT,
		@qs_actual OUTPUT, @qs_used OUTPUT, @qs_max OUTPUT, @qs_flush OUTPUT, @qs_interval OUTPUT, @qs_stale OUTPUT,
		@qs_plans OUTPUT, @qs_capture OUTPUT, @qs_cleanup OUTPUT, @qs_wait OUTPUT;
END TRY
BEGIN CATCH
	SELECT @ct_on = NULL, @tracked = NULL, @qs_desired = NULL;
END CATCH;
SELECT (SELECT CAST(SUM(size) / 128.0 AS decimal(19, 2)) FROM @files) AS size_mb, @used AS used_mb,
	@full AS last_full, @diff AS last_diff, @log AS last_log, @sessions AS sessions, @edition AS engine_edition,
	@ct_on AS ct_on, @ct_retention AS ct_retention, @ct_units AS ct_units, @ct_cleanup AS ct_cleanup,
	@tracked AS tracked_tables, @qs_desired AS qs_desired, @qs_actual AS qs_actual, @qs_used AS qs_used_mb,
	@qs_max AS qs_max_mb, @qs_flush AS qs_flush_seconds, @qs_interval AS qs_interval_minutes,
	@qs_stale AS qs_stale_days, @qs_plans AS qs_max_plans, @qs_capture AS qs_capture, @qs_cleanup AS qs_size_cleanup,
	@qs_wait AS qs_wait_stats;

SELECT TOP (5000) p.name FROM sys.server_principals AS p
WHERE p.type IN ('S', 'U', 'E') AND p.name NOT LIKE N'##%'
ORDER BY p.name;

-- Its filegroups, from inside the database (empty when it couldn't be entered).
DECLARE @groups TABLE (name sysname, type nvarchar(60), is_default bit, is_read_only bit, autogrow_all bit, files int);
IF @edition = 5 OR (SELECT state_desc FROM sys.databases WHERE database_id = @id) = N'ONLINE'
BEGIN TRY
	DECLARE @fg nvarchar(max) = IIF(@edition = 5, N'', N'USE ' + QUOTENAME(@name) + N'; ') + N'
SELECT g.name, g.type_desc, g.is_default, g.is_read_only, g.is_autogrow_all_files,
	(SELECT COUNT(*) FROM sys.database_files AS f WHERE f.data_space_id = g.data_space_id)
FROM sys.filegroups AS g;';
	INSERT @groups
	EXEC sys.sp_executesql @fg;
END TRY
BEGIN CATCH
	DELETE @groups;
END CATCH;
SELECT name, type, is_default, is_read_only, autogrow_all, files FROM @groups ORDER BY IIF(name = N'PRIMARY', 0, 1), name;
