-- name: explorer.contracts
-- min_version: 11
-- engines: onprem, azure_mi
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
-- notes: the built-in DEFAULT and http://schemas.microsoft.com/SQL/… contracts are left out.
SELECT c.name, CAST(NULL AS sysname) AS schema_name, CAST(c.service_contract_id AS bigint) AS object_id,
	CAST(NULL AS nvarchar(1)) AS detail, CAST(0 AS tinyint) AS state
FROM sys.service_contracts AS c
WHERE c.name NOT LIKE N'http://schemas.microsoft.com/SQL/%' AND c.name <> N'DEFAULT'
ORDER BY c.name;
