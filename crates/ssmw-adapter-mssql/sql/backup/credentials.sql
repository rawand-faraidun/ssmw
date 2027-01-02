-- name: backup.credentials
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: VIEW ANY DEFINITION or ALTER ANY CREDENTIAL to see them all; otherwise an empty list
-- params: none
-- result: name, credential_identity, created (yyyy-mm-dd hh:mm:ss) of server credentials; only URL ones (backups to URL)
SET LOCK_TIMEOUT 5000;
SELECT
	c.name COLLATE DATABASE_DEFAULT AS name,
	c.credential_identity COLLATE DATABASE_DEFAULT AS credential_identity,
	CONVERT(nvarchar(30), c.create_date, 120) AS created
FROM sys.credentials AS c
WHERE c.name LIKE N'https://%' OR c.name LIKE N's3://%'
ORDER BY c.name;
