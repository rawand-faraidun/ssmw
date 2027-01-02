-- name: security.key_properties
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: a key shows to its owner, and with VIEW DEFINITION on it (or the database); set 3 says whether this
--              connection has VIEW DEFINITION on the database
-- params: @kind int (1 certificate, 2 asymmetric key, 3 symmetric key), @name sysname
-- result: 1) the key, one row, the same columns for every kind (NULL where a kind has none): name, owner, algorithm,
--            key_length, thumbprint, private_key, provider, created, modified, subject, issuer, serial, starts,
--            expires (UTC), expired, expires_soon (within 30 days), private_key_backup, begin_dialog, key_guid
--         2) what a symmetric key is encrypted by: how (crypt_type_desc), by (the key or certificate's name; NULL
--            for a password or the database master key)
--         3) one row: master_key (the database has one), master_key_by_server (the service master key opens it),
--            sees_all (VIEW DEFINITION on the database)
-- Never reads crypt_property, public_key or certificate bodies.
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @now datetime2 = SYSUTCDATETIME();

IF @kind = 1
	SELECT c.name, p.name AS owner, CAST(N'RSA' AS nvarchar(60)) AS algorithm, c.key_length,
		CONVERT(varchar(130), c.thumbprint, 1) AS thumbprint, c.pvt_key_encryption_type_desc AS private_key,
		CAST(NULL AS nvarchar(60)) AS provider, CAST(NULL AS varchar(19)) AS created, CAST(NULL AS varchar(19)) AS modified,
		c.subject, c.issuer_name AS issuer, c.cert_serial_number AS serial,
		CONVERT(varchar(19), c.start_date, 120) AS starts, CONVERT(varchar(19), c.expiry_date, 120) AS expires,
		CAST(IIF(c.expiry_date < @now, 1, 0) AS bit) AS expired,
		CAST(IIF(c.expiry_date >= @now AND c.expiry_date < DATEADD(DAY, 30, @now), 1, 0) AS bit) AS expires_soon,
		CAST(IIF(c.start_date > @now, 1, 0) AS bit) AS not_yet_valid,
		CONVERT(varchar(19), c.pvt_key_last_backup_date, 120) AS private_key_backup,
		c.is_active_for_begin_dialog AS begin_dialog, CAST(NULL AS varchar(36)) AS key_guid
	FROM sys.certificates AS c
	LEFT JOIN sys.database_principals AS p ON p.principal_id = c.principal_id
	WHERE c.name = @name;
ELSE IF @kind = 2
	SELECT k.name, p.name AS owner, CAST(k.algorithm_desc AS nvarchar(60)) AS algorithm, k.key_length,
		CONVERT(varchar(130), k.thumbprint, 1) AS thumbprint, k.pvt_key_encryption_type_desc AS private_key,
		CAST(k.provider_type AS nvarchar(60)) AS provider, CAST(NULL AS varchar(19)) AS created,
		CAST(NULL AS varchar(19)) AS modified, CAST(NULL AS nvarchar(4000)) AS subject,
		CAST(NULL AS nvarchar(442)) AS issuer, CAST(NULL AS nvarchar(64)) AS serial, CAST(NULL AS varchar(19)) AS starts,
		CAST(NULL AS varchar(19)) AS expires, CAST(0 AS bit) AS expired, CAST(0 AS bit) AS expires_soon,
		CAST(0 AS bit) AS not_yet_valid,
		CAST(NULL AS varchar(19)) AS private_key_backup, CAST(NULL AS bit) AS begin_dialog,
		CAST(NULL AS varchar(36)) AS key_guid
	FROM sys.asymmetric_keys AS k
	LEFT JOIN sys.database_principals AS p ON p.principal_id = k.principal_id
	WHERE k.name = @name;
ELSE
	SELECT k.name, p.name AS owner, CAST(k.algorithm_desc AS nvarchar(60)) AS algorithm, k.key_length,
		CAST(NULL AS varchar(130)) AS thumbprint, CAST(NULL AS nvarchar(60)) AS private_key,
		CAST(k.provider_type AS nvarchar(60)) AS provider, CONVERT(varchar(19), k.create_date, 120) AS created,
		CONVERT(varchar(19), k.modify_date, 120) AS modified, CAST(NULL AS nvarchar(4000)) AS subject,
		CAST(NULL AS nvarchar(442)) AS issuer, CAST(NULL AS nvarchar(64)) AS serial, CAST(NULL AS varchar(19)) AS starts,
		CAST(NULL AS varchar(19)) AS expires, CAST(0 AS bit) AS expired, CAST(0 AS bit) AS expires_soon,
		CAST(0 AS bit) AS not_yet_valid,
		CAST(NULL AS varchar(19)) AS private_key_backup, CAST(NULL AS bit) AS begin_dialog,
		CONVERT(varchar(36), k.key_guid) AS key_guid
	FROM sys.symmetric_keys AS k
	LEFT JOIN sys.database_principals AS p ON p.principal_id = k.principal_id
	WHERE k.name = @name;

SELECT e.crypt_type_desc AS how, COALESCE(c.name, a.name, s.name) AS [by],
	CAST(IIF(COALESCE(c.name, a.name, s.name) IS NULL AND e.crypt_type NOT IN ('ESKP', 'ESP2', 'ESKM'), 1, 0) AS bit)
		AS hidden
FROM sys.symmetric_keys AS k
JOIN sys.key_encryptions AS e ON e.key_id = k.symmetric_key_id
LEFT JOIN sys.certificates AS c ON c.thumbprint = e.thumbprint
LEFT JOIN sys.asymmetric_keys AS a ON a.thumbprint = e.thumbprint
LEFT JOIN sys.symmetric_keys AS s ON CAST(s.key_guid AS varbinary(16)) = e.thumbprint
WHERE @kind = 3 AND k.name = @name
ORDER BY e.crypt_type_desc, [by];

SELECT CAST(CASE
		WHEN EXISTS (SELECT 1 FROM sys.symmetric_keys WHERE name = N'##MS_DatabaseMasterKey##')
			OR EXISTS (SELECT 1 FROM sys.databases WHERE database_id = DB_ID() AND is_master_key_encrypted_by_server = 1)
			THEN 1
		WHEN HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DEFINITION') = 1 THEN 0
	END AS bit) AS master_key,
	CAST(ISNULL((SELECT d.is_master_key_encrypted_by_server FROM sys.databases AS d WHERE d.database_id = DB_ID()), 0)
		AS bit) AS master_key_by_server,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, N'DATABASE', N'VIEW DEFINITION'), 0) AS bit) AS sees_all,
	CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 5, 0, 1) AS bit) AS backups;
