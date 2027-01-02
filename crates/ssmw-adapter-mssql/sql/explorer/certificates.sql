-- name: explorer.certificates
-- min_version: 13
-- scope: database
-- permissions: only certificates the connection owns or has a permission on (VIEW DEFINITION) show
-- result: name, schema_name, object_id, detail (expiry date; "expired" past it), state (0 normal, 1 disabled, 2 offline,
--         3 restoring, 4 read-only, 5 single-user: an expired one shows as disabled)
SELECT c.name, CAST(NULL AS sysname) AS schema_name, CAST(c.certificate_id AS bigint) AS object_id,
	CONCAT(IIF(c.expiry_date < SYSUTCDATETIME(), N'expired ', N'expires '), CONVERT(char(10), c.expiry_date, 23)) AS detail,
	CAST(IIF(c.expiry_date < SYSUTCDATETIME(), 1, 0) AS tinyint) AS state
FROM sys.certificates AS c
WHERE c.name NOT LIKE N'##MS[_]%'
ORDER BY c.name;
