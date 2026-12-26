-- name: server.configurations
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: any login (reading sys.configurations); changing needs ALTER SETTINGS
-- params: none
-- result: every server configuration option by name: configuration_id, name, value (configured), value_in_use
--         (running), minimum, maximum, description, is_dynamic (applies at RECONFIGURE, else at the next restart),
--         is_advanced (needs 'show advanced options' to change), can_alter (ALTER SETTINGS)
SET LOCK_TIMEOUT 5000;
SELECT
	c.configuration_id,
	c.name,
	CAST(c.value AS bigint) AS value,
	CAST(c.value_in_use AS bigint) AS value_in_use,
	CAST(c.minimum AS bigint) AS minimum,
	CAST(c.maximum AS bigint) AS maximum,
	CAST(c.description AS nvarchar(255)) AS description,
	c.is_dynamic,
	c.is_advanced,
	CAST(ISNULL(HAS_PERMS_BY_NAME(NULL, NULL, N'ALTER SETTINGS'), 0) AS bit) AS can_alter
FROM sys.configurations AS c
ORDER BY c.name;
