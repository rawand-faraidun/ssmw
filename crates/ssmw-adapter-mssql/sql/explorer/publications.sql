-- name: explorer.publications
-- min_version: 11
-- engines: onprem, azure_mi
-- permissions: published databases the login can open; one that fails is skipped
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
-- notes: transactional / snapshot publications from each published database's syspublications and merge ones from
--        sysmergepublications (only the ones published here, not subscribed ones), labelled [database]: publication.
SET LOCK_TIMEOUT 5000;
DECLARE @found TABLE (name nvarchar(300), detail nvarchar(60));
DECLARE @db sysname, @merge bit, @sql nvarchar(max);
DECLARE dbs CURSOR LOCAL FAST_FORWARD FOR
	SELECT d.name, d.is_merge_published FROM sys.databases AS d
	WHERE (d.is_published = 1 OR d.is_merge_published = 1) AND d.state = 0 AND HAS_DBACCESS(d.name) = 1
	ORDER BY d.name;
OPEN dbs;
FETCH NEXT FROM dbs INTO @db, @merge;
WHILE @@FETCH_STATUS = 0
BEGIN
	SET @sql = N'IF OBJECT_ID(N''' + REPLACE(QUOTENAME(@db), N'''', N'''''') + N'.dbo.syspublications'') IS NOT NULL
			SELECT CONCAT(N''['', @db, N'']: '', p.name), IIF(p.repl_freq = 1, N''snapshot'', N''transactional'')
			FROM ' + QUOTENAME(@db) + N'.dbo.syspublications AS p;
		IF @merge = 1 AND OBJECT_ID(N''' + REPLACE(QUOTENAME(@db), N'''', N'''''') + N'.dbo.sysmergepublications'') IS NOT NULL
			SELECT CONCAT(N''['', @db, N'']: '', p.name), N''merge''
			FROM ' + QUOTENAME(@db) + N'.dbo.sysmergepublications AS p
			WHERE UPPER(p.publisher) = UPPER(CAST(SERVERPROPERTY(''ServerName'') AS sysname)) AND p.publisher_db = @db;';
	BEGIN TRY
		INSERT @found EXEC sys.sp_executesql @sql, N'@db sysname, @merge bit', @db, @merge;
	END TRY
	BEGIN CATCH
	END CATCH;
	FETCH NEXT FROM dbs INTO @db, @merge;
END
CLOSE dbs;
DEALLOCATE dbs;
SELECT name, CAST(NULL AS sysname) AS schema_name, CAST(NULL AS bigint) AS object_id, detail, CAST(0 AS tinyint) AS state
FROM @found
ORDER BY name;
