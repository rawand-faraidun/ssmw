-- name: intellisense.version
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (run directly in the session's database, or through the [db].sys.sp_executesql hop)
-- permissions: VIEW DEFINITION (counts only what the login can see, like intellisense.database)
-- params: none
-- result 1: version — changes when an object intellisense.database lists (same types, temp objects left out) or a
--           schema or user-defined type the login can see is created, altered, renamed or dropped. One scan of the
--           objects: count, latest modify_date and an order-free checksum (catches clock steps back and swaps the
--           count and maximum can't see); BINARY_CHECKSUM so case-only renames count too.
SET LOCK_TIMEOUT 5000;

SELECT CONCAT(
	COUNT_BIG(*), N'|',
	CONVERT(nvarchar(33), MAX(o.modify_date), 126), N'|',
	CHECKSUM_AGG(BINARY_CHECKSUM(o.object_id, o.modify_date)), N'|',
	(SELECT CONCAT(COUNT_BIG(*), N'.', CHECKSUM_AGG(s.schema_id)) FROM sys.schemas AS s), N'|',
	(SELECT CHECKSUM_AGG(BINARY_CHECKSUM(t.user_type_id, t.name)) FROM sys.types AS t WHERE t.is_user_defined = 1)
) AS version
FROM sys.objects AS o
WHERE o.is_ms_shipped = 0
	AND o.type IN ('U', 'V', 'P', 'PC', 'FN', 'FS', 'IF', 'TF', 'FT', 'SN')
	-- Temp tables and table variables of every session live in tempdb; they'd change the version all the time.
	AND o.name NOT LIKE N'#%';
