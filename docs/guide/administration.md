# Servers and databases

Every page here shows its change as T-SQL with **Open as script**, and **Apply** or **Save** runs it. Changing needs the
role *operator* in SSMW, where it has accounts, and the permission on SQL Server that is named with each page.

## Server properties

**Properties** on the server opens Server Properties: its name, edition, version, operating system, processors,
memory, collation, start time and features, and its settings by topic — memory (minimum and maximum server memory),
processors (worker threads), security (authentication mode and login auditing, cross-database ownership chaining, C2
and Common Criteria), connections (maximum connections, remote access and query timeout, the default connection
options as checkboxes), and database defaults (index fill factor, backup compression and checksum, media retention,
recovery interval, the default data, log and backup folders). Each setting shows its running value when that differs,
and whether it needs a restart. Server configuration options change through `sp_configure` (the same script as
Server Configuration, which lists every option); authentication, login auditing and the default folders are registry
values on SQL Server for Windows, written with `xp_instance_regwrite` by a sysadmin and applied after a restart — on
Linux they show with the `mssql-conf` command to use instead, and Managed Instance keeps them itself. Switching to
Windows authentication only warns that SQL Server logins can't sign in after the restart.

## Database properties

**Properties** on a database opens the Database Properties page: its state, owner, creation date, size and space
available, collation, other sessions in it and its last full, differential and log backups; its files and filegroups; and its options — owner, recovery model, compatibility level, page verify, who may connect, target
recovery time, delayed durability, and the on / off settings (automatic close, shrink and statistics, read committed
snapshot and snapshot isolation, the ANSI and other SQL settings, cursors, forced parameterization, containment,
read-only); change tracking (on / off, how long changes are kept, automatic cleanup, how many tables track
changes) and Query Store (mode, capture, size, write interval, statistics interval, how long queries are kept, plans
per query, size-based cleanup, wait statistics; a warning when it turned read-only because it is full). Files can be added
(data files to a filegroup, log files), grown, given a maximum size, growth or a new logical name, and removed once
empty; filegroups can be added, made the default, read-only or set to grow all their files together, and removed once
they have no files. Changing them
builds `ALTER DATABASE` statements for only what changed, in an order that works (leaving
single-user or read-only first, entering them last); **Open as script** shows them and **Apply** runs them in a query
window. Changes that need the database to themselves (read committed snapshot, read-only, access, containment) fail
at once while others use it, unless **Close existing connections** is ticked, which rolls their work back. The page
warns when leaving full recovery breaks the log backup chain and when a new compatibility level clears cached plans.
A database that isn't online, a database snapshot, and on Azure SQL Database the settings Azure keeps to itself only
show; in an availability group or mirrored, the recovery model, access and read-only state stay as they are.

## Database tasks

A database's menu has **Rename…** and **Delete…**, and its **Tasks** submenu **Take Offline / Bring Online…**,
**Shrink…** and **Detach…**; the *Databases* folder has **Attach…**. Each opens a page that shows what the task touches (state,
size, other sessions, last full backup, the files) and builds the statement; **Open as script** shows it, the button
runs it in a query window, and deleting, detaching and taking offline always ask first (**Refresh** shows the
result). With **Close existing connections** the
database goes single-user (rolling the others' work back) for the task and back to multi-user if it fails; without
it, a task that needs the database to itself fails at once. Rename leaves file and logical file names as they are.
Delete asks you to type the name, warns when the database was never backed up or isn't online (its files then stay
on disk), and deletes its backup history in msdb only after the drop worked. Shrink releases unused space at the end
(nothing moves) or, if asked, moves pages to leave a percentage free; one file can also be shrunk to a size or
emptied into its filegroup's other files. Detach lists the files to note for attaching again. Attach takes the primary
data file and the others picked on the server (or makes a new log file for a database that was shut down cleanly),
a name and an owner. SQL Server's own databases, databases in an availability group, mirrored, published or with
snapshots can't be taken offline, renamed, detached or deleted; Azure has no offline, detach or attach.

## Linked servers

**New Linked Server…** on *Server Objects → Linked Servers* and **Properties** on a linked server open the Linked
Server page: another SQL Server by its network name, or a provider (SQL Server's own OLE DB provider, `SQLNCLI` before
SQL Server 2019; on Windows also ODBC's) with its data source, location, catalog and provider string; how local logins
sign in there — as themselves, as a remote login with a password, or without a security context, for one login or
every other login (a new linked server starts with no mapping, so nobody signs in until one says so); and the server
options (data access, RPC and RPC out, collation, timeouts, lazy schema validation, distributed transaction promotion,
which SQL Server 2017 for Linux doesn't have). Saving runs on the server as a plain batch: remote passwords, and a
provider string (which may hold one), never go through a query window, and **Open as script** shows `<password>` in
their place; a provider string that holds a password isn't shown back. A remote login's stored password stays unless a
new one is typed. **Test connection** tries it as your login's mapping signs in, and **Delete…** drops it with its
mappings. How a linked server is reached doesn't change once it is added.
SQL Server 2025's provider encrypts by default, so a remote server without a trusted certificate needs
`TrustServerCertificate=yes` in the provider string.

## Resource Governor

*Management › Resource Governor* (Enterprise and Developer editions, Standard from SQL Server 2025, Managed
Instance) › **Properties** shows whether it is on, the classifier function (a schema-bound function in master that
returns a workload group's name), the resource pools (CPU, memory and IOPS limits) and the workload groups (their pool,
importance and request limits). `internal` can't be changed and `default` can't go; a pool's or group's name is set
when it is added. **Apply** runs `CREATE` / `ALTER` / `DROP RESOURCE POOL` and `WORKLOAD GROUP`, the classifier and
`ALTER RESOURCE GOVERNOR RECONFIGURE` (or `DISABLE`) in a query window, in an order SQL Server takes: minimums that go
down first (together they never pass 100%), then new pools, groups moved before an old pool goes. A memory grant under
1% shows as 0 and stays unless you change it. Reading the page needs `VIEW ANY DEFINITION`. These statements can't run in a transaction: if one is refused, the ones before
it stay done, and the page keeps the changes that are left. Changes made while it is off wait for it to be turned on;
when changes wait for `RECONFIGURE`, **Apply** runs it. A removed pool's groups go to `default`. SSMS's Enable, Disable
and Reconfigure menu items are the page's check box and **Apply**.
