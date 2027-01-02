-- name: explorer.scoped_credentials
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database
-- permissions: CONTROL on the database to see them
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT c.name, CAST(NULL AS sysname) AS schema_name, CAST(c.credential_id AS bigint) AS object_id,
	c.credential_identity AS detail, CAST(0 AS tinyint) AS state
FROM sys.database_scoped_credentials AS c
ORDER BY c.name;
