# Object Explorer

Expand a server to browse **Databases** (with System Databases and Snapshots), tables with **Columns** (with
`(PK, FK, type, null)` details like SSMS), **Keys**, **Constraints**, **Triggers**, **Indexes**, **Statistics**,
views, synonyms, programmability (procedures and functions with **Parameters**, database triggers, types,
sequences, assemblies), Service Broker (message types, contracts, queues, services), storage (filegroups,
partition functions and schemes, full-text catalogs), database security (users, roles, schemas), server security
(logins, server roles, credentials), server objects (linked servers, endpoints, triggers, backup devices),
replication (local publications), Always On availability groups, management (Extended Events sessions, SQL Server
logs) and SQL Server Agent (jobs, alerts, operators). Folders that don't apply to the server are hidden (Azure SQL
Database has no replication, Always On or Service Broker folders). On Azure SQL Database, where a connection only reaches the
database it logged in to, SSMW opens its own connection to each database you expand (and for completion and reports
in it), so the other databases of the logical server browse like on SQL Server — as far as the login may open them.

- Keyboard: **→** expands, **←** collapses, **F5** refreshes the focused node, **Shift+F10** opens the node's menu.
- **Right-click** a node for its actions: on tables and views **Select Top 1000 Rows** (opens a query window with
  the columns listed and runs it) and **Script as SELECT**; on views, procedures, functions and triggers **Script as
  CREATE / ALTER / DROP** (the stored definition with its `SET ANSI_NULLS` / `QUOTED_IDENTIFIER`, opened but not
  run); on tables **Script as CREATE / DROP / DROP and CREATE** (columns with types, identity (also
  `NOT FOR REPLICATION`), computed columns, defaults, collation and data masks; primary key, unique and check
  constraints; indexes with their non-default options (also disabled ones), filters, included columns, filegroups or
  partition schemes and compression; foreign keys; lock escalation). Tables SSMW can't script faithfully yet say so
  instead of producing a different table: ledger, graph, FileTable, FILESTREAM and external tables,
  `ANSI_PADDING OFF` columns, per-partition compression, ordered columnstore — and tables you lack `VIEW DEFINITION` on. DROP and CREATE is only
  offered together; a system-versioned table's DROP turns versioning off first. A table's keys, constraints (check
  and default) and indexes script on their own the same way (`ALTER TABLE … ADD CONSTRAINT` / `CREATE INDEX`, and
  `DROP CONSTRAINT IF EXISTS` / `DROP INDEX IF EXISTS`). An index also has **Rebuild**, **Reorganize** and **Disable**,
  each opening its `ALTER INDEX` statement in a query window (Rebuild enables a disabled index again). Logins and database users script as CREATE / DROP / DROP
  and CREATE too, without their password or SID: like SSMS, a SQL login (or a contained user with a password) is
  created with a random password — made up by SQL Server while the script runs, so it is never shown — and a SQL
  login starts disabled until you give it a password. Schemas, synonyms, sequences, alias and table types and database /
  server roles script the same way (roles without their members; built-in schemas and roles and CLR types say why they
  can't be scripted). SQL Server Agent jobs script with their steps, schedules and notifications as the
  `msdb` procedure calls, in one transaction that rolls back on the first error — DROP and CREATE drops the old job
  inside that transaction, so a failed create keeps it (multiserver jobs aren't scripted; reading a job's definition
  needs sysadmin or db_owner in msdb; Agent tokens such as `$(ESCAPE_SQUOTE(JOBID))` in step commands clash with
  SQLCMD mode, so run the script in plain mode). Tables and views also script as **INSERT**, **UPDATE** and
  **DELETE**, and procedures as **EXECUTE**: the values to fill in are template parameters (`<Name, nvarchar(100),>`,
  `<Search Conditions,,>`); a procedure's parameters that have a default start with it. Identity, computed, rowversion
  and GENERATED ALWAYS columns are left out (so are sparse columns when the table has a column set), a graph edge's
  `$from_id` / `$to_id` are in INSERT, and append-only ledger tables have no UPDATE or DELETE. A job script keeps its
  schedules' identity: running it where a schedule with the
  same identity exists reuses (and updates) that schedule, like SSMS's scripts. Everywhere
  **New Query** (in that database) and **Details (F7)**.
- Disabled objects are shown in italics; folders you lack permission for show as empty.
- **F7** opens *Object Explorer Details* for the selected node: its children as a
  list with details and state, a filter, and a path to walk back up; double-click (or Enter) opens a folder or
  object, and the Properties pane follows the selection.
- Selecting an object shows its **Properties** on the right (owner, dates, recovery model, size, row count, …).

## Find, filter and drag

**Filter…** on a folder's menu narrows it to names containing some text (the folder says *(filtered)*; **Remove filter**
clears it). Drag a table, view, procedure or column into a query window to drop its name. **Find** (Ctrl+Alt+F) looks for
an object by part of its name in every database you can open; a match opens its details.
