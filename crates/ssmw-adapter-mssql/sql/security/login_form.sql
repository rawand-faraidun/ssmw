-- name: security.login_form
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL Database has no Logins folder)
-- scope: server
-- permissions: VIEW ANY DEFINITION (without it a login sees only its own row; LOGINPROPERTY's lock and
--              must-change state need VIEW on the login, else read as 0; sys.credentials needs it or ALTER ANY
--              CREDENTIAL, else the mapped credential reads as none). Changing logins (not this query) needs ALTER ANY
--              LOGIN, GRANT / DENY CONNECT SQL securityadmin or CONTROL SERVER, a mapped credential ALTER ANY
--              CREDENTIAL, and a sysadmin login's changes CONTROL SERVER. User Mapping reads other users with ALTER
--              ANY USER or VIEW DEFINITION in each database (without, they read as none: such rows are marked 3);
--              changing them needs ALTER ANY USER there.
-- params: @name sysname (NULL: a new login — only the lists), @only nvarchar(max) (NULL: every database for User
--         Mapping, else only those named as |name|name|)
-- result: 1) the login, at most one row: name, type, default_database, default_language, is_disabled, check_policy,
--            check_expiration, must_change, locked, connect_granted, connect_denied, credential, mapped_to,
--            built_in
--         2) databases: name   3) languages: name   4) credentials: name
--         5) User Mapping: database, user_name, default_schema, note — every online database this connection may
--            open (HAS_DBACCESS), the login's user there found by SID (dbo where it owns the database). note: 0 its
--            users can be changed, 1 read-only (also snapshots, standby, readable secondaries), 2 single user (not
--            opened: it would take the one connection), 3 no ALTER ANY USER there, 4 its catalog couldn't be read
--         6) Server Roles: name, member — every server role but public (fixed, user-defined, then ##MS_…##);
--            without VIEW ANY DEFINITION fixed roles' members still show, user-defined roles and who is in them
--            don't. Changing membership (not this query) needs, for a user-defined role, ALTER ANY SERVER ROLE,
--            ALTER on it or CONTROL SERVER; for a fixed role, membership in it or sysadmin.
-- Never the password hash or the SID. Only the CREDENTIAL = mapping is read (not EKM credentials added with ADD
-- CREDENTIAL, which NO CREDENTIAL leaves alone).
SET LOCK_TIMEOUT 5000;
SELECT p.name, p.type, p.default_database_name AS default_database, p.default_language_name AS default_language,
	p.is_disabled, CAST(ISNULL(sl.is_policy_checked, 0) AS bit) AS check_policy,
	CAST(ISNULL(sl.is_expiration_checked, 0) AS bit) AS check_expiration,
	CAST(IIF(p.type = 'S', ISNULL(CAST(LOGINPROPERTY(p.name, N'IsMustChange') AS int), 0), 0) AS bit) AS must_change,
	CAST(IIF(p.type = 'S', ISNULL(CAST(LOGINPROPERTY(p.name, N'IsLocked') AS int), 0), 0) AS bit) AS locked,
	CAST(IIF(EXISTS (
		SELECT 1 FROM sys.server_permissions AS sp
		WHERE sp.grantee_principal_id = p.principal_id AND sp.type = 'COSQ' AND sp.state IN ('G', 'W')
	), 1, 0) AS bit) AS connect_granted,
	CAST(IIF(EXISTS (
		SELECT 1 FROM sys.server_permissions AS sp
		WHERE sp.grantee_principal_id = p.principal_id AND sp.type = 'COSQ' AND sp.state = 'D'
	), 1, 0) AS bit) AS connect_denied,
	cr.name AS credential,
	COALESCE(c.name, k.name) AS mapped_to,
	CAST(IIF(p.principal_id = 1 OR p.name LIKE N'##%##', 1, 0) AS bit) AS built_in
FROM sys.server_principals AS p
LEFT JOIN sys.sql_logins AS sl ON sl.principal_id = p.principal_id
LEFT JOIN sys.credentials AS cr ON cr.credential_id = p.credential_id
LEFT JOIN master.sys.certificates AS c ON p.type = 'C' AND c.sid = p.sid
LEFT JOIN master.sys.asymmetric_keys AS k ON p.type = 'K' AND k.sid = p.sid
WHERE @name IS NOT NULL AND p.name = @name AND p.type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K');

SELECT name FROM sys.databases ORDER BY name;

SELECT name FROM sys.syslanguages ORDER BY name;

SELECT name FROM sys.credentials ORDER BY name;

DECLARE @sid varbinary(85) = (
	SELECT sid FROM sys.server_principals
	WHERE @name IS NOT NULL AND name = @name AND type IN ('S', 'U', 'G', 'E', 'X', 'C', 'K')
);
DECLARE @mapped TABLE (
	database_name sysname NOT NULL, user_name sysname NULL, default_schema sysname NULL, note tinyint NOT NULL
);
DECLARE @db sysname, @note tinyint, @proc nvarchar(300);
-- sys.databases waits behind CREATE / RESTORE / ALTER DATABASE, and an error in it would lose the page: read once.
DECLARE @open TABLE (name sysname NOT NULL, note tinyint NOT NULL);
SET LOCK_TIMEOUT 5000;
INSERT @open (name, note)
	SELECT name, CAST(CASE
		WHEN user_access = 1 THEN 2
		WHEN is_read_only = 1 OR is_in_standby = 1 OR source_database_id IS NOT NULL
			OR DATABASEPROPERTYEX(name, 'Updateability') = 'READ_ONLY' THEN 1
		ELSE 0 END AS tinyint)
	FROM sys.databases
	WHERE state = 0 AND HAS_DBACCESS(name) = 1 AND (@only IS NULL OR CHARINDEX(N'|' + name + N'|', @only) > 0);
-- One blocked catalog shouldn't hold the page for long.
SET LOCK_TIMEOUT 1000;
DECLARE mapping_databases CURSOR LOCAL FAST_FORWARD FOR SELECT name, note FROM @open ORDER BY name;
OPEN mapping_databases;
FETCH NEXT FROM mapping_databases INTO @db, @note;
WHILE @@FETCH_STATUS = 0
BEGIN
	IF @note = 2
		INSERT @mapped (database_name, note) VALUES (@db, 2);
	ELSE
	BEGIN
		-- The same text in every database (run there, so the permission is that database's).
		SET @proc = QUOTENAME(@db) + N'.sys.sp_executesql';
		BEGIN TRY
			INSERT @mapped (database_name, user_name, default_schema, note)
			EXEC @proc N'SELECT @db, u.name, u.default_schema_name,
	CAST(IIF(@note > 0, @note, IIF(ISNULL(HAS_PERMS_BY_NAME(NULL, N''DATABASE'', N''ALTER ANY USER''), 0) = 1, 0, 3))
		AS tinyint)
FROM (VALUES (1)) AS one (x)
OUTER APPLY (
	SELECT TOP (1) dp.name, dp.default_schema_name FROM sys.database_principals AS dp
	WHERE dp.sid = @sid AND dp.type IN (''S'', ''U'', ''G'', ''E'', ''X'', ''C'', ''K'')
	ORDER BY dp.principal_id
) AS u;', N'@db sysname, @sid varbinary(85), @note tinyint', @db = @db, @sid = @sid, @note = @note;
		END TRY
		BEGIN CATCH
			INSERT @mapped (database_name, note) VALUES (@db, 4);
		END CATCH;
	END;
	FETCH NEXT FROM mapping_databases INTO @db, @note;
END;
CLOSE mapping_databases;
DEALLOCATE mapping_databases;

SELECT database_name AS [database], user_name, default_schema, note FROM @mapped ORDER BY database_name;

SET LOCK_TIMEOUT 5000;
SELECT r.name, CAST(IIF(EXISTS (
	SELECT 1 FROM sys.server_role_members AS m
	JOIN sys.server_principals AS p ON p.principal_id = m.member_principal_id
	WHERE m.role_principal_id = r.principal_id AND @sid IS NOT NULL AND p.sid = @sid
), 1, 0) AS bit) AS member
FROM sys.server_principals AS r
WHERE r.type = 'R' AND r.principal_id <> 2
ORDER BY IIF(r.name LIKE N'##%##', 1, 0), r.name;
