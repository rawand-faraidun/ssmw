-- name: explorer.fulltext_catalogs
-- min_version: 11
-- scope: database
-- result: name, schema_name, object_id, detail, state (0 normal, 1 disabled, 2 offline, 3 restoring, 4 read-only, 5 single-user)
SELECT c.name, CAST(NULL AS sysname) AS schema_name, CAST(c.fulltext_catalog_id AS bigint) AS object_id,
	IIF(c.is_default = 1, N'default', NULL) AS detail, CAST(0 AS tinyint) AS state
FROM sys.fulltext_catalogs AS c
ORDER BY c.name;
