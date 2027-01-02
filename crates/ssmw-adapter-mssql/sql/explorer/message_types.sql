-- name: explorer.message_types
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
-- notes: the built-in DEFAULT and http://schemas.microsoft.com/SQL/… types are left out.
SELECT m.name, CAST(NULL AS sysname) AS schema_name, CAST(m.message_type_id AS bigint) AS object_id,
	LOWER(m.validation_desc) AS detail, CAST(0 AS tinyint) AS state
FROM sys.service_message_types AS m
WHERE m.name NOT LIKE N'http://schemas.microsoft.com/SQL/%' AND m.name <> N'DEFAULT'
ORDER BY m.name;
