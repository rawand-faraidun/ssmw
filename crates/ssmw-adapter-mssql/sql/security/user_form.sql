-- name: security.user_form
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION on the user (or being it); the server's logins only where they are visible (VIEW ANY
--              DEFINITION; on Azure SQL Database only your own). Changing users (not this query) needs ALTER ANY
--              USER, remapping a login also ALTER on it.
-- params: @name sysname (NULL: a new user — only the lists)
-- result: 1) the user, at most one row, as script.user: name, type, authentication_type, default_schema,
--            default_language, login_name, mapped_to, built_in
--         2) logins: name (SQL, Windows and Microsoft Entra logins, not SQL Server's own ##…##; for an existing user
--            only those of its kind, which ALTER USER … WITH LOGIN can't change)
--         3) schemas: name   4) languages: name
--         5) one row: contained (users with a password can be made: CONTAINMENT = PARTIAL, or Azure SQL Database)
--         6) owned schemas: name (dropping the user fails until they get another owner)
--         7) Membership: name, member — every database role but public (application roles have no members).
--            Changing it (not this query) needs ALTER on the role, ALTER ANY ROLE or membership in db_owner
--            (db_securityadmin for the fixed roles but db_owner).
-- Never the password hash or the SID.
SET LOCK_TIMEOUT 5000;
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
WHERE @name IS NOT NULL AND p.name = @name AND p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K');

DECLARE @user_type char(1) = (SELECT type FROM sys.database_principals WHERE @name IS NOT NULL AND name = @name);
SELECT name FROM sys.server_principals
WHERE type IN ('S', 'U', 'G', 'E', 'X') AND name NOT LIKE N'##%##'
	AND (@user_type IS NULL
		OR (@user_type = 'S' AND type = 'S')
		OR (@user_type IN ('U', 'G') AND type IN ('U', 'G'))
		OR (@user_type IN ('E', 'X') AND type IN ('E', 'X')))
ORDER BY name;

SELECT name FROM sys.schemas ORDER BY name;

SELECT name FROM sys.syslanguages ORDER BY name;

SELECT CAST(IIF(SERVERPROPERTY('EngineEdition') = 5
	OR (SELECT containment FROM sys.databases WHERE database_id = DB_ID()) = 1, 1, 0) AS bit) AS contained;

SELECT s.name FROM sys.schemas AS s
JOIN sys.database_principals AS p ON p.principal_id = s.principal_id
WHERE @name IS NOT NULL AND p.name = @name
ORDER BY s.name;

SELECT r.name, CAST(IIF(EXISTS (
	SELECT 1 FROM sys.database_role_members AS m
	JOIN sys.database_principals AS u ON u.principal_id = m.member_principal_id
	WHERE m.role_principal_id = r.principal_id AND @name IS NOT NULL AND u.name = @name
), 1, 0) AS bit) AS member
FROM sys.database_principals AS r
WHERE r.type = 'R' AND r.principal_id <> 0
ORDER BY r.name;
