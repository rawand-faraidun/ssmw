-- name: server.linked_server_form
-- min_version: 13
-- engines: onprem, azure_mi (Azure SQL Database has no linked servers)
-- permissions: sys.servers and sys.linked_logins rows show with ALTER ANY LINKED SERVER (or for servers this login
--              may use); mappings need ALTER ANY LOGIN to change
-- params: @name sysname (NULL: a new one)
-- result: 1) the linked server, one row (none: new, or not visible): name, product, provider, data_source, location,
--            provider_string (as stored: the adapter leaves a password out), catalog, the options
--         2) its login mappings: local (NULL: every other login), uses_self, remote_name
--         3) local logins a mapping can be for: name
--         4) one row: linux, managed_instance, can_alter (ALTER ANY LINKED SERVER), can_map (ALTER ANY LOGIN),
--            name_taken (any sys.servers row has the name), native_client (before 2019, whose setup brought
--            MSOLEDBSQL: SQLNCLI is the provider that is always there, and on Linux the only one accepted),
--            can_promote (2017 for Linux refuses transaction promotion, error 7224)
SET NOCOUNT ON;
SET LOCK_TIMEOUT 5000;
DECLARE @id int = (SELECT server_id FROM sys.servers WHERE name = @name AND is_linked = 1);

SELECT s.name, s.product, s.provider, s.data_source, s.location, s.provider_string, s.catalog,
	s.is_remote_login_enabled AS rpc, s.is_rpc_out_enabled AS rpc_out, s.is_data_access_enabled AS data_access,
	s.is_collation_compatible AS collation_compatible, s.uses_remote_collation AS use_remote_collation,
	s.collation_name, s.connect_timeout, s.query_timeout, s.lazy_schema_validation,
	s.is_remote_proc_transaction_promotion_enabled AS promotion
FROM sys.servers AS s
WHERE s.server_id = @id;

SELECT IIF(l.local_principal_id = 0, NULL, SUSER_NAME(l.local_principal_id)) AS local,
	l.uses_self_credential AS uses_self, l.remote_name
FROM sys.linked_logins AS l
WHERE l.server_id = @id
ORDER BY IIF(l.local_principal_id = 0, 1, 0), local;

SELECT TOP (5000) name FROM sys.server_principals
WHERE type IN ('S', 'U', 'G', 'E', 'X') AND name NOT LIKE N'##%'
ORDER BY name;

SELECT CAST(IIF(@@VERSION LIKE N'%Linux%', 1, 0) AS bit) AS linux,
	CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) = 8, 1, 0) AS bit) AS managed_instance,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY LINKED SERVER'), 0) AS bit) AS can_alter,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER ANY LOGIN'), 0) AS bit) AS can_map,
	-- Any server of that name: the instance's own row, a remote server or a linked one.
	CAST(IIF(EXISTS (SELECT 1 FROM sys.servers WHERE name = @name), 1, 0) AS bit) AS name_taken,
	-- Managed Instance says 12, whatever it runs.
	CAST(IIF(CAST(SERVERPROPERTY('EngineEdition') AS int) <> 8
		AND CAST(SERVERPROPERTY('ProductMajorVersion') AS int) < 15, 1, 0) AS bit) AS native_client,
	CAST(IIF(@@VERSION LIKE N'%Linux%' AND CAST(SERVERPROPERTY('EngineEdition') AS int) <> 8
		AND CAST(SERVERPROPERTY('ProductMajorVersion') AS int) < 15, 0, 1) AS bit) AS can_promote;
