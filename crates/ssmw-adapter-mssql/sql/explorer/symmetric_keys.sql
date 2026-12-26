-- name: explorer.symmetric_keys
-- min_version: 13
-- scope: database
-- permissions: only keys the connection owns or has a permission on (VIEW DEFINITION) show
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
-- The database master key (##MS_DatabaseMasterKey##) and SQL Server's other ##MS_ keys aren't listed.
SELECT k.name, CAST(NULL AS sysname) AS schema_name, CAST(k.symmetric_key_id AS bigint) AS object_id,
	CONCAT(k.algorithm_desc, N' ', k.key_length) AS detail, CAST(0 AS tinyint) AS state
FROM sys.symmetric_keys AS k
WHERE k.name NOT LIKE N'##MS[_]%'
ORDER BY k.name;
