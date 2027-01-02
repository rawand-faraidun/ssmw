# Query windows

**New Query** (+ beside the tabs, or Ctrl+Alt+N) opens a query window on the server selected in Object Explorer, in the selected database
(or the first connected server). Each window has its own connection, like SSMS: temporary tables, `SET` options
and open transactions belong to the window. New windows get SSMS's default `SET` options.

- **F5** / **Ctrl+E** / **▶ Execute** runs the selection, or the whole script. `GO` (and `GO n`) separates batches;
  an error doesn't stop the script, as in SSMS.
- **Completion (IntelliSense)** knows the window's database: tables and views after `FROM` / `JOIN` / `INTO` /
  `UPDATE`, procedures after `EXEC`, each by its name or by `schema.name`. A name is enough: `cust` finds
  `sales.Customer` and writes it with its schema; objects of `dbo` are written without it, unless another schema has
  one of that name. Also objects after `schema.`, columns after `alias.` (also when the alias is defined later in the
  statement, and for CTEs and derived tables: the columns their query names), and columns of the statement's tables,
  keywords and built-in functions elsewhere. Other databases work by name too: database names after `FROM`, then `Db.`
  (its schemas), `Db.schema.` / `Db..` (its objects) and the columns of `Db.schema.table` aliases — their objects load
  the first time a statement needs them. It pops up while typing a word or after a dot; **Ctrl+Space** or **Ctrl+J**
  asks anywhere. The list is refreshed when the database changes, after scripts with `CREATE` / `ALTER` / `DROP`, and
  on **Ctrl+Shift+R**. Changes made elsewhere (another window or tool) are noticed when you come back to the window: a
  quick check (at most every 20 seconds) reloads the list if the database's objects changed.
- SSMS's other query keys work too: **Ctrl+F5** parses, **Ctrl+R** hides / shows the results, **Ctrl+D** results to
  grid, **Alt+F1** runs `sp_help` on the selected name, **Ctrl+G** goes to a line, **Ctrl+K Ctrl+K** sets or removes a
  bookmark (◆ in the margin; **F2** / **Shift+F2** jump between them, **Ctrl+K Ctrl+L** clears them). **View › Split editor**
  shows the script in two panes, each scrolled on its own; Execute runs from the pane you were in. Where the
  browser keeps SSMS's key there is a stand-in: **Ctrl+Alt+N** new query, **Ctrl+Alt+T** results to text. The full
  list is in **Settings › Keyboard** and [here](shortcuts.md).
- **Keys of your own**: every command of the menus is in **Settings › Keyboard**. **Change**, then press the keys; if
  another command has them, SSMW asks. The usual keys go on working. Some can't be had: those a browser keeps for
  itself, those for copying and undo, and letters without Ctrl or Alt.
- **Queries of your own**, up to ten, are on the same page: a name, a statement, keys, and whether it has a button in the
  toolbar. The selected text goes behind the statement (`EXEC sp_helptext` with `vOrders` selected runs
  `EXEC sp_helptext vOrders`), or takes the place of `{selection}`: `SELECT TOP (10) * FROM {selection};`. They
  are under **Query › Own queries** too, and run on the window's connection beside the script, which stays as it is.
- **The toolbar** has the buttons you choose: right-click it, or **Query › Toolbar**.
- **Parameter info**: inside a function's parentheses (built-in or the database's own) and after
  `EXEC procedure`, its parameters show above the cursor with the one being typed underlined; after `EXEC procedure`
  completion offers the `@parameters` not given yet. **Quick info**: hover a column (its type, nullability and table), a table or view
  (its column count) or a function (its signature).
- **Execution plans**: **Estimated plan** (**Ctrl+L**) shows the plan without running the query (`SET
  SHOWPLAN_XML`); **Actual plan** (**Ctrl+M**) toggles plans with run-time counters on every run (`SET STATISTICS
  XML`). The **Execution plan** tab draws each statement's operators like SSMS — the statement on the left, data
  flowing in from the right, thicker arrows for more rows — with each operator's share of the cost, estimated (and
  actual) rows, ⚠ for warnings and ⇉ for parallelism; click an operator for all its properties. Plan warnings and
  missing index suggestions are listed above the drawing; **Script** opens the suggested `CREATE INDEX` in a new
  window. **Save plan** downloads a `.sqlplan` file (SSMS opens it too); **Open…** in a query window opens one.
  **XML** shows the plan's XML instead of the drawing, one element per line, with **Copy XML**.
- Editor keys like SSMS: **Ctrl+K Ctrl+C** / **Ctrl+K Ctrl+U** comment / uncomment lines, **Ctrl+Shift+U** /
  **Ctrl+Shift+L** upper / lower case, **Ctrl+F** find and replace, **Ctrl+Z** undo; code folding in the gutter. The
  editor follows the page's theme.
- **Format** tidies the script: keywords in upper case, each clause (`SELECT`, `FROM`, `WHERE`, joins, …) and each
  select-list column on its own line. Only spacing and keyword case change — comments, strings and names stay as
  written; **Ctrl+Z** undoes it.
- **File › Open file…** (**Ctrl+O**) opens `.sql` scripts and `.sqlplan` execution plans: in this window while nothing
  is written in it, else each in a window of its own. Opened before you connected, a file waits for the server you open
  next. **Save** (**Ctrl+S**) writes a script the way its file was written (UTF-8 or UTF-16, line ends).
  In a browser **Save** is a download. The desktop app writes to the same file, and has more:
  - **Save as…** (**Ctrl+Shift+S**) and **Recent files**, the last twelve.
  - When another program changed the file, the window says so and offers to **Load it again**; saving asks before it
    replaces those changes, and closing a window asks when its file doesn't have your changes yet.
  - `.sql` and `.sqlplan` files open in SSMW from the file manager (*Open with*) and from a terminal
    (`ssmw-desktop report.sql`): in the server in front, or in the one you pick next. SSMW doesn't make itself the
    default program for them.
- The **database dropdown** switches the window's database (`USE`); `USE` in a script updates it too.
- **SQLCMD** switches the window to SQLCMD mode: `:setvar name value`, `$(name)` (also `$(SQLCMDSERVER)` and
  `$(SQLCMDDBNAME)`), `:on error exit|ignore`, `:exit`, `:quit`, `:reset`. Commands that would reach files, programs
  or other servers (`:r`, `:out`, `:connect`, `!!`, …) are refused. In SQLCMD mode the editor shades the
  directive lines and marks the `$(variables)`, like SSMS.
- **✓ Parse** checks the syntax on the server without running anything (`SET PARSEONLY`, like SSMS's Ctrl+F5).
- **Squiggles** mark unclosed comments, strings, names and parentheses while you type, and the lines SQL Server
  reported errors on after Execute or Parse (until you edit the script).
- **■ Cancel** (or **Alt+Pause**, SSMS's Alt+Break) stops the running query. If the server doesn't stop within 5 seconds, SSMW ends the request with
  `KILL` from the Object Explorer connection (needs `ALTER ANY CONNECTION`).
- **Results** shows each result set in a grid that scrolls smoothly through hundreds of thousands of rows. Click a
  cell, Shift+click or Shift+arrows for a range, a row number or column header for whole rows/columns, **Ctrl+A**
  for everything; **Ctrl+C** copies tab-separated, **Ctrl+Shift+C** with column names. ⇅ sorts by a column; drag
  a header edge to resize; **Show the whole value** (right-click) opens a cell's full value. NULLs are tinted like in
  SSMS.
- **Changing results in place**: double-click a cell (or **F2**) and type; Enter keeps the value, Esc cancels, Tab
  goes on to the next cell, Ctrl+0 sets NULL. It works when the result comes from one table and shows that table's
  key: SQL Server describes the batch without running it, in the database it ran in. Through a view, the table under
  it is changed. Expressions, identity, computed, large, float and masked values stay as they are (XML, JSON and long
  values open whole). A result stays view only after a `USE` or `EXECUTE AS`, with remote data (`OPENQUERY`,
  `OPENROWSET`) or history rows (`FOR SYSTEM_TIME`), and when it reads the table twice (a join with itself) or
  another table too. **Apply** runs the changes as one all-or-nothing script in a new query window, like Edit Top
  200 Rows: every value the result shows must still be as read, so a row someone changed since is not overwritten.
  **See the script** opens it without running. Running the query again asks before it drops changes not applied.
  Copy and Save as take the values as shown, the changed ones too. **Revert the changed values** in the grid's menu
  gives the selected cells their values back, **Revert** all of them. Closing the window asks while changes wait.
- **XML and JSON** values open indented in that viewer: `xml` (and SQL Server 2025 `json`) columns, `FOR XML` /
  `FOR JSON` results (SQL Server cuts those into rows of about 2,000 characters; the viewer joins them back) and
  text that looks like XML or JSON. **Formatted** switches to the text exactly as stored; **Save…** downloads what is
  shown as `.xml`, `.json` or `.txt`.
- **Spatial results** appears when a result set has a `geometry` or `geography` column: its values are drawn
  together (polygons with their holes, lines, points), labelled on hover by the result's first other column. With
  several spatial columns or result sets, **Column** picks one. Like SSMS, at most 5,000 values are drawn; `geography`
  is shown as plain longitude / latitude, and circular arcs are drawn through their points.
- **Save as…** above each grid downloads that result set as CSV, tab-separated text, JSON, an `INSERT` script or an
  **Excel workbook** (`.xlsx`: bold, frozen header row; numbers Excel can't hold exactly, like 20-digit decimals,
  are written as text) — the rows held in the browser. A CSV starts with a byte order mark, so Excel reads it as
  UTF-8, and text that would start a formula (`=`, `+`, `-`, `@`) gets a leading `'`; for text exactly as stored take
  tab-separated text or JSON.
- **Messages** shows `PRINT` output, `(n rows affected)` and errors with their
  editor line (`Msg 8134, Level 16, State 1, Line 5`); click an error's header to jump to that line.
- **Options…** sets the window's `SET` options like SSMS's Query Options (ROWCOUNT, TEXTSIZE, NOCOUNT, NOEXEC,
  PARSEONLY, ARITHABORT, STATISTICS TIME/IO, isolation level, deadlock priority, lock timeout, XACT_ABORT and the
  ANSI options) and how many rows a result set keeps. **Script** opens the `SET` statements in a new window. The
  options are applied again if the window has to reconnect. **Make default** also keeps them as the options every
  new query window starts with.
- **Connection…** (Ctrl+Alt+C, SSMS's *Change Connection*) moves the script to a new window on another open server
  (in its default database) and closes this one; open transactions are rolled back after you confirm. To run against
  a server that isn't open yet, connect it from **Saved servers** first.
- **Grid / Text / File** switches between grids, SSMS-style "Results to Text" (padded columns, up to 256 characters
  each) and "Results to File" (**Ctrl+Shift+F**): result sets are written as CSV while they arrive (column names, then
  rows; a blank line between result sets) and downloaded as a `.csv` file named after the window when the query
  completes. The rows aren't kept in the window, so a file can hold far more than the grid's limit — up to this
  SSMW's `SSMW_MAX_ROWS` per result set.
- **Client statistics** (**Shift+Alt+S**, SSMS's *Include Client Statistics*) adds a *Client statistics* tab: for each of
  the last ten runs, the batches sent, result sets, rows returned and affected, statements with errors, time to the
  first row, execution time on the server and total time in the browser, newest first with ▲ / ▼ against the run
  before and the average. SSMW doesn't see TDS packets, so SSMS's network rows aren't there. **Reset** clears them.
- **Right-click a selection** in a grid to copy it tab-separated (with or without column names), **as an `IN` list**
  (`IN (1, N'a', NULL)`, each value once) or **as INSERT statements** for the selected rows and columns.
- The status line shows the outcome, elapsed time, server, database, session id (SPID) and open transactions, in
  the server's environment color (red for Production) so you always see where a script runs.
- Limits: 200,000 rows of a result set are kept, or as many as you say in **Options…** (10,000,000 at most); at most 65,535 characters (or bytes) per cell, like
  SSMS's "Maximum Characters Retrieved", and `SET TEXTSIZE` starts at 2 MB.
- **History** (in the rail) lists every script you ran, newest first, with server, database, duration and outcome.
  Search it, and **Open in New Query** on a connected server. It keeps your last 1,000 scripts (up to 64 KiB each), is
  private to you and stored encrypted in SSMW's database; **Clear history** deletes it for good. Administrators can
  turn it off with `SSMW_QUERY_HISTORY=off`.
- **Save to Scripts…** keeps the window's script in your **Scripts** folder on SSMW, so it opens from any browser
  you sign in from. Give it a name, with `/` for folders (`Daily/blocking.sql`); saving over another script asks
  first, and a window opened from a script saves back to it. **Scripts** (in the rail) lists them: **Open** (in a new
  query window on the server of the tab you're in), **Rename…** (also moves it to another folder) and **Delete**.
  Up to 1,000 scripts of 1 MiB each and 64 MiB in all; private to you and stored encrypted like the history.
- **Templates** (the **Template Browser** in Search) lists SSMW's own templates — databases,
  tables, indexes, views, procedures, functions, triggers, security, backup and restore, maintenance, Agent jobs,
  partitioning, Extended Events; for SQL Server 2016 SP1 and later — and yours: scripts you save to Scripts in the `Templates` folder. **Open** puts one
  in a new query window on the server of the tab you're in. **Ctrl+Shift+M** (Specify Values for Template
  Parameters) lists the window's template parameters, `<name, type, value>`, with their values to change; **OK**
  replaces each of them everywhere it appears (Script As INSERT / UPDATE write theirs the same way).
- **Snippets** come with the completion list where a statement can start: SSMW's own (`createtable`, `createproc`,
  `createview`, `createfunc`, `createindex`, `addcolumn`, `dropifexists`, `ifexists`, `trycatch`, `transaction`,
  `whileloop`, `cursorloop`, `cte`, `merge`, `paging`, `rownumber`) fill in with fields that **Tab** moves between;
  yours are the scripts you save to Scripts in the `Snippets` folder (named by their file name, up to 200 of 16 KiB),
  inserted as they are — a new query window picks up changes.
- **Unsaved scripts are kept in this browser** a second after you stop typing (local storage, not encrypted, up
  to 10 scripts) and removed when you close the window. If the page reloads or the browser crashes, Connections
  offers them back: **Open** (once connected to that server), **Save as .sql** or **Discard**. In the desktop app a
  script that came from a file still belongs to it.
- Closing a window with open transactions asks first; closing rolls them back.

## Several servers at once

**New Query on All Servers** in a folder's menu on the servers page opens one editor for every server in the folder and the
folders inside it; **New Query on Several Servers** in the *Query* menu opens it with nothing ticked. Tick the servers on
the left, write the script and press **F5**: it runs on each of them, eight at a time, with the login the server opens
with. Under each server you see how far it is, how many rows came and what went wrong.

- Results with the same column names become one grid whose first column, *Server*, says where a row is from. Every message
  has its server in front.
- *Database* is used on every server; empty, each login starts in its default database.
- A server that is open already is used as it is, others are connected for this window and disconnected with it. One that asks
  for a password or a Microsoft sign-in has to be opened on the servers page first.
- Temporary tables, `SET` options and open transactions stay on each server until the window is closed, as in any query window.
- Before a script that can change something runs on production servers, a question names them. A connection that only reads stays
  that way.
