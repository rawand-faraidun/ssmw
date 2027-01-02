---
name: ssmw-catalog-queries
description: How to write SSMW's metadata/DMV/catalog queries against SQL Server — file layout, version gating, parameters and quoting, permissions, Azure SQL differences, multi-result-set batching and conformance tests. Use when adding or changing any SQL that SSMW itself sends to SQL Server.
---

# Catalog & DMV queries

## Layout

- One query per file: `crates/ssmw-adapter-mssql/sql/<area>/<name>.sql` (e.g. `explorer/tables.sql`, `backup/history.sql`), loaded with `include_str!` through a `queries.rs` registry.
- Header comment in every file:
  ```sql
  -- name: explorer.tables
  -- min_version: 13        -- SQL Server 2016 (major version number)
  -- engines: onprem, azure_db, azure_mi
  -- permissions: VIEW DEFINITION on database
  -- params: @schema_id int NULL
  ```
- Version variants: `tables.sql` + `tables.v16.sql` (used when major ≥ 16). The registry picks the highest variant ≤ server version and respects `engines` (from `SERVERPROPERTY('EngineEdition')`: 5 = Azure SQL DB, 8 = Managed Instance).

## Rules

1. **Parameters, never concatenation.** Values go through `sp_executesql` parameters. When an identifier must be embedded (e.g. `USE`, three-part names), use `ssmw_tsql::quote_ident` (QUOTENAME semantics: `]` doubled, max 128 chars) — never hand-roll.
2. **Read committed, no locking surprises.** Catalog views are fine; avoid `NOLOCK` hints; for heavy DMVs add `OPTION (RECOMPILE)` only if needed; set `SET LOCK_TIMEOUT` in the explorer pool so metadata never waits behind DDL forever.
3. **Least privilege.** Queries must degrade gracefully when the login lacks `VIEW SERVER STATE`/`VIEW DEFINITION`: return empty/partial plus a typed "insufficient permission" marker, never fail the whole tree.
4. **Stable columns.** Select explicit columns with explicit aliases in `snake_case`; map by name, not position. Include `object_id`/`principal_id` etc. so the UI can address objects.
5. **Batch when it saves round trips.** IntelliSense metadata = one batch returning several result sets (schemas, objects, columns, parameters). Keep each result set's shape documented in the header.
6. **Cross-database.** Prefer running in the target DB context (connection's database or `USE` via quoted name) over `[db].sys.*` three-part names when many DBs are touched; for server-wide lists use `sys.databases` and skip databases that are not `ONLINE` or that the login can't access (`HAS_DBACCESS`).
7. **Azure SQL DB**: no `msdb` jobs, no `BACKUP`, no server-level `sys.server_*` for contained users; gate with `engines`.
8. **Collations.** Catalog views use the catalog collation; mixing their string columns with literals or other databases' strings (UNION, VALUES, CASE, comparisons) raises error 451/468. Add `COLLATE DATABASE_DEFAULT` to catalog string columns in such expressions.
9. **Temporal values** come back as driver-specific types; return dates as `CONVERT(nvarchar(30), …, 120)`.
10. **Linux**: paths and `sys.dm_os_host_info.host_platform`; never assume `C:\`.

## Tests

- Every query has a conformance test in `crates/ssmw-adapter-mssql/tests/` run against the seeded fixtures on 2019/2022/2025 (`SSMW_TEST_SQL_SERVER=localhost,1433 cargo nextest run -p ssmw-adapter-mssql`; tests skip themselves when the variable is unset).
- A permission test runs it as the low-privilege fixture login.
- `tsql-reviewer` reviews new/changed query files.
