-- name: explorer.find
-- min_version: 13
-- engines: onprem, azure_mi, azure_db (Azure SQL Database: the current database only — no three-part names)
-- scope: server
-- permissions: databases the login can't open are skipped (HAS_DBACCESS), and so is one that fails; objects follow
--              metadata visibility
-- params: @text nvarchar(128) (part of the name; LIKE wildcards in it are literal), @cap int
-- result: at most @cap + 1 rows (one more tells the adapter there were more), by database, schema, name:
--         database_name, schema_name, name, object_id, type (sys.objects type, trimmed)
-- notes: tables, views, procedures, functions, synonyms and sequences; user objects only.
SET LOCK_TIMEOUT 5000;
DECLARE @pattern nvarchar(400) = N'%' + REPLACE(REPLACE(REPLACE(@text, N'[', N'[[]'), N'%', N'[%]'), N'_', N'[_]') + N'%';
DECLARE @found TABLE (database_name sysname, schema_name sysname, name sysname, object_id int, type nvarchar(2));
DECLARE @select nvarchar(max) = N'SELECT TOP (@cap + 1) @db, s.name, o.name, o.object_id, RTRIM(o.type)
	FROM #db#.sys.objects AS o JOIN #db#.sys.schemas AS s ON s.schema_id = o.schema_id
	WHERE o.is_ms_shipped = 0 AND o.type IN (''U'', ''V'', ''P'', ''PC'', ''FN'', ''IF'', ''TF'', ''FS'', ''FT'', ''SN'', ''SO'')
		AND o.name LIKE @pattern
	ORDER BY s.name, o.name;';
DECLARE @db sysname, @sql nvarchar(max);
IF CAST(SERVERPROPERTY('EngineEdition') AS int) = 5
BEGIN
	SET @db = DB_NAME();
	SET @sql = REPLACE(@select, N'#db#.', N'');
	INSERT @found EXEC sys.sp_executesql @sql, N'@db sysname, @pattern nvarchar(400), @cap int', @db, @pattern, @cap;
END
ELSE
BEGIN
	DECLARE dbs CURSOR LOCAL FAST_FORWARD FOR
		SELECT d.name FROM sys.databases AS d
		WHERE d.state = 0 AND d.source_database_id IS NULL AND HAS_DBACCESS(d.name) = 1
		ORDER BY d.name;
	OPEN dbs;
	FETCH NEXT FROM dbs INTO @db;
	WHILE @@FETCH_STATUS = 0 AND (SELECT COUNT(*) FROM @found) <= @cap
	BEGIN
		SET @sql = REPLACE(@select, N'#db#', QUOTENAME(@db));
		BEGIN TRY
			INSERT @found EXEC sys.sp_executesql @sql, N'@db sysname, @pattern nvarchar(400), @cap int', @db, @pattern, @cap;
		END TRY
		BEGIN CATCH
		END CATCH;
		FETCH NEXT FROM dbs INTO @db;
	END
	CLOSE dbs;
	DEALLOCATE dbs;
END
SELECT TOP (@cap + 1) database_name, schema_name, name, object_id, type
FROM @found
ORDER BY database_name, schema_name, name;
