-- name: server.mail_form
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL Database has no msdb)
-- permissions: sysadmin (msdb's Database Mail tables, accounts and their SMTP servers)
-- result: 1) one row: available (not Express), enabled (Database Mail XPs), started (its queue takes messages)
--         2) accounts: account_id, name, description, email_address, display_name, replyto_address, servername, port,
--            enable_ssl, use_default_credentials, username (NULL: no sign-in)
--         3) profiles: profile_id, name, description, is_public, is_default
--         4) their accounts in order: profile_id, account
--         5) system parameters: paramname, paramvalue, description
--         6) the latest 100 messages, newest first: mailitem_id, profile, recipients, subject, sent_status,
--            requested, sent
--         7) the latest 100 log lines, newest first: log_id, event_type, logged, description, mailitem_id
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
IF IS_SRVROLEMEMBER(N'sysadmin') <> 1
	THROW 50000, N'Database Mail settings need the sysadmin role.', 1;
DECLARE @available bit = IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 4, 0, 1);

SELECT @available AS available,
	CAST(ISNULL((SELECT CAST(value_in_use AS int) FROM sys.configurations WHERE name = N'Database Mail XPs'), 0) AS bit)
		AS enabled,
	CAST(IIF(EXISTS (SELECT 1 FROM msdb.sys.service_queues WHERE name = N'ExternalMailQueue'
		AND is_receive_enabled = 1), 1, 0) AS bit) AS started;

SELECT a.account_id, a.name, a.description, a.email_address, a.display_name, a.replyto_address, s.servername, s.port,
	s.enable_ssl, s.use_default_credentials, NULLIF(s.username, N'') AS username
FROM msdb.dbo.sysmail_account AS a
JOIN msdb.dbo.sysmail_server AS s ON s.account_id = a.account_id AND s.servertype = N'SMTP'
WHERE @available = 1
ORDER BY a.name;

SELECT p.profile_id, p.name, p.description,
	CAST(IIF(pp.profile_id IS NULL, 0, 1) AS bit) AS is_public, ISNULL(pp.is_default, CAST(0 AS bit)) AS is_default
FROM msdb.dbo.sysmail_profile AS p
LEFT JOIN msdb.dbo.sysmail_principalprofile AS pp ON pp.profile_id = p.profile_id AND pp.principal_sid = 0x00
WHERE @available = 1
ORDER BY p.name;

SELECT pa.profile_id, a.name AS account
FROM msdb.dbo.sysmail_profileaccount AS pa
JOIN msdb.dbo.sysmail_account AS a ON a.account_id = pa.account_id
WHERE @available = 1
ORDER BY pa.profile_id, pa.sequence_number, a.name;

SELECT paramname, paramvalue, description
FROM msdb.dbo.sysmail_configuration
WHERE @available = 1
ORDER BY paramname;

SELECT TOP (100) i.mailitem_id, ISNULL(p.name, N'') AS profile, i.recipients, i.subject, i.sent_status,
	CONVERT(nvarchar(19), i.send_request_date, 120) AS requested, CONVERT(nvarchar(19), i.sent_date, 120) AS sent
FROM msdb.dbo.sysmail_allitems AS i
LEFT JOIN msdb.dbo.sysmail_profile AS p ON p.profile_id = i.profile_id
WHERE @available = 1
ORDER BY i.mailitem_id DESC;

SELECT TOP (100) l.log_id, l.event_type, CONVERT(nvarchar(19), l.log_date, 120) AS logged, l.description,
	l.mailitem_id
FROM msdb.dbo.sysmail_event_log AS l
WHERE @available = 1
ORDER BY l.log_id DESC;
