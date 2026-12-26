-- name: edit.result_source
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- scope: database (the window's: names in the statement resolve there)
-- permissions: whatever compiling the statement needs; it is compiled, not run (sys.dm_exec_describe_first_result_set),
--              though remote sources would be asked for their metadata: the browser doesn't send batches with them
-- params: @tsql nvarchar(max) — the batch that produced the result
-- result 1 (the first result set's columns in order): name, system_type_name (to check the description against
--           the result that arrived), is_hidden (browse mode adds the key columns the statement leaves out), source_server (a linked server), source_database, source_schema, source_table,
--           source_column (NULL for expressions), error_number (the statement can't be described: one row)
-- notes: browse mode (1) names base tables, also through views. A batch whose first result set depends on the code
--        path, or that uses temporary tables, comes back as an error row: the result stays read-only.
SET LOCK_TIMEOUT 5000;
SELECT
	d.name,
	d.system_type_name,
	d.is_hidden,
	d.source_server,
	d.source_database,
	d.source_schema,
	d.source_table,
	d.source_column,
	d.error_number
FROM sys.dm_exec_describe_first_result_set(@tsql, NULL, 1) AS d
ORDER BY d.column_ordinal;
