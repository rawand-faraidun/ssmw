-- name: backup.encryptors
-- min_version: 13
-- engines: onprem, azure_mi
-- permissions: metadata visibility in master (VIEW DEFINITION on the certificate / key; sysadmin sees all). Without
--              it the list is empty and the dialog falls back to typing the name.
-- params: none
-- result: kind ('certificate' | 'asymmetric key'), name, expires (yyyy-mm-dd hh:mm:ss, certificates only),
--         private_key (MK master key, PW own password, NA none)
-- notes: BACKUP … ENCRYPTION takes a certificate in master, or an asymmetric key in master that lives in an EKM
--        provider. System certificates (##…##) are left out.
SET LOCK_TIMEOUT 5000;
SELECT
	N'certificate' AS kind,
	c.name COLLATE DATABASE_DEFAULT AS name,
	CONVERT(nvarchar(30), c.expiry_date, 120) AS expires,
	c.pvt_key_encryption_type COLLATE DATABASE_DEFAULT AS private_key
FROM master.sys.certificates AS c
WHERE c.name NOT LIKE N'##%'
UNION ALL
SELECT
	N'asymmetric key' AS kind,
	k.name COLLATE DATABASE_DEFAULT AS name,
	NULL AS expires,
	N'MK' AS private_key
FROM master.sys.asymmetric_keys AS k
WHERE k.name NOT LIKE N'##%' AND k.provider_type = N'CRYPTOGRAPHIC PROVIDER'
ORDER BY kind, name;
