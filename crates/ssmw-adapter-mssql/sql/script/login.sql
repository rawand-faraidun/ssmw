-- name: script.login
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL DB has no Logins folder)
-- scope: server
-- permissions: VIEW ANY DEFINITION, or the login's own row; certificates and keys from master's catalog
-- params: @name sysname
-- result (one row when it exists): name, type, default_database, default_language, is_disabled, check_policy,
--         check_expiration (SQL logins), mapped_to (the certificate or asymmetric key of a mapped login),
--         built_in (sa — principal_id 1 whatever its name — and SQL Server's own ##…## logins)
-- Never the password hash or the SID.
SELECT p.name, p.type, p.default_database_name AS default_database, p.default_language_name AS default_language,
	p.is_disabled, CAST(ISNULL(sl.is_policy_checked, 0) AS bit) AS check_policy,
	CAST(ISNULL(sl.is_expiration_checked, 0) AS bit) AS check_expiration,
	COALESCE(c.name, k.name) AS mapped_to,
	CAST(IIF(p.principal_id = 1 OR p.name LIKE N'##%##', 1, 0) AS bit) AS built_in
FROM sys.server_principals AS p
LEFT JOIN sys.sql_logins AS sl ON sl.principal_id = p.principal_id
LEFT JOIN master.sys.certificates AS c ON p.type = 'C' AND c.sid = p.sid
LEFT JOIN master.sys.asymmetric_keys AS k ON p.type = 'K' AND k.sid = p.sid
WHERE p.name = @name AND p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K');
