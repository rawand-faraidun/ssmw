-- name: query.open_transactions
-- min_version: 13
-- engines: onprem, azure_db, azure_mi
-- permissions: none
-- result: one row; none under SET NOEXEC / PARSEONLY / FMTONLY ON
SELECT CAST(@@TRANCOUNT AS int) AS open_transactions;
