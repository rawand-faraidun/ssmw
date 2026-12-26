-- name: script.user
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the user (or being it); the login name only where the server's logins are visible
-- params: @name sysname
-- result (one row when it exists): name, type, authentication_type (0 none, 1 instance, 2 database, 3 windows,
--         4 external), default_schema, default_language, login_name (the mapped login: from the server's logins
--         where they are visible, else SUSER_SNAME of its SID; for Windows users only when it differs from the user's
--         name — a contained Windows user has none; NULL on Azure SQL DB for others' logins),
--         mapped_to (certificate or asymmetric key), built_in (dbo, guest, INFORMATION_SCHEMA, sys)
-- Never the password hash or the SID.
SELECT p.name, p.type, p.authentication_type, p.default_schema_name AS default_schema,
	p.default_language_name AS default_language,
	CASE
		WHEN p.authentication_type = 1 THEN COALESCE(sp.name, SUSER_SNAME(p.sid))
		WHEN p.authentication_type = 3 THEN COALESCE(sp.name, NULLIF(SUSER_SNAME(p.sid), p.name))
	END AS login_name,
	COALESCE(c.name, k.name) AS mapped_to,
	CAST(IIF(p.principal_id <= 4, 1, 0) AS bit) AS built_in
FROM sys.database_principals AS p
LEFT JOIN sys.server_principals AS sp ON p.authentication_type IN (1, 3) AND sp.sid = p.sid
LEFT JOIN sys.certificates AS c ON p.type = 'C' AND c.sid = p.sid
LEFT JOIN sys.asymmetric_keys AS k ON p.type = 'K' AND k.sid = p.sid
WHERE p.name = @name AND p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K');
