-- name: explorer.asymmetric_keys
-- min_version: 13
-- scope: database
-- permissions: only keys the connection owns or has a permission on (VIEW DEFINITION) show
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT k.name, CAST(NULL AS sysname) AS schema_name, CAST(k.asymmetric_key_id AS bigint) AS object_id,
	CONCAT(k.algorithm_desc, IIF(k.pvt_key_encryption_type = 'NA', N', public key only', NULL)) AS detail,
	CAST(0 AS tinyint) AS state
FROM sys.asymmetric_keys AS k
WHERE k.name NOT LIKE N'##MS[_]%'
ORDER BY k.name;
