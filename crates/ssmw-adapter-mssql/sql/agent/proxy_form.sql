-- name: agent.proxy_form
-- min_version: 13
-- engines: onprem (Managed Instance has no proxies)
-- scope: server
-- permissions: sysadmin (msdb's proxy procedures take nobody else)
-- params: @name sysname (NULL: a new proxy)
-- result 1 (one row when it exists): name, credential, description, enabled
-- result 2: the subsystems it may run: name
-- result 3: who may use it: name, kind (0 login, 1 server role, 2 msdb role)
-- result 4: credentials: name
-- result 5: subsystems a proxy may run here (not T-SQL): name
-- result 6: logins but sysadmin's members: name
-- result 7: server roles: name
-- result 8: msdb roles: name
-- result 9: job steps running in it: job, step
-- result 10: every proxy: name
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
IF ISNULL(IS_SRVROLEMEMBER(N'sysadmin'), 0) = 0
	THROW 50000, N'Proxies are changed by sysadmin.', 1;
DECLARE @id int = (SELECT proxy_id FROM msdb.dbo.sysproxies WHERE name = @name);

SELECT p.name, c.name AS credential, p.description, CAST(p.enabled AS bit) AS enabled
FROM msdb.dbo.sysproxies AS p
LEFT JOIN sys.credentials AS c ON c.credential_id = p.credential_id
WHERE p.proxy_id = @id;

SELECT s.subsystem AS name
FROM msdb.dbo.sysproxysubsystem AS ps
JOIN msdb.dbo.syssubsystems AS s ON s.subsystem_id = ps.subsystem_id
WHERE ps.proxy_id = @id
ORDER BY s.subsystem;

SELECT p.name, p.kind
FROM (
	SELECT CASE l.flags WHEN 2 THEN r.name ELSE SUSER_SNAME(l.sid) END AS name, CAST(l.flags AS int) AS kind
	FROM msdb.dbo.sysproxylogin AS l
	LEFT JOIN msdb.sys.database_principals AS r ON l.flags = 2 AND r.sid = l.sid
	WHERE l.proxy_id = @id
) AS p
WHERE p.name IS NOT NULL
ORDER BY p.kind, p.name;

SELECT name FROM sys.credentials WHERE name NOT LIKE N'##%' ORDER BY name;

SELECT subsystem AS name FROM msdb.dbo.syssubsystems WHERE subsystem <> N'TSQL' ORDER BY subsystem_id;

-- sysadmin may use every proxy: msdb takes no grant to one.
SELECT TOP (5000) p.name FROM sys.server_principals AS p
WHERE p.type IN ('S', 'U', 'G', 'E', 'X') AND p.name NOT LIKE N'##%'
	AND NOT EXISTS (SELECT 1 FROM sys.server_role_members AS m
		WHERE m.member_principal_id = p.principal_id AND m.role_principal_id =
			(SELECT r.principal_id FROM sys.server_principals AS r WHERE r.name = N'sysadmin' AND r.type = 'R'))
ORDER BY p.name;

SELECT name FROM sys.server_principals WHERE type = 'R' AND name <> N'public' ORDER BY name;

SELECT name FROM msdb.sys.database_principals WHERE type = 'R' AND name <> N'public' ORDER BY name;

SELECT j.name AS job, s.step_name AS step
FROM msdb.dbo.sysjobsteps AS s
JOIN msdb.dbo.sysjobs AS j ON j.job_id = s.job_id
WHERE s.proxy_id = @id
ORDER BY j.name, s.step_id;

SELECT name FROM msdb.dbo.sysproxies ORDER BY name;
