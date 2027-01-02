# Monitoring

## Activity Monitor

Open it from a server's menu in Object Explorer, from the Tools menu or from the search (F1). It refreshes every 5 seconds while
its tab is in front (choose 2–30 seconds, or pause; F5 refreshes at once).

- **Overview** graphs CPU, waiting tasks, database I/O and batch requests over the last few minutes.
- When a session holds up others, a bar names it and who waits for it, with its statement and **Kill**. **All
  chains** opens the **Blocking** tab: every session holding up others, with who waits for it indented beneath, and
  who waits for those.
- **Processes** lists the user sessions: filter by login, host or database, or show the blocked ones only. Choose a
  session to see its statement, open it in a query window, look at its **Live plan** or kill it (a kill asks first and
  checks that the session is still the same one).
- **Resource waits**, **Data file I/O** and **Recent expensive queries** show where the server waits, each file's
  throughput and latency, and the statements that cost the most lately.
- **Active expensive queries** lists the requests running now, most CPU first: elapsed time, CPU (in all and per
  second since the last refresh), reads, writes, rows and memory granted. Choose one to see its session and live plan;
  its query opens in a query window.
- **Locks** (not in SSMS's Activity Monitor) lists the locks each session holds or waits for, waiting ones first,
  with the session a waiting lock is held up by. Locks of one session on the same object with the same mode and
  status are counted together, so a statement holding thousands of key locks is one row. The shared lock every
  connection holds on its database is left out unless you ask for it. Choose a row to see its session.
- Seeing other logins' sessions and the locks needs the VIEW SERVER STATE permission; killing needs ALTER ANY
  CONNECTION.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/activity-dark.webp">
  <img src="../images/activity-light.webp" alt="Activity Monitor: graphs, sessions and what they wait for">
</picture>

## Query Store

Open it from a database's menu in Object Explorer, from the Tools menu or from the search (F1). Choose what to rank
by (duration, CPU time or logical reads) and the window (the last hour, day, week or month). Times are UTC.

- **Top resource consumers** lists the queries with the highest totals in the window.
- **Regressed queries** lists those whose average got worse in the window than in the history before it (a week, or
  four windows when that is longer), with both averages and how many times worse. They are ranked by the extra work
  the regression cost in the window (how much the average grew, times the runs), so a single slow run doesn't outrank
  a small slowdown that runs all day. Unlike SSMS, the history ends where the window starts. Query Store keeps its
  statistics in intervals (an hour by default) and an interval counts in the window it ends in, so the last hour
  really covers the open interval and the one before it.
- **Queries with forced plans** lists every query with a forced plan, whether it ran in the window or not.
- **Tracked query** shows one query by its id; **Track this query** on a query's plans picks it.
- **Query wait statistics** shows what queries waited on in the window, by category (CPU, lock, buffer I/O…), with each
  category's share. Choose a category to list the 25 queries that waited on it most. Query Store keeps wait
  statistics from SQL Server 2017 on; when a database has stopped capturing them, the report says so and can script
  turning it back on.
- Choose a query to see its plans with their statistics; a plan can be forced or unforced (asking first), or scripted.
  **Compare with** puts another of its plans beside the chosen one: the properties that differ (degree of
  parallelism, memory grant, cardinality estimation model, cost…; **Only differences** off shows all of them), the
  operators one plan has more of (an index seek that became a scan shows as one less and one more), and both
  drawings, with the operators the other plan lacks outlined.
- When Query Store is off, **Script turning it on** opens the `ALTER DATABASE` in a query window.

## Reports

**Reports** on a database's menu in Object Explorer shows where its space goes and how its indexes are used;
**Server reports** on a server's menu, which queries cost the most.

- **Disk usage**: the data files' space (data, indexes, other, free), the largest tables as bars, each file's size,
  use and growth, and every table's rows and space.
- **Indexes**: each index's size, how often it is read and written, and when last used. **Measure fragmentation**
  reads the upper levels of every index; then **Script suggested maintenance** opens the `ALTER INDEX` statements the
  usual thresholds suggest (reorganize at 5–30 %, rebuild above) in a query window.
- **Server reports** on a server's menu (or in the Tools menu) has four tabs. Each reads when it is first opened and
  keeps what it read (**Refresh** reads again). They need the Operator role, and on the server VIEW SERVER STATE (or
  VIEW SERVER PERFORMANCE STATE from SQL Server 2022; on Azure SQL Database, VIEW DATABASE STATE, and only that
  database is read).
  - **Dashboard**: when the server started, its processors and memory, user sessions, running and blocked requests,
    and each database's share of CPU and logical reads (from the plan cache) and of file reads, writes and I/O waits
    (since the server started).
  - **Top queries**: the 50 statements in the plan cache that cost the most, by average or total CPU time, I/O
    (logical reads + writes) or duration, with what they cost since they were cached. A statement's text opens it in a
    query window, in its database. Only what is still cached counts: a restart or memory pressure empties the cache.
  - **Memory**: the server's memory counters (in use, target, database cache, stolen, page life expectancy, memory
    grants) and the memory clerks holding most. **Count buffer pages** adds how much of each database is in memory;
    it reads a row per page, so on a server with hundreds of GB it takes minutes.
  - **Schema changes**: objects created, altered and dropped, newest first, as the default trace kept them (five
    files of 20 MB: on a busy server, the last hours). When an older file can't be read, for example after SQL Server
    crashed, only the changes since its last start are listed, and the page says so. Filter by database or by object,
    login or application. It needs ALTER TRACE; Azure SQL Database has no default trace.
- **CSV** and **Excel** beside a table save it as shown, in its sort order, as `<database> - <report>`. Sizes are
  saved in KB, as numbers. The Query Store table has the same buttons. The CSV starts with a byte order mark, so
  spreadsheet programs read it as UTF-8, and text that would start a formula (`=`, `+`, `-`, `@`) is kept as text by a
  leading `'`.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../images/reports-dark.webp">
  <img src="../images/reports-light.webp" alt="Disk usage of a database">
</picture>

## Extended Events

*Management › Extended Events* lists the server's sessions; a stopped one is dimmed. **New Session…** on the folder
and **Properties** on a session open the Session page:

- **Start from** (new sessions): empty, deadlocks, queries over a second, or errors of severity 11 and over. Each
  keeps its events in an event file named after the session.
- **Events**: add one by its name (`sqlserver.error_reported`; the list offers all the server has). Open an event to
  give it a filter (what `WHERE` takes, such as `[severity]>=(16)`) and actions (more fields collected with it, such
  as `sqlserver.sql_text`).
- **Where it keeps them**: event files (a name without a folder goes to the error log's folder; the largest file
  has to be bigger than the session's buffers) and a ring buffer in memory that keeps the latest events. Other
  targets a session has are kept as they are.
- **Advanced**: memory, dispatch latency, the largest event, what it may lose when it can't keep up, and its buffers.
  Most options change only while a session is stopped: Apply stops a running session and starts it again.

**Apply** runs `CREATE EVENT SESSION` or the `ALTER EVENT SESSION` statements for what changed in a query window;
**Open as script** shows them (with nothing changed, the session as it is). SQL Server takes these statements one
at a time, not in a transaction: if one fails, the script puts back the events and targets it dropped and starts the
session again before it reports the error; the changes before it stay done. **Start Session** / **Stop Session** and
**Delete…** are on a session's menu (on a production connection they ask first; stopping or deleting SQL Server's
own sessions, such as `system_health`, asks on every server).

**Watch Live Data** shows the events a session keeps, read from its event files (or its ring buffer), oldest first,
again every 3 seconds while **Live** is on (every 15 seconds while it is stopped). When the files roll over past the
place it read up to, it goes on from the oldest file left and says some events are missing. **Filter** narrows them to those whose name or a
field contains the text; choose an event to see all its fields. Times are UTC. The page keeps the latest 5,000
events and shows the newest 500. Extended Events need an operator in SSMW and, on SQL Server's side, VIEW SERVER
STATE to read and ALTER ANY EVENT SESSION to change; Azure SQL Database's database-scoped sessions aren't covered.
