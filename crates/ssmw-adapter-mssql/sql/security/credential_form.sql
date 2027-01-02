-- name: security.credential_form
-- min_version: 13
-- engines: onprem, azure_mi
-- scope: server
-- permissions: VIEW ANY DEFINITION or ALTER ANY CREDENTIAL to see credentials; msdb's proxies need
--              SQLAgentOperatorRole-style read rights (else set 4 says so)
-- params: @name sysname (NULL: a new credential)
-- result: 1) the credential: name, identity, created, modified, provider (none when there is no such one)
--         2) enabled cryptographic providers: name   3) logins mapped to it: name
--         4) Agent proxies using it: name   5) one row: proxies_read (msdb readable), sees_all (every credential
--            and login visible: else a credential may look missing and the logins list short)
--         modified is to the millisecond (style 121): the page's copy is compared with it on save.
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT credential_id FROM sys.credentials WHERE name = @name);

SELECT c.name, c.credential_identity AS [identity], CONVERT(varchar(19), c.create_date, 120) AS created,
CONVERT(varchar(23), c.modify_date, 121) AS modified, p.name AS provider
FROM sys.credentials AS c
LEFT JOIN sys.cryptographic_providers AS p ON c.target_type = N'CRYPTOGRAPHIC PROVIDER' AND p.provider_id = c.target_id
WHERE c.credential_id = @id;

SELECT name FROM sys.cryptographic_providers WHERE is_enabled = 1 ORDER BY name;

SELECT sp.name FROM sys.server_principals AS sp WHERE sp.credential_id = @id
UNION
SELECT sp.name
FROM sys.server_principal_credentials AS pc
JOIN sys.server_principals AS sp ON sp.principal_id = pc.principal_id
WHERE pc.credential_id = @id
ORDER BY name;

DECLARE @proxies TABLE (name sysname NOT NULL);
DECLARE @proxies_read bit = 1;
IF @id IS NOT NULL
BEGIN
	BEGIN TRY
		INSERT INTO @proxies (name) SELECT name FROM msdb.dbo.sysproxies WHERE credential_id = @id;
	END TRY
	BEGIN CATCH
		SET @proxies_read = 0;
	END CATCH;
END;
SELECT name FROM @proxies ORDER BY name;

SELECT @proxies_read AS proxies_read,
	CAST(IIF((HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW ANY DEFINITION') = 1
		OR HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY CREDENTIAL') = 1)
		AND (HAS_PERMS_BY_NAME(NULL, NULL, N'VIEW ANY DEFINITION') = 1
			OR HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY LOGIN') = 1), 1, 0) AS bit) AS sees_all;
