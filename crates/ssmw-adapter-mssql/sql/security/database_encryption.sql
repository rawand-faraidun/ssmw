-- name: security.database_encryption
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: sys.databases for is_encrypted (anyone); the key's details need VIEW SERVER STATE (2019 and before),
--              VIEW SERVER SECURITY STATE (2022+) or VIEW DATABASE STATE (Azure SQL Database): without, only
--              is_encrypted, and details = 0. The protector in master needs VIEW DEFINITION there.
-- params: none
-- result: 1) one row: encrypted (sys.databases.is_encrypted), details (the key's details could be read), has_key,
--            state (0 none … 6 protector change), percent (while encrypting / decrypting), key_algorithm, key_length,
--            encryptor_type, thumbprint, created, regenerated, set, opened, modified (UTC), scan (2019+:
--            NONE / RUNNING / SUSPENDED / ABORTED / COMPLETE), scan_modified, tempdb, azure (Azure SQL Database or
--            Managed Instance)
--         2) the protector in master (not on Azure SQL Database; left out when master can't be read): name, kind
--            (certificate / asymmetric key), expires (UTC), expired, expires_soon (within 30 days), private_key_backup
--            (BACKUP CERTIFICATE … WITH PRIVATE KEY on this server only: a certificate made FROM FILE has none)
-- Reads no key material.
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @k TABLE (
	state int, percent_complete real, key_algorithm nvarchar(32), key_length int, encryptor_type nvarchar(32),
	thumbprint varbinary(32), created datetime, regenerated datetime, set_date datetime, opened datetime,
	modified datetime, scan nvarchar(60), scan_modified datetime
);
DECLARE @details bit = 1, @edition int = CAST(SERVERPROPERTY('EngineEdition') AS int);
BEGIN TRY
	IF COL_LENGTH(N'sys.dm_database_encryption_keys', N'encryption_scan_state') IS NOT NULL
		INSERT @k
		EXEC sys.sp_executesql N'SELECT encryption_state, percent_complete, key_algorithm, key_length, encryptor_type,
			encryptor_thumbprint, create_date, regenerate_date, set_date, opened_date, modify_date,
			encryption_scan_state_desc, encryption_scan_modify_date
		FROM sys.dm_database_encryption_keys WHERE database_id = DB_ID();';
	ELSE
		INSERT @k
		EXEC sys.sp_executesql N'SELECT encryption_state, percent_complete, key_algorithm, key_length, encryptor_type,
			encryptor_thumbprint, create_date, regenerate_date, set_date, opened_date, modify_date, NULL, NULL
		FROM sys.dm_database_encryption_keys WHERE database_id = DB_ID();';
END TRY
BEGIN CATCH
	-- 297 / 300: no permission on the DMV; 229: SELECT on it denied.
	IF ERROR_NUMBER() NOT IN (229, 297, 300)
		THROW;
	SET @details = 0;
END CATCH;

SELECT CAST(ISNULL(d.is_encrypted, 0) AS bit) AS encrypted, @details AS details,
	CAST(IIF(k.state IS NULL, 0, 1) AS bit) AS has_key, k.state,
	CONVERT(varchar(8), CAST(k.percent_complete AS decimal(5, 1))) AS [percent], k.key_algorithm, k.key_length,
	k.encryptor_type, CONVERT(varchar(130), NULLIF(k.thumbprint, 0x), 1) AS thumbprint,
	CONVERT(varchar(19), k.created, 120) AS created, CONVERT(varchar(19), NULLIF(k.regenerated, '19000101'), 120)
		AS regenerated,
	CONVERT(varchar(19), NULLIF(k.set_date, '19000101'), 120) AS [set],
	CONVERT(varchar(19), NULLIF(k.opened, '19000101'), 120) AS opened,
	CONVERT(varchar(19), NULLIF(k.modified, '19000101'), 120) AS modified, k.scan,
	CONVERT(varchar(19), NULLIF(k.scan_modified, '19000101'), 120) AS scan_modified,
	CAST(IIF(DB_ID() = 2, 1, 0) AS bit) AS tempdb, CAST(IIF(@edition IN (5, 8), 1, 0) AS bit) AS azure
FROM sys.databases AS d
LEFT JOIN @k AS k ON 1 = 1
WHERE d.database_id = DB_ID();

-- A three-part name doesn't compile on Azure SQL Database: dynamic, and only elsewhere.
DECLARE @thumbprint varbinary(32) = (SELECT NULLIF(thumbprint, 0x) FROM @k);
DECLARE @protector nvarchar(max) = N'
DECLARE @now datetime2 = SYSUTCDATETIME();
SELECT c.name, N''certificate'' AS kind, CONVERT(varchar(19), c.expiry_date, 120) AS expires,
	CAST(IIF(c.expiry_date < @now, 1, 0) AS bit) AS expired,
	CAST(IIF(c.expiry_date >= @now AND c.expiry_date < DATEADD(DAY, 30, @now), 1, 0) AS bit) AS expires_soon,
	CONVERT(varchar(19), c.pvt_key_last_backup_date, 120) AS private_key_backup
FROM master.sys.certificates AS c WHERE c.thumbprint = @thumbprint
UNION ALL
SELECT a.name, N''asymmetric key'', NULL, CAST(0 AS bit), CAST(0 AS bit), NULL
FROM master.sys.asymmetric_keys AS a WHERE a.thumbprint = @thumbprint;';
IF @edition = 5 OR @thumbprint IS NULL
	SET @protector = N'SELECT CAST(NULL AS sysname) AS name, CAST(NULL AS nvarchar(20)) AS kind,
		CAST(NULL AS varchar(19)) AS expires, CAST(0 AS bit) AS expired, CAST(0 AS bit) AS expires_soon,
		CAST(NULL AS varchar(19)) AS private_key_backup WHERE @thumbprint IS NOT NULL AND 1 = 0;';
-- Unreadable or locked in master: the page goes without the protector rather than failing.
BEGIN TRY
	EXEC sys.sp_executesql @protector, N'@thumbprint varbinary(32)', @thumbprint;
END TRY
BEGIN CATCH
	IF ERROR_NUMBER() NOT IN (229, 297, 300, 916, 1222)
		THROW;
END CATCH;
