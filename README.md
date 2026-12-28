<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo.svg" alt="SSMW" height="72">
  </picture>
</p>

<p align="center"><b>SQL Server Management Workbench</b><br>
Manage Microsoft SQL Server and Azure SQL on any system: in your browser, or as an app.</p>

SSMW does the everyday work of SQL Server Management Studio, without Windows and without a large installation: connect,
browse, write queries with completion, read execution plans, design tables, back up and restore, manage logins and
permissions, watch what runs. It is one small program with its screens inside. Everything it changes on a server is T-SQL
that you can read first: the pages have **Open as script** beside the button that runs it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/plan-dark.webp">
  <img src="docs/images/plan-light.webp" alt="A query window with the plan of its script">
</picture>

**What it does**

- **Servers**: saved servers with several logins each, folders, search; SQL Server, Windows (app) and Microsoft Entra sign-in
- **Queries**: completion that knows your database, a million rows in a grid, plans, client statistics, SQLCMD mode, results
  changed in place, history, templates, one script on several servers
- **Backup and restore**: full, differential, log, files and pages; to a point in time; scheduled; with a health report
- **Objects**: Object Explorer, table designer, diagrams, scripts of single objects or whole databases, import, export,
  compare and bring over structure and rows
- **Administration**: server and database settings, logins, users, roles, permissions with what counts in the end, masking,
  credentials, encryption, Agent jobs, alerts, mail, linked servers, Resource Governor
- **Monitoring**: Activity Monitor with blocking and locks, Query Store, reports, Extended Events, logs
- **Looks and habits**: SSMS's keys or your own, light, dark and high contrast, English and Central Kurdish

## Web or desktop

Both have the same screens and do the same work. They differ in where they run and who uses them.

| | Web | Desktop app |
|---|---|---|
| Runs | on a server or your own computer, one program or a container of 20 MB | on your computer: macOS, Windows, Linux |
| Used by | one person, or a team with accounts and roles | you |
| Reaches | the SQL Servers that its computer reaches | those that your computer reaches |
| Signs in to SQL Server with | a SQL Server login or Microsoft Entra; Azure's managed identity or one Windows account for all, if set up | a SQL Server login, Microsoft Entra, **your Windows account** |
| Files | from and to the browser | on your disk: *Save* writes to the same file, *Open with* from the file manager |
| Keys | SSMS's, except the few a browser keeps for itself | all of SSMS's |
| Saved passwords | encrypted in its data folder | encrypted, with the key in the system's keychain |
| New versions | a new image or program | it says so and installs them when you agree |

You can use both: *Export…* and *Import…* on the servers page move your servers from one to the other, with their
passwords if you give a passphrase.

## Contents

- **[Web or desktop](#web-or-desktop)**
- **[Install](#install)**<br>[Docker](#docker) · [Docker Compose](#docker-compose) · [The program file](#the-program-file) · [The desktop app](#the-desktop-app) · [New versions](#new-versions) · [Uninstall](#uninstall)
- **[First steps](#first-steps)**
- **[Finding your way](#finding-your-way)**<br>[Panes, tabs and two windows at once](#panes-tabs-and-two-windows-at-once) · [When the connection to SSMW drops](#when-the-connection-to-ssmw-drops)
- **[Servers](#servers)**<br>[Sign in with Microsoft Entra](#sign-in-with-microsoft-entra) · [Sign in with your Windows account](#sign-in-with-your-windows-account)
- **[Object Explorer](#object-explorer)**<br>[Find, filter and drag](#find-filter-and-drag)
- **[Query windows](#query-windows)**<br>[Several servers at once](#several-servers-at-once)
- **[Backup and restore](#backup-and-restore)**<br>[Back up a database](#back-up-a-database) · [Scheduled backups](#scheduled-backups) · [Several databases at once](#several-databases-at-once) · [Restore a database](#restore-a-database) · [Backup history](#backup-history) · [Backup files to and from your computer](#backup-files-to-and-from-your-computer)
- **[Tables, diagrams and moving data](#tables-diagrams-and-moving-data)**<br>[Table designer](#table-designer) · [Database diagrams](#database-diagrams) · [Generate Scripts](#generate-scripts) · [Import Data](#import-data) · [Export Data](#export-data) · [Compare](#compare)
- **[Servers and databases](#servers-and-databases)**<br>[Server properties](#server-properties) · [Database properties](#database-properties) · [Database tasks](#database-tasks) · [Linked servers](#linked-servers) · [Resource Governor](#resource-governor)
- **[Logins, users and permissions](#logins-users-and-permissions)**<br>[Logins](#logins) · [Database users](#database-users) · [Server and database roles](#server-and-database-roles) · [Permissions](#permissions) · [Schemas](#schemas) · [Data masking and row-level security](#data-masking-and-row-level-security) · [Credentials](#credentials) · [Database encryption](#database-encryption)
- **[SQL Server Agent and mail](#sql-server-agent-and-mail)**<br>[SQL Server Agent jobs](#sql-server-agent-jobs) · [Operators, alerts and proxies](#operators-alerts-and-proxies) · [Database Mail](#database-mail)
- **[Monitoring](#monitoring)**<br>[Activity Monitor](#activity-monitor) · [Query Store](#query-store) · [Reports](#reports) · [Extended Events](#extended-events)
- **[Accounts and teams](#accounts-and-teams)**<br>[What each role may do](#what-each-role-may-do) · [SSMW accounts](#ssmw-accounts) · [Share a server](#share-a-server) · [Audit trail](#audit-trail) · [Scripts and other programs](#scripts-and-other-programs)
- **[Shortcuts](#shortcuts)**
- **[Settings](#settings)**<br>[Variables of the web version](#variables-of-the-web-version) · [Settings of the desktop app](#settings-of-the-desktop-app) · [Where the data is, and a copy of it](#where-the-data-is-and-a-copy-of-it) · [Sessions and passwords](#sessions-and-passwords) · [Commands](#commands) · [HTTPS](#https) · [Behind a reverse proxy](#behind-a-reverse-proxy) · [Sign-in with a service](#sign-in-with-a-service) · [Behind a sign-in proxy](#behind-a-sign-in-proxy) · [Programs and the API](#programs-and-the-api) · [A Windows account for SSMW](#a-windows-account-for-ssmw) · [Backup shares](#backup-shares) · [Health checks](#health-checks) · [Metrics for Prometheus](#metrics-for-prometheus)
- **[Security](#security)**
- **[When something fails](#when-something-fails)**
- **[Limits](#limits)**
- **[Development](#development)**
- **[Licence](#licence)**

## Install

### Docker

```sh
docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data --add-host=host.docker.internal:host-gateway \
  rawandfaraidun/ssmw
```

Open <http://localhost:8080>. Nobody has to sign in at first, so keep the port on `127.0.0.1` as above. Before others can
reach SSMW, turn sign-in on:

```sh
docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data --add-host=host.docker.internal:host-gateway \
  -e SSMW_AUTH_MODE=local rawandfaraidun/ssmw
docker logs ssmw   # the link in it makes the first administrator
```

and put HTTPS in front of it ([HTTPS](#https), [Behind a reverse proxy](#behind-a-reverse-proxy)).

- The image is for `amd64` and `arm64`, holds nothing but SSMW, and runs as user 65532. It is also at
  `ghcr.io/rawand-faraidun/ssmw`.
- Tags: `latest`, a version such as `0.1.0` or `0.1`, and `edge` for what comes next. The same with `-kerberos` at the end
  is for [a Windows account of SSMW's own](#a-windows-account-for-ssmw).
- `localhost` in SSMW means your computer, not the container.

### Docker Compose

[docker/compose.yml](docker/compose.yml) has SSMW and, if you want one to try it with, a SQL Server:

```sh
curl -fLO https://raw.githubusercontent.com/rawand-faraidun/ssmw/main/docker/compose.yml
docker compose up -d
# with a SQL Server: in SSMW it is the server `mssql`, login `sa`
MSSQL_SA_PASSWORD='<a password of your own>' docker compose --profile sqlserver up -d
```

### The program file

Without Docker, take the file for your system from the [releases](https://github.com/rawand-faraidun/ssmw/releases): Linux
(`x86_64`, `aarch64`, any distribution), macOS or Windows. It needs nothing else.

```sh
tar -xzf ssmw-0.1.0-linux-x86_64.tar.gz
cd ssmw-0.1.0-linux-x86_64
./ssmw                          # http://localhost:8080, data in ./.data
./ssmw serve --data-dir /var/lib/ssmw --bind 127.0.0.1:9000
./ssmw --help                   # every setting; the same ones as variables are below
```

`SHA256SUMS` beside the files has their sums, and `gh attestation verify <file> --repo rawand-faraidun/ssmw` shows that
GitHub built them from this source.

### The desktop app

From the [releases](https://github.com/rawand-faraidun/ssmw/releases) too:

| System | File | How |
|---|---|---|
| macOS 12 or later | `ssmw-desktop-…-macos-universal.dmg` | Open it and drag SSMW to *Applications* |
| Windows 10 or later | `ssmw-desktop-…-windows-x86_64.exe` | Run it. It installs for you alone and needs no administrator |
| Debian, Ubuntu 22.04 or later | `ssmw-desktop-…-linux-x86_64.deb` (`aarch64` too) | `sudo apt install ./ssmw-desktop-…-linux-x86_64.deb` |
| Other Linux | `ssmw-desktop-…-linux-x86_64.AppImage` (`aarch64` too) | `chmod +x` it and start it |

**Warnings at the first start.** The installers aren't signed with a certificate that Apple or Microsoft sells, so both
systems ask whether you mean it. Check the file against `SHA256SUMS-desktop` first.

- macOS says that it can't check SSMW. Close the message, open *System Settings › Privacy & Security*, and choose *Open
  Anyway* beside SSMW.
- Windows says *Windows protected your PC*: choose *More info*, then *Run anyway*.

The key to your saved passwords is in the system's keychain; after a new version, macOS may ask whether SSMW may use it. On
Linux that needs a keyring (GNOME Keyring, KWallet); without one the key is in a file that only you can read, and
SSMW says so.

### New versions

Settings and data stay, and are changed to the new version when it starts. Going back to an older one isn't supported: keep
[a copy](#where-the-data-is-and-a-copy-of-it) if you may want to.

- **Docker**: `docker pull rawandfaraidun/ssmw`, `docker rm -f ssmw`, and the same `docker run` as before. With Compose:
  `docker compose pull && docker compose up -d`.
- **Program file**: stop it, replace the file, start it.
- **Desktop app**: it looks for a newer version when it starts and says so; *Settings › About* installs it. You decide when.

### Uninstall

- **Docker**: `docker rm -f ssmw`; `docker volume rm ssmw-data` deletes its data too, with the saved servers.
- **Desktop app**: drag it to the trash (macOS), *Settings › Apps* (Windows), `sudo apt remove ssmw` (Debian, Ubuntu), or
  delete the AppImage. Your data stays in the [data folder](#settings-of-the-desktop-app) until you delete that.

## First steps

1. **New server** on the first page. Type its address (`sql1.example.com`, `10.0.0.5,1433`, `localhost`), the login and its
   password, and press **Test**. A server that made its own certificate, as a new one does, isn't trusted at once: SSMW says
   so and asks. Then **Save and connect**.
2. The server opens with **Object Explorer** at the side and a **query window**. Choose the database above the script,
   write, and press **F5**.
3. Right-click things: a table has *Select Top 1000 Rows*, *Design* and *Script as*, a database *Back Up…*, *Reports* and
   *Properties*, a folder *New…*.
4. **F1** finds everything else: objects, pages, commands and settings, by a part of their name.

If you know SSMS: **F5**, **Ctrl+E**, **Ctrl+L**, **Ctrl+M**, **F7**, **F8** and **Ctrl+K Ctrl+C** do what they did.
In a browser *New Query* is **Ctrl+Alt+N**, because Ctrl+N belongs to the browser. [All keys](#shortcuts).

## Finding your way

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/query-dark.webp">
  <img src="docs/images/query-light.webp" alt="A query window: Object Explorer on the left, the script, its results below">
</picture>

- The **rail** at the side goes to your **Servers**, shows or hides Object **Explorer**, and opens query **History**,
  saved **Scripts**, **Activity** (what runs on the server in front) and **Settings**.
- The **menu bar** has everything else, with its keys. **F10** goes to it; so does Alt with a menu's first English
  letter (Alt+F for File).
- **Search** (the box in the menu bar, **F1** or **Ctrl+Shift+P**) finds objects, commands, servers, open windows and
  settings by part of their name. Every word must match; pick with ↑/↓ and press Enter.
- The **bell** keeps what finished or failed while you looked elsewhere.

**Settings** holds the language, the theme, the accent and code colors, the text size and the row height, with a
preview beside them. They are kept with your account and follow you to another browser. Two are also in the menus:

- **View › Language**: English or Central Kurdish (کوردی), which turns the page from right to left. The page starts
  again in the new language, so it asks first while servers are open.
- **View › Zoom**: the size of everything, 70% to 200%; 100% is compact (Ctrl+Alt+Plus, Ctrl+Alt+Minus, Ctrl+Alt+0 for normal).

### Panes, tabs and two windows at once

- **Object Explorer** (F8) and **Properties** (F4) can be hidden and shown again, from the **View** menu too.
- Drag the line between a pane and the documents to resize it (or focus it and use ← / →).
- Query windows, monitors and dialogs open as tabs in the middle. Drag a tab to another place, or right-click it to
  rename it, **pin** it (it stays first, and *Close all* leaves it), **duplicate** a query window, or close several.
- **Two windows at once**: **Move to the side** or **Move below** in the tab's menu, or drag the tab onto that part of
  the page. Each side has its own tabs, and new windows open on the side you use. Drag the line between them to resize;
  **Move back** or closing its last tab ends the second side.
- **View › Results beside the script** puts the results of query windows next to the script instead of below it. Drag
  the line between them to share the room.
- **Theme** (top right) picks light, dark or high contrast, or follows your system.
- **Without a mouse or a screen:** everything can be reached with the keyboard, and the
  tree, the tabs, the results and every field tell a screen reader what they are.
- **Your settings follow you:** the theme, the language, the panes and their widths, your default query options and your
  own keys, queries and toolbar are kept by SSMW with your account, so another browser opens the same way. They are
  saved a moment after each change.

### When the connection to SSMW drops

The status bar says *Disconnected · retrying…* and the page reconnects on its own. Your server tabs and query
windows stay: for five minutes (`SSMW_SESSION_GRACE`) SSMW keeps their SQL Server connections, so temp tables and
open transactions are still there when the page is back. A script that was running keeps running; what it returned
while the page was away isn't shown — the window says so, follows it until it ends, and **Cancel** stops it. After
the five minutes the connections are closed (open transactions roll back) and the windows say so.

Closing or reloading the page closes its SQL Server connections at once. Scripts in open windows are kept in the
browser and offered again.

## Servers

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/servers-dark.webp">
  <img src="docs/images/servers-light.webp" alt="The servers page: a card for each saved server">
</picture>

`localhost` means your machine even though SSMW runs in a container (it is sent to `host.docker.internal`; on
Linux add `--add-host=host.docker.internal:host-gateway`). Ports can be written `host:1433`, `host,1433` or in
the Port field.

Your saved servers appear as cards, grouped into **Favorites**, your folders, and **Servers**. A card shows the
server's version, its largest databases by name (sizes are in the server and database reports), whether it answers
(and how fast), and how many databases need a backup.

- **Click a card** to choose it: the panel beside the cards picks the login and the database, and connects. **Connect**
  on the card, or a double-click, connects at once with the default login. The same works on a database in the card.
- **Another login** in that panel adds a login to the chosen server without the whole form: only how to sign in, the
  login name and the password. **Add and connect** connects with it right away.
- The server opens in its own workspace with Object Explorer and a first query window. Connecting to a server that is
  open goes back to it instead of connecting twice.
- **New server** (and **Edit** in a card's menu) opens the form in that panel:
  - *Server address*: `host`, `host,port`, `host:port` or `host\instance` (`tcp:` prefix accepted). The
    desktop app on Windows also takes `(localdb)\MSSQLLocalDB` and named pipes (`np:host\instance`,
    `\\host\pipe\sql\query`).
  - *Environment*: Production / Staging / Test / Development, or a custom color. It colors the server everywhere, and
    actions on a production server ask first.
  - *Logins*: add as many as you need (e.g. `sa`, a read-only user, an Entra access token). Tick **Remember
    password** to store it encrypted on the SSMW server; otherwise you're asked when connecting. The **Default**
    login is used by a plain double-click.
  - *Sign in with*: a SQL Server login, [Microsoft Entra](#sign-in-with-microsoft-entra), or, in the desktop app, your
    [Windows account](#sign-in-with-your-windows-account).
  - *Advanced*: encryption (Mandatory, Strict/TDS 8.0, Optional), trust server certificate (test servers only),
    certificate host name, timeout, application name, read-only intent, multi-subnet failover.
  - **Test** connects once and shows the version and login.
- A card's menu (⋯ or right-click) has **Connect as**, **Duplicate…** (passwords aren't copied), **Favorite**,
  **Move to** a folder, **Share with** ([other accounts](#share-a-server)), **Order**, and **Delete…**. You can also drag a card onto a folder's heading. **Connect all**
  on a heading opens every server in it.
- The cards stand by last use until you put them in an order of your own: drag one beside another (into another folder
  too), or **Order › Move up / Move down** in its menu. **Order › By last use** goes back.
- **New folder** makes a folder, also inside another one. The arrow beside a folder's name has **Edit…** (its name and
  the folder it is in), **New folder inside…**, **Move up / down** and **Delete…**; what a deleted folder held stays.
- **Search** and the environment buttons above the cards narrow them.
- **Export…** downloads `ssmw-connections.json` (no passwords) or, with a passphrase, an encrypted
  `ssmw-connections.ssmwbundle` that includes saved passwords — to move connections to another SSMW.
- **Import…** accepts SSMW JSON, SSMW bundles, and SSMS **Registered Servers** exports (`.regsrvr`). SSMS
  passwords can't be imported (Windows encrypts them for the SSMS user); you'll be asked for them on first connect.

Several servers can be open at the same time, each with its own Object Explorer and windows. **Disconnect** (in Object
Explorer's head or the File menu) closes one.

### Sign in with Microsoft Entra

For Azure SQL Database, Azure SQL Managed Instance, and SQL Server 2022 or later set up for Entra. **Sign in with** has:

- **Microsoft Entra, with MFA**: you sign in yourself, with whatever your company asks for. The desktop app opens the
  page of Microsoft Entra in your browser and goes on when you are back; **Use a code instead** signs in on another
  device. The web version always shows a code: open the page it names in any browser and type it there. *Account* fills in
  your name on that page. *Directory (tenant)* is only needed where you are a guest. With **Stay signed in**, SSMW keeps
  that you are signed in, encrypted, and asks again only when your company wants it.
- **Microsoft Entra service principal**: an application with its client ID, its directory and a client secret.
- **Microsoft Entra managed identity**: the identity Azure gave the computer, container or cluster SSMW runs on. Only
  where `SSMW_MANAGED_IDENTITY` is on ([variables](#variables-of-the-web-version)), because everybody who uses that SSMW gets it.
- **Microsoft Entra access token**: one you got elsewhere, such as with
  `az account get-access-token --resource https://database.windows.net/`. It lasts about an hour, and SSMW doesn't keep it.

A token of Entra lasts about an hour. SSMW fetches the next one by itself, so new windows open for as long as you stay
signed in. Microsoft's page may call SSMW *Microsoft Azure CLI*: that is the application Microsoft's own libraries use for
tools like this. Your company can use its own (`SSMW_ENTRA_CLIENT_ID`; in the app **Settings → Limits**). Servers in Azure
Government and Azure in China use the sign-in service there. Signing in with only the name and password of an Entra
account isn't offered: Microsoft is ending it.

### Sign in with your Windows account

The desktop app can sign in to SQL Server as the person who started it, without a password. The web version can't: there,
SSMW runs on another computer, under an account that is not yours. It can have
[a Windows account of its own](#a-windows-account-for-ssmw), shared by everybody who uses it.

- **Windows**: choose **Windows account**. Nothing else is needed; new servers start with it.
- **macOS and Linux**: choose **Windows account (Kerberos ticket)**. SSMW uses the Kerberos ticket you have: get one
  with `kinit name@COMPANY.EXAMPLE` (`klist` shows it), or with your company's single sign-on. The Kerberos libraries
  must be installed (macOS has them; Debian and Ubuntu: `libgssapi-krb5-2`). Write the server by its full name, not
  its address: `sql1.company.example`.

## Object Explorer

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

### Find, filter and drag

**Filter…** on a folder's menu narrows it to names containing some text (the folder says *(filtered)*; **Remove filter**
clears it). Drag a table, view, procedure or column into a query window to drop its name. **Find** (Ctrl+Alt+F) looks for
an object by part of its name in every database you can open; a match opens its details.

## Query windows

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
  list is in **Settings › Keyboard** and [below](#shortcuts).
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

### Several servers at once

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

## Backup and restore

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/backup-dark.webp">
  <img src="docs/images/backup-light.webp" alt="The backup page with its options">
</picture>

### Back up a database

Right-click a database in Object Explorer → **Back Up…**. The dialog is a tab with SSMS's options:

- **General**: Full, Differential or Transaction Log; copy-only; backup set name and description.
- **Backup component** (full and differential): the whole database, chosen files and filegroups (ticking a filegroup
  takes its files along), or the read-write filegroups (a partial backup, plus any read-only filegroups you tick).
  The dialog checks what SQL Server would refuse: offline files, the memory-optimized filegroup without the primary
  one (ticking either ticks both), and read-write files on their own under the simple recovery model (take a partial
  backup there). A backup of some files that isn't copy-only becomes a base of later differential backups of the
  whole database too.
- **Destination**: one or more files on the SQL Server machine (several stripe the backup; **Browse…** picks the
  folder in a server file browser), or URLs (Azure Blob /
  S3-compatible, with a matching credential on the server). The default file is in the server's backup folder,
  named `<database>_<TYPE>_<date>_<time>.bak` (`.trn` for logs).
- **Media**: append, overwrite, or format a new media set; expiry in days.
- **Reliability**: verify when finished (`RESTORE VERIFYONLY`), checksum (unticked uses the server's
  `backup checksum default`), continue on error.
- **Transaction log**: tail-log backup (leaves the database restoring; runs from `master`), `NO_TRUNCATE`.
- **Compression** (server default / on / off) and **encryption** (AES 128/192/256, Triple DES) with a certificate
  or EKM asymmetric key in `master`, picked from a list (with each certificate's expiry; typed by name when you
  can't see them). An encrypted backup needs a new media set. **Back up this certificate…** writes `<name>_<date>.cer` and
  `.pvk` (its private key, encrypted with a password you give; a key protected by its own password asks for that
  too) to the backup folder: without them the backup can't be restored on another server. Not on Managed Instance.
  Backups to S3 need SQL Server 2022 or later.
- **Credentials for URL backups**: for each container or bucket the dialog shows whether the server has its
  credential; if not, paste the shared access signature (Azure) or the access key ID and secret key (S3) and
  **Create credential**. These secrets and the certificate password go straight to the server — never into a query
  window, so they aren't kept in drafts or history.
- **Advanced**: progress interval (`STATS`), block size, buffer count, max transfer size.

Problems are listed as you go (e.g. an encrypted backup needs a new media set). On Azure SQL Managed Instance only
copy-only full backups to URL are possible; Azure SQL Database backs itself up, so the menu items are hidden there. **Script** opens the T-SQL in a query
window; **Back Up** runs it there, so progress (`10 percent processed…`) and the result appear on its Messages tab.
The first **Back Up** or **Restore** asks the browser for permission to notify: then any query window whose run takes
over 10 seconds tells you when it finishes while SSMW is in the background (browsers allow this over HTTPS or on
localhost).

### Scheduled backups

Both backup tabs have **Schedule as a SQL Server Agent job**: a job name, how often (every day or chosen weekdays
at a time, or every few hours / minutes all day — the start time only sets the phase, so log backups every 15
minutes really run every 15 minutes), and **Script job** or **Create job** (runs the script in a query window).
Each run writes a new `<database>_<TYPE>_<job tag>_<yyyyMMdd_HHmmssfff>.bak` (`.trn`) — the tag is a short hash of the
job's name, and the time is UTC, so names never repeat when daylight saving time ends — with the dialog's options (copy-only, compression, checksum, verify, encryption).
Several databases get one step each; every step runs even if an earlier one failed, and a last step fails the job
if any backup did, so the job history and alerts show it. In an availability group, each step only backs up on the
replica the group prefers for backups. The job is created in one transaction (all or nothing), owned by `sa` when a
sysadmin creates it. Scheduled log backups can't be copy-only or `NO_TRUNCATE` (the log would never shrink), and
names can't contain `$(` (Agent reads it as a token). SQL Server Express has no Agent; the card says so, and it
warns when Agent isn't running (so is the Job Activity Monitor).

**Delete old backup files**, with a number of days, makes each step, after a backup (and verify) that succeeded, delete the job's own
older files of that database, so that any moment of those days can still be restored. What stays: the newest full
backup of the database that finished before then and whose files are all still on disk, any full backup a
differential or log backup of those days is based on (after a restore), and everything after. Only files in this
server's backup history in `msdb` with exactly this job's names (its tag and backup type, copy-only or not) are
deleted, through `xp_delete_file`, which checks that each file is a backup; times are compared in UTC. The job must be
owned by a sysadmin (the script refuses otherwise). Without such a full backup in the history — for example log
backups on a secondary replica while full backups run elsewhere, or history cleaned up after fewer days — nothing is
deleted, and the job history says so. Not for backups to URL (use the storage's lifecycle rules there), nor for
backups of some files or filegroups.

### Several databases at once

Right-click the **Databases** folder → **Back Up Databases…**: tick databases (or **All user databases** /
**System databases**), pick the type, a folder (**Browse…**), compression, copy-only, checksum and verify. Each
database gets `<database>_<TYPE>_<date>_<time>.bak` (`.trn` for logs) in its own batch, so one failure doesn't stop
the rest. Databases that can't take the chosen type are skipped and say why (simple recovery for log backups, no
full backup yet for differential and log, `master` takes full backups only).

### Restore a database

Right-click a database → **Restore…** (its backup history from `msdb`), or the **Databases** folder → **Restore
Database…** (backup files on the SQL Server machine, one per line for a striped backup; **Browse…** finds them in a
server file browser that shows what the SQL Server service account can see) → **Read backup sets**. If the backup is
split over several files and one is missing, or files of two backups are mixed, the dialog says so.

With a [folder that both reach](#backup-shares), **Upload…** sends a backup file from your computer. It goes on by
itself after a lost connection; if it gave up, or you closed the window, choose the same file again within a day to go on
where it stopped. **Cancel upload** deletes what arrived.

- The **backup sets** to restore are preselected like SSMS: the newest full backup, the newest differential based
  on it, then the unbroken chain of log backups — only of that database and its family, following recovery forks
  after an earlier point-in-time restore. History covers the last three full backups. Give a **point in time**
  (`yyyy-mm-dd hh:mm:ss`, or drag the **timeline** from the oldest full backup to the newest log backup — a tick per
  backup set) to stop there (`STOPAT`); if no log backup reaches it, the dialog says so. Untick sets to
  leave them out. Backups made through third-party tools (virtual devices) aren't listed.
- **Restore up to → A marked transaction** stops at (or just before) a `BEGIN TRANSACTION … WITH MARK`. The marks this
  server remembers are listed; for backups from another server, type the name (or `lsn:` and the number) and, if the
  name was used more than once, a time. Log backups are tried one after the other until one holds the stop point; if
  none does, the script ends with an error that says so and the database is left restoring, so you can add the missing
  log backup.
- **What to restore**: the whole database, or — in place, into the database the backups came from, up to now —
  chosen **files** (data files only; they may move to a new path, e.g. after losing a disk) or **pages**
  (`file:page, …`; **Load damaged pages** reads `msdb.dbo.suspect_pages`; allocation and header pages, more than 1000
  pages of a file, or very long lists are refused — restore the file instead). The database must use the FULL or
  BULK_LOGGED recovery model and is offline (single-user) meanwhile: a tail-log backup is taken first (copy-only, so
  your log backup chain stays as it was), then the files or pages come from the full backup, the differential and
  every log backup are applied, and the tail is restored `WITH RECOVERY`. If a step fails, the script stops and says
  what state the database is in. Every log backup up to the newest must be chosen; the script checks again before it
  changes anything.
  - They can start from any full backup that holds the files: tick a backup of **files**, filegroups or a partial
    backup in the list, and its own differential and the log backups after it are chosen.
  - **Keep the database online** (Enterprise and Developer; not for files of the PRIMARY filegroup) restores while
    others keep working: only the files or pages being restored can't be read. Pause scheduled log backups until it is
    done — one taken in between has to be restored too, and the script says so.
  - **Find damaged pages** opens a `DBCC CHECKDB` script for you to run; it reads the whole database. Pages that can't
    be read or have a wrong checksum are then listed by **Load damaged pages**.
- **Target**: the database to restore into. A new name restores a copy, and the **Restore as** column moves its
  files to new names in the server's data and log folders (edit them freely).
- **Options**: overwrite (`WITH REPLACE`), close existing connections (single-user during the restore), tail-log
  backup first (when restoring over the database the backups came from: it is taken first, in single-user mode, and
  restored last, so nothing written since the last log backup is lost; if it fails the restore doesn't start), verify
  checksums (only when every chosen set has them), and the recovery state (`RECOVERY`, `NORECOVERY`, `STANDBY` with an
  undo file). **Ask before restoring each backup set** runs the script a step at a time: a bar in the query window
  names the next step, with **Continue** and **Stop here**. Under **Advanced**: keep replication settings or change
  data capture, let only owners and administrators in, and what happens to Service Broker. On Managed Instance a
  restore is one full backup from URL with no options.
- **Verify backup media** runs `RESTORE VERIFYONLY` of the chosen sets (with `CHECKSUM` when they have checksums)
  in a query window; nothing is restored.
- **Open as script** opens the T-SQL; **Restore** (asks first on a production server) runs it from `master` in a query
  window, with progress on its Messages tab.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/restore-dark.webp">
  <img src="docs/images/restore-light.webp" alt="The restore page: backup sets, the timeline and the target">
</picture>

### Backup history

Right-click a database or the **Databases** folder → **Backup History…** (operators and admins):

- **Running now**: every backup and restore running on the server — from SSMW windows, Agent jobs or other tools —
  with its target database, percent done and time left (\"preparing\" while files are created, \"finishing\" during a
  restore's recovery), refreshed every few seconds while the tab is in front, so a reload doesn't lose track of a long
  restore. Reading or verifying a backup shows too. **Stop** ends one (`KILL`, only if that same request is still
  running; needs `ALTER ANY CONNECTION`, and system sessions can't be stopped): a stopped restore leaves its database
  restoring (after `WITH REPLACE` the old database is already gone), a stopped backup `WITH INIT` leaves an empty file,
  and the whole session running it ends. Without `VIEW SERVER STATE` other sessions can't be seen; the tab says so.
- **Databases**: every database's recovery model and last full, differential and log backup, with what needs
  attention: never backed up (or not since it was restored), no full or differential backup for more than 8 days,
  and — in the full or bulk-logged recovery model — no full backup yet to start the log chain, or no log backup for
  more than 24 hours (saying whether the log is waiting on one and keeps growing). Only backups of the database as it
  is now count: not those of an earlier database with the same name, not damaged sets, copy-only log backups or
  backups to `NUL`. Databases that are offline, restoring or in standby, whose availability group prefers backups on
  another replica, or on Managed Instance (backed up automatically) aren't judged. Click a row to show only its
  backup sets.
- **Backup sets** of the last 7, 30, 90 or 365 days: finish time (start time on hover), type, name, size (compressed
  and original), who ran it, flags (copy-only, checksum, encrypted, compressed, damaged) and files. **Restore…**
  opens the Restore dialog for that database.
- **Delete history** older than a date (`sp_delete_backuphistory`, a week at a time so backups aren't blocked for
  long) or all history of the selected database (`sp_delete_database_backuphistory`, which also removes earlier
  databases of that name), with **Script** or **Delete** in a query window. It needs `sysadmin` and only removes
  records from `msdb`, never backup files.

### Backup files to and from your computer

When the administrator has set up a backup share (`SSMW_BACKUP_SHARES`, see [Backup shares](#backup-shares)):

- **Restore Database… → Upload…** sends a backup file from your computer into the share, with progress, then
  reads its backup sets. A file of the same name already there is never replaced.
- In the server file browser, a file inside the share has a **Download** button.

## Tables, diagrams and moving data

### Table designer

**New Table…** on *Tables* and **Design** on a table open the designer: the columns as a grid, and below it everything
about the chosen one. A type is typed as in T-SQL (`nvarchar(40)`, `decimal(10, 2)`, an alias type by its name) or picked;
typing in the last row adds a column, the arrows move a new one. **Primary key**, **Unique**, **Identity**, a default, a
formula, a collation and a description are set there too.

- **Indexes**, **Keys** and **Constraints** have a list each and a form for the chosen one: key and included columns in
  order, filter, fill factor and compression; foreign keys with what happens on delete and update, whether they are
  enforced and whether the rows already there are checked; checks. A name left empty gets a usual one
  (`PK_Customer`, `FK_Order_Customer`). **Triggers** lists the triggers with a script for a new one, and
  **Permissions** opens the table's own page.
- Taking out a column shows what goes with it (its default, keys, indexes and checks). A new name for a column is a
  rename, and follows into the table's own keys, indexes, checks and formulas; code elsewhere keeps the old name, which
  the question before **Apply** says.
- The bar at the bottom counts what isn't saved. **See the script** opens the `ALTER TABLE` script instead of running it;
  **Apply** runs it in a query window, as one transaction: it all works or nothing changed. What depends on a
  changed column (keys, indexes, checks, foreign keys of other tables) is dropped and made again around the change.
- What SQL Server can't change in place, such as turning identity on for a column that is there, is said and not
  worked around: SSMW never makes a second table and copies the rows behind your back. Columns that are generated,
  encrypted or part of a period are shown and left alone.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/design-dark.webp">
  <img src="docs/images/design-light.webp" alt="The table designer">
</picture>

### Database diagrams

**Database Diagram** on a database draws its tables and the foreign keys between them. A line starts at the column that
points and ends at the one it points at: a crow's foot where many rows can be, a bar where there is one, a circle when the
column may be NULL; a dashed line is a key that is turned off.

- With more than 60 tables, those with the most keys show first. The list on the left ticks others, **Add its neighbours**
  those beside the chosen table. **Columns** shows all, only those in keys, or none.
- Drag a table, or use the arrow keys (with Shift one pixel at a time). Drag the sheet to move around, Ctrl+wheel zooms, **Fit** shows
  everything, **Arrange** finds new places. Enter or a double-click opens the table's designer; Delete takes the table off the
  diagram, never out of the database.
- **SVG** and **PNG** save the picture. Which tables show, and where, is remembered for each server and database in this
  browser (or by the app). Diagrams made in SSMS aren't read.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/diagram-dark.webp">
  <img src="docs/images/diagram-light.webp" alt="A diagram of tables and their foreign keys">
</picture>

### Generate Scripts

**Generate Scripts…** on a database writes a script that makes it again: all of it, or the objects ticked in the list
(by kind, by name, one by one).

- **Structure**, **Structure and rows** or only **Rows**. Indexes, foreign keys, permissions, descriptions, and
  filegroups with partitions can be left out; without the last one, everything goes to the default filegroup of the new
  database.
- **Only what isn't there yet** leaves existing objects alone (and tables that have rows); **Drop everything first**
  drops the ticked objects, with their rows, before it makes them. To script into a database of another name, turn off
  **Begin with USE** and run the script there.
- The script goes into a query window, one `.sql` file, or a `.zip` with a file for each object, for source control.
  The page can be used again right away, and **Cancel** stops a long one.
- Everything comes in an order that runs: users, roles and schemas, types, tables, functions, views and procedures by
  what needs what, then the rows, foreign keys, triggers, role members and permissions. Rows are `INSERT` statements of up to
  1,000 rows; computed, generated and `rowversion` columns are SQL Server's own to fill.
- What can't be scripted is named at the end of the script and on the page, with the reason: encrypted modules, CLR
  modules, rows of columns that are always encrypted. Logins, jobs, row-level security policies, full-text
  indexes and the database's own options aren't part of the script.

### Import Data

**Import Data…** on a database puts the rows of a file into a new table, or into one that is there; on a table, into that
one. The file is read in the page itself, never kept by SSMW.

- **Files**: CSV and other text with separators (of any size), JSON (a list of objects, or an object on each line) and
  Excel workbooks (`.xlsx`), these two up to 200 MB.
- SSMW finds the encoding, the separator and whether the first row has the names; what it got wrong can be changed. The
  first rows show, and the types of a new table's columns come from *all* values of the file: `0123` stays text, a column
  with `1.5` in the last row is a `decimal`.
- **Existing table**: each column gets the column of the file with the same name (`Customer Id` fits `customer_id`), or
  the one you choose. Values for an `IDENTITY` column are kept. **Delete the rows that are there first** replaces them.
- **Dates and decimals**: a file says `1/2/2026` and doesn't say which number is the day. SSMW looks at the whole column, and
  tells you when it can't know. Then choose it under *Values*.
- **All or nothing**: the rows go into a temporary table first, where SQL Server converts them; then one transaction moves
  them all. Rows that SQL Server refuses are listed with their line and the reason, and can be saved as CSV. *Rows that may
  be left out* says how many of them are acceptable; with one more, nothing is imported.

The account needs the permission to insert into the table (and to create one). Triggers and constraints work as for any
other insert.

### Export Data

**Export Data…** on a table or a view saves all of its rows as CSV, an Excel workbook, JSON or (tables) an `INSERT` script,
without showing them first. Choose the columns to take. An Excel sheet holds 1,048,576 rows: more go on with the next sheet.

### Compare

**Compare…** on a database puts it beside another one, on the same server or on any other server that is open. The first is
the *source*, the second the *target* (**Swap** turns them round). The page only reads: it writes a script that makes the
target like the source and opens it in a query window on the target, where you read it and run it.

**Structure** lists the objects that differ, that only the source has and that only the target has; choose a name to see the
two definitions side by side. Spaces and comments in code, collations, filegroups and partitions, and the order of columns
don't count as differences unless you say so, and names SQL Server made up for keys and constraints never do. Tick what
goes into the script:

- Tables are changed where they are, with their rows; they are never made again. The script starts with what would be lost.
- What only the target has isn't ticked by itself: the script would drop it. New users aren't either, as they need a login.
- What can't be changed in place (a type, a partition function, the order of columns) is listed under *Left out*.
- The statements run one after the other, not in one transaction. Compare again afterwards to see that nothing is left.

**Rows** compares the tables both databases have, row by row. The two tables need the same primary key, or a unique index
on the same columns that can't be `NULL`; computed and `rowversion` columns, columns only one of them has and identity
columns outside the key are passed over. The list counts the rows that differ, and **Rows** shows the first 100 of them with
both values. The script inserts, updates and, if you tick it, deletes; it runs in one transaction. Triggers on the target
fire. A table with more than 1,000,000 rows isn't compared, and a script too long for a query window is saved as a file.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/compare-dark.webp">
  <img src="docs/images/compare-light.webp" alt="Two databases compared">
</picture>

## Servers and databases

Every page here shows its change as T-SQL with **Open as script**, and **Apply** or **Save** runs it. Changing needs the
role *operator* in SSMW, where it has accounts, and the permission on SQL Server that is named with each page.

### Server properties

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

### Database properties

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

### Database tasks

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

### Linked servers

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

### Resource Governor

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

## Logins, users and permissions

### Logins

**New Login…** on the *Logins* folder and **Properties** on a login open the Login page (SSMS: Login - New / Login
Properties): the name (changing it renames the login), how it signs in (SQL Server authentication, Windows user or
group as `DOMAIN\name`, Microsoft Entra), for SQL logins the password with **Enforce password policy**, **Enforce
password expiration** and **Must change the password at the next sign-in**, the default database and language, a
mapped credential, and under *Status* whether it may connect (`GRANT` / `DENY CONNECT SQL`), is enabled, and —
when the policy locked it out — **Unlock**. **Create login** / **Save** run on the server, in one transaction when
there is more than one statement; the password goes only there, never into a query window, the history or a draft.
**Open as script** shows the same change without it: a new SQL login gets a random password SQL Server makes up
while the script runs, and a new password for an existing login is left out with a note. Without a new password a
lock is lifted by turning the policy off and on again, which also clears the login's password history. A new login
starts like SSMS's, with the policy, expiration and a password change at the first sign-in ticked. Windows logins
aren't offered on Azure SQL Managed Instance, Microsoft Entra logins only on Managed Instance and SQL Server 2022 or
later. If the login changed since the page loaded it, Save refuses: reload and make the change again. Only the
mapped credential (`CREDENTIAL =`) is shown, not extra EKM credentials. Looking needs nothing more than browsing; creating, changing
and **Delete…** (the login's database users stay, without a login) need an operator, and SQL Server's own
permission (`ALTER ANY LOGIN`). sa can't be deleted, and SQL Server's own `##…##` logins aren't changed.

*User Mapping* on the same page lists the online databases you can open, with the login's user in each (SSMS: Login
Properties → User Mapping); past eight databases it has a filter, and changed rows stay in sight while filtering.
Ticking a database creates a user for the login there (its name unless you type another, with an optional default
schema), unticking drops that user with its permissions and role memberships (Save then always asks, naming the
databases), and changing the name or schema alters it. Each runs in its database, in the same transaction as the rest
of the save — on databases in an availability group without DTC support SQL Server may refuse that, so change those
one at a time. Some rows are marked and can't be changed: databases the login owns (`dbo`; change the owner instead),
read-only ones (also snapshots and readable secondaries), single-user ones (not opened, so their user isn't shown),
ones where you lack `ALTER ANY USER`, and ones whose catalog couldn't be read. Dropping a user that owns a schema or
objects fails as in SSMS, and nothing of the save is applied.

*Server Roles* on the same page has a box per server role (fixed ones, SQL Server 2022's `##MS_…##` ones and your
own; everyone is in public). Ticking or clearing one adds the login to it or takes it out, in the same save; only the
boxes you changed are sent, so someone else's change to the others isn't undone. sa stays in sysadmin. Adding to a
fixed role needs membership in it (sysadmin: `CONTROL SERVER`), else `ALTER ANY SERVER ROLE`.

### Database users

**New User…** on a database's *Security → Users* folder and **Properties** on a user open the User page (SSMS:
Database User - New / User Properties): the user type — a user of a login, without login, with a password (only in
contained databases and on Azure SQL Database), or a Microsoft Entra user (Azure SQL, SQL Server 2022 or later) — the
user name (changing it renames the user), the login (picked or typed; a new user takes its name until you type
another), for users with a password the password, the default schema and, for contained users in a contained database,
the default language. An existing user keeps its type; a user of a login can be pointed at another login of the same
kind (SQL, Windows or Microsoft Entra). Certificate, key and contained
Windows users are shown, and only their name (and, for Windows users, default schema) change. A page whose user was
dropped or renamed elsewhere says so instead of offering to create it. **Create user** / **Save** run the `CREATE
USER` / `ALTER USER` in the database; a password goes only there, and **Open as script** shows the change without it
(a new user with a password gets a random one SQL Server makes up). *Membership* has a box per database role
(everyone is in public): the roles ticked or cleared are joined or left in the same save, in one transaction with the
rest. The page lists the schemas the user owns:
**Delete…** on a user drops it with its permissions and role memberships, and SQL Server refuses while it owns schemas
or objects. dbo, guest, sys and `INFORMATION_SCHEMA` aren't changed or deleted. Changing users needs an operator, and
SQL Server's `ALTER ANY USER` in the database.

### Server and database roles

**New Server Role…** on the server's *Security → Server Roles* folder, **New Database Role…** on a database's
*Security → Roles* folder and **Properties** on a role open the Role page (SSMS: Server Role / Database Role - New,
their Properties): the role name (changing it renames the role), its owner (picked or typed; empty for a new role:
you) and its members — logins and server roles, or users and roles of the database, added by name and removed with
×. Fixed roles (sysadmin, db_datareader and the others) change only their members; public has none to change.
**Create role** / **Save** run in one transaction; **Open as script** shows the same statements. A database role's page
lists the schemas it owns; which server roles a server role is itself in isn't shown here (a login's are, on the
Login page, and a user's on the User page). **Delete…** drops a role
that isn't fixed; SQL Server refuses while it has members or owns schemas. Changing roles needs an operator, and
SQL Server's own permission (`ALTER ANY SERVER ROLE` / `ALTER ANY ROLE`, or membership in a fixed role to add members
to it).

### Permissions

Permissions are shown and changed from either end:

- **Securables** on a database user, a database role, a login or a server role (its menu, or the button on its page):
  on the left what it has explicit permissions on. **Add** puts something else there: in a database the database, a
  schema, a table, view, procedure or function as `schema.name`, a type, an XML schema collection, a user, a role, an
  assembly, a certificate or a key; for a login or server role the server, a login, a server role, an endpoint or an
  availability group.
- **Permissions** on any of those in the tree, and on the server itself: on the left who has explicit permissions on
  it. **Add** puts another user, role, login or server role there.

On the right is a row per permission for the pair picked, set to **None**, **Grant**, **With Grant** (it may grant it
on) or **Deny**. Only the permissions that apply are offered (a procedure has EXECUTE, not SELECT); what is set comes
first, and a filter narrows the list. A permission granted by more than one principal has a row per grantor; an entry
another principal granted is changed `AS` that grantor, since a plain `REVOKE` would leave it. Changes wait for
**Save**, which runs them in one transaction and checks after each that SQL Server recorded it; **Open as script** shows
the same statements, and **Refresh** reads the entries again. Taking back a grant option (With Grant to anything else)
needs `CASCADE`, which also takes back what was granted on to others: Save says so first. If an entry changed since the
page loaded, Save refuses: refresh and make the change again.

**Columns.** For a table, view or table-valued function, the list above the rows switches from the whole object to one
of its columns: `SELECT`, `UPDATE`, `REFERENCES` and (SQL Server 2022 and later, tables) `UNMASK`. A column has what the
whole object has until it gets its own: **As the whole object** goes back to that, and **Revoke** leaves the column out
of what the whole object was granted. Columns with permissions of their own are listed below the rows. Changing a
permission on the whole object replaces its columns' (the page says so); the two are saved one after the other.

For a user or login (not a role or a group), **Effective** next to **Explicit** lists what it ends up with on the
securable, through its own permissions, its roles and ownership, columns included: SSMW asks SQL Server
(`fn_my_permissions` while acting as it, `EXECUTE AS`, ended before anything comes back), which needs `IMPERSONATE` on
the user or login (db_owner and sysadmin have it).

The owner of something already has every permission on it, so the page doesn't change those. Fixed roles, sa, dbo, sys,
`INFORMATION_SCHEMA` and your own user or login take no permissions. Without `VIEW DEFINITION` on the database (`VIEW
ANY DEFINITION` on the server) some entries may not show. Changing permissions needs an operator, and `CONTROL` on the
securable (or the grant option) on SQL Server's side. Azure SQL Database has no server permissions to change.

### Schemas

**New Schema…** on a database's *Security → Schemas* folder and **Properties** on a schema open the Schema page
(SSMS: Schema - New / Schema Properties): the schema name and its owner (a user, role or application role, picked or
typed; empty for a new schema: you). SQL Server has no rename for a schema, so an existing one changes only its owner
(`ALTER AUTHORIZATION`); to rename, create another and move everything there (below). A new owner drops the permissions
granted on the schema itself (the page warns with their number), and modules in it may stop
reaching the old owner's objects through ownership chaining; permissions on the objects inside stay. The page says
how many objects, types and XML schema collections the schema holds. **Delete…** drops a schema; SQL Server refuses
while it holds anything. dbo, guest, sys, `INFORMATION_SCHEMA` and the fixed roles' schemas aren't changed or deleted.
Changing schemas needs an operator, and SQL Server's `CREATE SCHEMA` (a new one) or `TAKE OWNERSHIP` on it (a new
owner); giving it to someone else also needs `IMPERSONATE` on that user, or membership in that role.

**Move to Another Schema…** on a table, view, procedure, function, synonym, sequence, type or queue, and **Move to
another schema…** on a schema's page, list what the schema holds: tick what goes, choose the schema, and
`ALTER SCHEMA … TRANSFER` moves all of it or, when one can't, nothing. Constraints, triggers and indexes go with their
table. Three things a move does not carry over, and the page counts them for what is ticked: the permissions on the
things moved are dropped; other modules that name them keep the old name; and a moved procedure, function or view keeps
the text it was created with. Something another object is schema-bound to can't move. It needs an operator, and SQL
Server's `CONTROL` on the things and `ALTER` on the schema they go to.

### Data masking and row-level security

A database's *Security* folder has **Data Masking…** and **Row-Level Security…** (SSMS has no page for either). Data
Masking lists the masked columns with their function — `default()`, `email()`, `partial()` with how many characters to
show first and last and the padding between, `random()` with a range for numbers, and `datetime()` showing one part of
a date or time (SQL Server 2022+) — lets a mask be added to any column, changed or taken off, and shows who sees
through masks (`UNMASK`, granted or revoked on the whole database, or from SQL Server 2022 on one schema or table). A
changed mask is dropped and added again, so the column keeps its type, nullability and collation; everything runs in
one transaction. A mask isn't access control: readers can still filter on a masked column and work values out.
Row-Level Security lists the security policies with their filter and block predicates, turns a policy on or off, drops
a predicate or a policy (its functions stay), and writes a new policy — or a predicate for an existing one — from an
inline table-valued function, a table and a column for each of the function's parameters. One change at a time,
opened as a script or run in a query window in the database.

### Credentials

**New Credential…** on the server's *Security → Credentials* folder and **Properties** on a credential open the
Credential page (SSMS: New Credential / Credential Properties): the name, the identity (an account, or for backups to
URL `SHARED ACCESS SIGNATURE`, `S3 Access Key` or `Managed Identity`, offered as you type), the secret twice, and for
a new one a cryptographic provider when the server has one enabled. SQL Server never gives a secret back: an existing
credential keeps its own unless **Give a new secret** is ticked. A new identity without a new secret erases the stored
one (that's how `ALTER CREDENTIAL` works), so the page asks to confirm that first. There is no rename. The page lists
the logins mapped to the credential and the SQL Server Agent proxies using it, and says when its name is a backup URL.
**Open as script** shows the statement with `<secret>` in place of the secret (not a literal, so it doesn't run until you type the secret in); Save sends the real one as a plain
batch, which SQL Server keeps out of traces, and never to the query history or the audit trail. **Delete…** drops a
credential; SQL Server refuses while logins are mapped to it, and Agent proxies and backups to URL that use it stop
working. SQL Server's own `##…##` credentials aren't changed or deleted. Changing credentials needs an operator, and
`ALTER ANY CREDENTIAL` on SQL Server's side.

A database's *Security → Database Scoped Credentials* folder has **New Database Scoped Credential…**, and the same page
works there: the identity for an external data source (`SHARED ACCESS SIGNATURE`, `Managed Identity`, an account), the
secret, and the external data sources (and on SQL Server 2025 the external models) using it, which keep it from
being deleted. SQL Server keeps these secrets under
the database's master key: without one the page says so and **Script a master key** opens a template to fill in
(in a query window, so its password is kept in the draft and the query history like any query). Backups
to URL sign in with server credentials, not database scoped ones. Changing them needs an operator, and `CONTROL` on the
database on SQL Server's side; without it the folder stays empty. The same *Security* folder lists the database's
certificates, asymmetric keys and symmetric keys, with an expired certificate marked. **Properties** on one opens a
read-only page: owner, algorithm and key length, thumbprint, how the private key is kept, a certificate's subject,
issuer, serial number and validity (UTC), when its private key was last backed up, and what encrypts a symmetric key.
It warns when a certificate has expired or expires within 30 days, and when no backup of a private key is recorded.
Nothing secret is read: no key material or certificate bodies. Without `VIEW DEFINITION` on the database, only keys you
own or may view show.

### Database encryption

**Database Encryption** on a database's menu shows its transparent data encryption (TDE) state, read-only: whether it
is encrypted, the encryption key's state and algorithm, the progress while SQL Server encrypts or decrypts it, and the
certificate in master that protects the key, with a warning when it has expired or expires within 30 days, and when no
backup of its private key was made on this server (without one, the database and its backups can't be restored on
another server; a certificate restored from a file may have one elsewhere). On Azure the protector may be managed by Azure and doesn't show. The key's details need `VIEW SERVER STATE`
(`VIEW SERVER SECURITY STATE` on SQL Server 2022 and later, `VIEW DATABASE STATE` on Azure SQL Database); without it
only whether the database is encrypted shows. Turning TDE on or off is left to a query window.

## SQL Server Agent and mail

### SQL Server Agent jobs

**Job Activity Monitor** on *SQL Server Agent* lists the jobs with their state, last and next run; choose one to see
its history, start it, start it at a chosen step (**Start at Step…**), stop it, or enable and disable it. **New Job…**
on the *Jobs* folder and **Properties** on a job (or in the monitor) open the Job page: the name, owner, category,
description and whether it is enabled; the steps (Transact-SQL, CmdExec, PowerShell and the other subsystems Agent
has), each with its database or proxy, what to do on success and on failure, retries and an output file, which can be
reordered (go-to targets follow the move) and the step the job starts with; the schedules, with a summary such as
*Every 2 weeks on Monday, Friday, at 02:00* (a schedule other jobs share says that changing it changes theirs); and
the notifications (e-mail or page an operator, the Windows event log, delete the job). The page warns about steps
nothing leads to and about a job that is running. **Apply** saves only what changed, in one transaction in msdb (a
step changed in place keeps its history), and refuses if someone changed the job or its schedules since the page read
it; **Open as script** shows the same batch. After a run, **Refresh** reads the job back, and keeps your edits when the
run changed nothing. Multiserver jobs are changed on their master server. Changing jobs needs an operator, and
sysadmin or `db_owner` in msdb on SQL Server's side; only sysadmin changes a job someone else owns, or a job's owner.

### Operators, alerts and proxies

**New Operator…**, **New Alert…** and **New Proxy…** on their folders under *SQL Server Agent*, and **Properties** on
one, open its page; **Delete…** asks first and deletes it in msdb.

- **Operator**: the name, whether it is enabled, its e-mail and pager e-mail names, the pager's hours on workdays,
  Saturday and Sunday, and the alerts and jobs that tell it.
- **Alert**: an error by its number or errors of a severity (in one database or any, with text the message must
  contain), or a performance counter rising above, falling below or becoming equal to a value; whether it is
  enabled, the job it starts, the operators it tells and how (e-mail, pager), the message sent too, and the wait
  between answers. WMI alerts are listed and deleted here but changed in a query window.
- **Proxy**: the credential it runs as, the subsystems job steps may run in it, who may use it (logins, server
  roles, msdb roles; sysadmin may use every proxy) and the job steps that run in it. Proxies need a Windows
  credential, so the folder is hidden on SQL Server on Linux and on Azure SQL Managed Instance.

Like the Job page, **Apply** runs the change in one transaction in msdb and **Open as script** shows it. The pages
need sysadmin on SQL Server's side (msdb's procedures for them take nobody else), and changing needs an operator.

### Database Mail

*Management › Database Mail* (not on Express) › **Configure Database Mail…** opens one page for it, for sysadmins:

- **State**: whether Database Mail is on (the `Database Mail XPs` option; **Turn on** sets it, showing the advanced
  options only for that) and whether its queue sends messages (**Start the queue** / **Stop the queue**; stopped,
  messages wait in it).
- **Accounts**: the SMTP servers it sends through — the sender's address and name, reply-to, server, port, SSL and
  how it signs in (anonymously, as SQL Server's service account, or with a user name and password). Saving runs on
  the server: the SMTP password never goes through a query window, and **Open as script** shows `<password>` in its
  place. The stored password stays unless a new one is typed; a new user name needs its password.
- **Profiles**: the accounts each one tries, in order, and whether it is public (every msdb user in
  `DatabaseMailUserRole` may send with it) and the default public profile.
- **Send a test e-mail** through a profile, **System parameters** (retries, the largest attachment, logging level, …),
  and the latest 100 messages and log lines.

Everything but an account runs as a script in a query window (**Open as script** shows it first); the page reads
itself again when you come back to it. What you were editing stays, also after **Refresh** or a refused run: an editor
closes once the server has its changes, or with **Cancel**.
SQL Server Agent's own mail profile (for its alerts and job notifications) isn't set here yet.

## Monitoring

### Activity Monitor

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
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/activity-dark.webp">
  <img src="docs/images/activity-light.webp" alt="Activity Monitor: graphs, sessions and what they wait for">
</picture>

### Query Store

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

### Reports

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
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/reports-dark.webp">
  <img src="docs/images/reports-light.webp" alt="Disk usage of a database">
</picture>

### Extended Events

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

## Accounts and teams

This is about the web version with sign-in on. The desktop app has one user, who may do everything.

### What each role may do

| Role | Can |
|---|---|
| Reader | Connect read-only (`ApplicationIntent=ReadOnly`); browse; query windows that run only statements that read (see below). |
| Operator | Everything SQL Server allows the login to do. |
| Admin | Operator + manage SSMW users and read the audit trail. |

With `SSMW_READ_ONLY` everyone is a reader for as long as it is on (the status bar says Read-only).

A reader's query window runs a script only when every statement in it reads: queries (`SELECT`, `WITH`), `SET`
options, variables, cursors, transactions, `USE`, `PRINT`, temporary tables (`#t`) and table variables, the
`sp_help…` / `sp_who` family and the `DBCC` commands that only report (`SHOW_STATISTICS`, `SQLPERF`, `OPENTRAN`, …).
Anything else — changing data or objects, other procedures, dynamic SQL, `EXECUTE AS`, remote data, `NEXT VALUE FOR`
— stops the whole script before it runs, naming the line. So do lock hints and isolation levels that hold locks
(`HOLDLOCK`, `UPDLOCK`, `SERIALIZABLE`, `REPEATABLE READ`), and a temporary table aliased with a `#` name. Results can
be viewed but not changed in place. A reader's transaction ends with the script: SSMW rolls it back, and closes the
connection if one is still open (temporary tables go with it). This check helps; the real limit is what SQL Server
lets the login do, so give readers logins that can only read.

### SSMW accounts

With sign-in on (`SSMW_AUTH_MODE=local`, `oidc` or `proxy`), SSMW keeps its own users. They aren't SQL Server logins: each person
still connects to a server with their own login.

- **Settings → Account** shows who you are. **Change password** asks for your current password and a new one (at
  least 10 characters). Your other sessions are signed out; the browser you're using stays signed in.
- **Settings → Users** (administrators) lists everyone. **New user** creates an account with a role and a first
  password. **Change** edits the user name, display name and role, or disables the account. **Reset password** sets
  a new password for someone else. **Delete** removes the account with its saved servers, scripts and history.
- Changing someone's role, disabling them, resetting their password or deleting them signs them out everywhere.
- You can't change your own role, disable or delete yourself, and there is always at least one enabled
  administrator.
- Locked out (forgotten administrator password)? On the SSMW host run
  `docker exec -it ssmw /ssmw admin reset-password <user>`: it prints a new password once ([more commands](#commands)).
- With a sign-in service (`SSMW_AUTH_MODE=oidc`) the sign-in page has a button for it, and you get an account at your
  first visit. Its groups may decide about your role. Administrators can also have a password of SSMW's own (see
  [Sign-in with a service](#sign-in-with-a-service)).
- Behind a sign-in proxy (`SSMW_AUTH_MODE=proxy`) the proxy signs you in and out, and accounts have no passwords:
  **New user** asks only for the user name the proxy sends (often an e-mail address), and there is no **Reset
  password** or **Change password**. Depending on the settings, people the proxy lets in get an account at their first visit; then
  deleting an account doesn't keep them out: disable it (see [Behind a sign-in proxy](#behind-a-sign-in-proxy)).

### Share a server

Where SSMW has accounts, an administrator can let others use a saved server: **Share with** in its card's menu, then **Operators
and administrators** or **Everyone who can sign in**. **Nobody else** ends it.

- The others find it under **Shared with you** and connect with the logins saved in it. They can do on the SQL Server what
  those logins may, within their own role in SSMW: a reader only reads.
- They never see the passwords, can't change the server, and it isn't in their exports. Logins that
  need something typed or a person at Entra stay with their owner, so one login needs its password saved.
- Share a login made for it, with the rights they need and no more. SQL Server sees that login; SSMW's audit trail has the
  person.
- Everything you change in the server counts for everybody at once.

### Audit trail

**Settings → Audit** (administrators) lists what was done through SSMW, newest first: when, by whom, what, and the
details (server, account, file…). Refused or failed actions are marked. Search by user, action or details; **Show
older entries** goes further back; **Export CSV** downloads the whole trail. With `SSMW_AUDIT=all` every script run in
a query window is there too, with its text under **Script**. What is recorded and for how long is set by
`SSMW_AUDIT` and `SSMW_AUDIT_KEEP_DAYS` ([variables](#variables-of-the-web-version)).

### Scripts and other programs

A program runs queries on your saved servers, and on those shared with you, with an API token. No SQL Server password has
to be in the script. **Settings → Account → API tokens** makes one: give it a name, say how long it lasts (a year at most)
and whether it may only read. It is shown once. A token does what you may do and nothing more; delete it when it isn't
needed any more. A new password from an administrator ends all of them.

```sh
export SSMW=https://ssmw.example.com TOKEN=ssmw_…

# The servers: their ids, addresses and logins
curl -H "Authorization: Bearer $TOKEN" $SSMW/api/v1/servers

# A query, as a CSV file
curl --fail -H "Authorization: Bearer $TOKEN" -H 'Accept: text/csv' -o orders.csv \
  $SSMW/api/v1/servers/<id>/query \
  -d '{ "sql": "SELECT * FROM dbo.Orders WHERE OrderDate >= '"'2026-01-01'"'", "database": "Shop" }'
```

`POST /api/v1/servers/<id>/query` takes JSON:

| | |
|---|---|
| `sql` | The script. `GO` separates batches, as in a query window |
| `database` | Where it runs; otherwise the login's own database |
| `login` | The name of one of the server's logins; otherwise its default. The password has to be saved |
| `max_rows` | Rows sent of each result; the rest are left out |
| `stop_on_error` | `true`: no more batches after one with an error |

The answer comes while the script runs, one JSON object a line:

```json
{"columns":[{"name":"id","type":"int"},{"name":"price","type":"decimal(10,2)"}]}
{"row":[1,"19.90"]}
{"rows":1,"truncated":false}
{"message":{"error":false,"number":0,"class":0,"state":1,"line":3,"procedure":null,"text":"done"}}
{"end":{"errors":0,"cancelled":false,"database":"Shop","elapsed_ms":12}}
```

Look at `errors` in the last line: a script with an error in it is still answered with status 200. Decimals, dates and
large texts are strings, so that no program rounds them. A last line with `error` means that the script didn't end.

With `Accept: text/csv` the answer is the first result, and only when the whole script went well: an error before the first
row is status 400 with the reason; after it the transfer breaks off, which `curl --fail` reports too. No result at all is
status 204. An empty field is `NULL`, `""` an empty text.

Each script has a connection of its own, which closes at the end; when the program goes away, the script stops. One user
runs up to 8 at the same time, and gets status 429 beyond that. `SSMW_QUERY_TIMEOUT` and `SSMW_MAX_ROWS` count here too.

## Shortcuts

*Settings › Keyboard* lists every command with its keys and gives it others, also ones that SSMS has and SSMW doesn't.
On a Mac **Cmd** takes the place of Ctrl, except where the table says so.

| What | Web and desktop | Desktop only, as in SSMS |
|---|---|---|
| Run the selection, or everything | F5, Ctrl+E, Ctrl+Enter | |
| Stop the query | Alt+Pause (Mac: Cmd+.) | |
| Check the syntax | Ctrl+F5 | |
| Estimated plan / include the actual plan | Ctrl+L / Ctrl+M (Mac too) | |
| Include client statistics | Shift+Alt+S | |
| Show or hide the results | Ctrl+R | |
| Results as grid / text / file | Ctrl+D / Ctrl+Alt+T / Ctrl+Shift+F | – / Ctrl+T / – |
| New query | Ctrl+Alt+N | Ctrl+N |
| Open / save / save as | Ctrl+O / Ctrl+S / – | – / – / Ctrl+Shift+S |
| Move the script to another server | Ctrl+Alt+C | |
| List members (completion) | Ctrl+Space, Ctrl+J | |
| Read the names of the database again | Ctrl+Shift+R | |
| Find and replace / go to a line | Ctrl+F / Ctrl+G | |
| Comment / uncomment | Ctrl+K Ctrl+C / Ctrl+K Ctrl+U | |
| Upper / lower case | Ctrl+Shift+U / Ctrl+Shift+L | |
| Bookmark: set / next / previous / clear | Ctrl+K Ctrl+K / F2 / Shift+F2 / Ctrl+K Ctrl+L | |
| Values of a template | Ctrl+Shift+M | |
| `sp_help` on the selected name | Alt+F1 | |
| `sp_who` / `sp_lock` | | Ctrl+1 / Ctrl+2 |
| Results: change a cell / keep / cancel / next / `NULL` | F2 / Enter / Esc / Tab / Ctrl+0 | |
| Results: copy / with column names | Ctrl+C / Ctrl+Shift+C | |
| Object Explorer / details / properties | F8 / F7 / F4 | |
| Find an object in every database | Ctrl+Alt+F | Ctrl+T without a query window in front |
| Search everything | F1, Ctrl+Shift+P | |
| Read the page in front again | F5 | |
| Servers page, server 1, 2, … | Alt+1, Alt+2, Alt+3, … | |
| Server before / after | Ctrl+Alt+PageUp / Ctrl+Alt+PageDown | |
| Next / previous window; close it | Delete on its tab closes | Ctrl+Tab / Ctrl+Shift+Tab; Ctrl+F4 (Mac: Cmd+W) |
| Larger / smaller / normal size | Ctrl+Alt+Plus / Ctrl+Alt+Minus / Ctrl+Alt+0 | |
| Settings | | Cmd+, (Mac) |
| Menu bar | F10, Alt+F for *File* and so on | |

Browsers keep Ctrl+N, Ctrl+T, Ctrl+W, Ctrl+Tab and Ctrl+1 to 9 for themselves, and Firefox Ctrl+Shift+P: those are the
reason for the second column.

## Settings

What each person chooses (language, theme, keys, query options) is in *Settings* on the page and kept with their account.
What counts for the whole of SSMW is set where it runs: by variables for the web version, on the page *Settings › Limits*
in the desktop app.

### Variables of the web version

Each is also an option of `ssmw serve` (`SSMW_DATA_DIR` is `--data-dir`).

<details>
<summary><b>All variables</b></summary>

| Variable | Default (binary) | Default (Docker image) | Meaning |
|---|---|---|---|
| `SSMW_BIND` | `127.0.0.1:8080` | `0.0.0.0:8080` | Address to listen on |
| `SSMW_DATA_DIR` | `./.data` | `/data` | SSMW's own data: SQLite store, vault key, temporary exports |
| `SSMW_PUBLIC_URL` | – | – | Externally visible origin (`https://ssmw.example.com`), used for WebSocket/CSRF origin checks behind a proxy |
| `SSMW_LOG` | `info` | `info` | Log filter (`tracing` env-filter syntax, e.g. `info,ssmw_adapter_mssql=debug`). The SQL Server driver's own lines stay out unless named (`info,mssql_tds=info`): it logs a line per row and the text of every statement, which can hold passwords |
| `SSMW_LOG_FORMAT` | `pretty` | `json` | `pretty` or `json` |
| `SSMW_TLS_CERT`, `SSMW_TLS_KEY` | – | – | Certificate and key (PEM files): SSMW answers with HTTPS itself (see [HTTPS](#https)) |
| `SSMW_METRICS_TOKEN` | – | – | Turns on `/metrics` for whoever sends it (see [Monitoring](#monitoring)) |
| `SSMW_HEALTHCHECK_URL` | `http://127.0.0.1:8080/healthz` | same | URL probed by `ssmw healthcheck` (container `HEALTHCHECK`) |
| `SSMW_AUTH_MODE` | `none` | `none` | `none`: no sign-in (single user on a trusted machine; publish the port on `127.0.0.1` only). SSMW then answers only to `localhost` and IP addresses (or the `SSMW_PUBLIC_URL` host), so web pages can't reach it through DNS rebinding. `local`: SSMW accounts with sign-in — use it whenever others can reach SSMW. `oidc`: people sign in with a service they have an account at already (see [Sign-in with a service](#sign-in-with-a-service)). `proxy`: a reverse proxy in front signs people in and names them in a header (see [Behind a sign-in proxy](#behind-a-sign-in-proxy)). Servers saved while sign-in was off move to the first administrator |
| `SSMW_ADMIN_USER` / `SSMW_ADMIN_PASSWORD` | – | – | Create this administrator on first start (password ≥ 10 characters). Without them the log prints a one-time `…/setup?token=…` link. With `SSMW_AUTH_MODE=proxy` the user name alone (the one the proxy sends for them) is required on the first start |
| `SSMW_PROXY_USER_HEADER` | `Remote-User` | `Remote-User` | `SSMW_AUTH_MODE=proxy`: the request header that names the signed-in user (`X-Forwarded-User`, `X-Auth-Request-Email`, …) |
| `SSMW_PROXY_NEW_USERS` | `off` | `off` | `SSMW_AUTH_MODE=proxy`: people the proxy lets in that SSMW doesn't know yet get an account with this role (`reader`, `operator`); with `off` an administrator adds them first |
| `SSMW_OIDC_ISSUER` | – | – | `SSMW_AUTH_MODE=oidc`: the sign-in service's address, as it writes it itself, such as `https://id.example.com/realms/work` |
| `SSMW_OIDC_CLIENT_ID` / `SSMW_OIDC_CLIENT_SECRET` | – | – | SSMW as it is registered there. Without a secret it is a public client |
| `SSMW_OIDC_NAME` | the service's host name | same | What the button on the sign-in page calls it: *Sign in with …* |
| `SSMW_OIDC_ALLOWED` | – | – | Groups that may sign in, comma separated. Empty: **everyone who has an account there** |
| `SSMW_OIDC_ADMINS` / `SSMW_OIDC_OPERATORS` | – | – | Groups whose people are administrators or operators; everybody else is a reader. With one of them set, the service decides about roles, at every sign-in; with none, administrators do in Settings → Users |
| `SSMW_OIDC_ROLE_CLAIM` | `groups` | `groups` | Where the service says the groups: a claim, or a path such as `realm_access.roles` |
| `SSMW_OIDC_SCOPES` | `profile email` | `profile email` | What SSMW asks for besides `openid`, separated by spaces |
| `SSMW_READ_ONLY` | `false` | `false` | Everyone acts as a reader, whatever their role: connections ask for `ApplicationIntent=ReadOnly`, query windows run only statements SSMW's check finds read-only, nothing administrative runs, and SSMW's accounts don't change (the `ssmw admin` commands still work). The status bar says Read-only. Stored roles stay for when it is off again. It limits SSMW, not the saved logins: for a guarantee, use logins that can only read |
| `SSMW_SECRET_KEY` | generated `<data dir>/secret.key` | same | Master key for saved credentials (base64 of 32 bytes). Keep it with your backups |
| `SSMW_ALLOWED_TARGETS` | `*` | `*` | SQL Servers SSMW may connect to: `*`, host names, `*.suffix`, IPs, CIDRs (comma separated). Link-local / cloud metadata addresses are refused unless listed explicitly as IP/CIDR |
| `SSMW_LOOPBACK_HOST` | unchanged | `host.docker.internal` | Where `localhost`/`127.0.0.1` connections go. In a container loopback would be the container itself, so SSMW sends them to your machine. `off` disables |
| `SSMW_ENTRA_CLIENT_ID` | – | – | The Microsoft Entra application people sign in to for SQL Server, by its client id. Without it SSMW uses the one Microsoft's own libraries use for developer tools, which Entra's page shows as Microsoft Azure CLI. For your own: register an application, allow public client flows, add the redirect address `http://localhost` as *Mobile and desktop applications* and the delegated permission *Azure SQL Database → user_impersonation* |
| `SSMW_ENTRA_AUTHORITY` | – | – | Another sign-in service, for a private Azure (`https://login.example.com`). Azure Government and Azure in China are found by the server's name |
| `SSMW_MANAGED_IDENTITY` | `false` | `false` | Offer the managed identity of the Azure computer, container or cluster SSMW runs on as a way to sign in to SQL Server. Everybody who uses this SSMW can then do on every server what that identity may |
| `SSMW_KERBEROS` | `false` | `false` (`true` in the `-kerberos` images) | Offer SSMW's own Windows account as a way to sign in to SQL Server: see [A Windows account for SSMW](#a-windows-account-for-ssmw) |
| `SSMW_QUERY_HISTORY` | `on` | `on` | Keep each user's query history in SSMW's database (encrypted with the vault key). `off` keeps none and deletes what was stored |
| `SSMW_MAX_ROWS` | `10000000` | `10000000` | Most rows a query window keeps per result set, whatever its Query Options ask for (it says when rows were left out). Lower it to protect SSMW's and the browser's memory |
| `SSMW_QUERY_TIMEOUT` | `0` | `0` | Seconds a script in a query window may run before it is stopped as if the user cancelled it (attention, then `KILL` of that session); the window says why. `0`: no limit |
| `SSMW_SESSION_GRACE` | `300` | `300` | Seconds a browser tab's SQL Server connections are kept after its connection to SSMW is lost (network, proxy restart, a sleeping laptop). A reconnect within that time finds its open transactions and temp tables as they were; after it they are closed and open transactions roll back. `0` closes them at once. Closing or reloading the page, or signing out, always closes them at once |
| `SSMW_TRUSTED_PROXIES` | – | – | Comma-separated IPs/CIDRs of reverse proxies. With `SSMW_AUTH_MODE=proxy` (required there) only these may name the user. Client addresses in logs are the connecting peer's, so behind a proxy they show the proxy |
| `SSMW_BACKUP_SHARES` | – | – | Folders both SQL Server and SSMW can reach, as `server_path=local_path` pairs separated by `;` (e.g. `/var/opt/mssql/backup=/backups`). Operators and admins can download backup files from them and upload `.bak`/`.trn`/`.dif`/`.bacpac` files into them. Mount the same storage into both containers; each folder must exist when SSMW starts |
| `SSMW_MAX_UPLOAD_MB` | `20480` | `20480` | Largest backup file accepted by an upload, in MB |
| `SSMW_SECURE_COOKIES` | on with HTTPS (`SSMW_TLS_CERT`, or `SSMW_PUBLIC_URL` is `https://…`) | same | Force the session cookie's `Secure` flag on or off |
| `SSMW_AUDIT` | `admin` | `admin` | What the audit trail in SSMW's database records (administrators read it in **Settings → Audit** and export it as CSV). `admin`: sign-ins (and refused ones: of nobody signed in, 60 a minute one by one, the rest counted), account changes, saved servers exported or imported, backup credentials and certificates set, sessions killed, backup files moved, jobs started, key rotations and the `ssmw admin` commands. `all`: that and every script run in a query window, with its text (encrypted with the vault key; scripts can hold passwords). `off`: nothing new (what is stored stays until it ages out). The same events also go to the log (unless `SSMW_LOG` turns `audit` off) |
| `SSMW_AUDIT_KEEP_DAYS` | `90` | `90` | Days an audit entry is kept; older ones are deleted at start and daily. `0`: for good. Either way at most the newest million entries are kept |

</details>

### Settings of the desktop app

**Settings → Limits**, kept in `settings.json` in the app's data folder and read when the app starts:

| Setting | In `settings.json` | Same as |
|---|---|---|
| Read-only | `readOnly` | `SSMW_READ_ONLY` |
| Time limit | `queryTimeout` | `SSMW_QUERY_TIMEOUT` |
| Most rows kept | `maxRows` | `SSMW_MAX_ROWS` |
| Allowed servers | `allowedTargets` | `SSMW_ALLOWED_TARGETS` |
| Microsoft Entra application | `entraClientId` | `SSMW_ENTRA_CLIENT_ID` |
| Query history | `queryHistory` | `SSMW_QUERY_HISTORY` |
| Audit, days kept | `audit`, `auditKeepDays` | `SSMW_AUDIT`, `SSMW_AUDIT_KEEP_DAYS` |
| Backup folders | `shares`, a list of `{ "server": …, "local": … }` | `SSMW_BACKUP_SHARES`; a folder that isn't there is left out until the next start |

A `settings.json` that can't be read keeps the app from starting, and it says why: it never falls back to less strict
settings. The data folder also holds the app's log, `ssmw.log`: `~/Library/Application Support/SSMW` on macOS,
`%LOCALAPPDATA%\SSMW` on Windows, `~/.local/share/ssmw` on Linux.

### Where the data is, and a copy of it

SSMW keeps its own things (accounts, saved servers, scripts, history, audit trail) in one SQLite file, `ssmw.db`, in its data
folder. Passwords, scripts and history in it are encrypted with the *vault key*. Your databases are never copied there.

| | Folder | Vault key |
|---|---|---|
| Docker | the volume at `/data` | `secret.key` in it, or `SSMW_SECRET_KEY` |
| Program file | `./.data`, or `--data-dir` | the same |
| Desktop app | `~/Library/Application Support/SSMW`, `%LOCALAPPDATA%\SSMW`, `~/.local/share/ssmw` | the system's keychain; `secret.key` where there is none |

**A copy.** Stop SSMW and copy the whole folder:

```sh
docker stop ssmw
docker run --rm -v ssmw-data:/data -v "$PWD":/copy alpine tar -czf /copy/ssmw-data.tar.gz -C /data .
docker start ssmw
```

Keep it as safe as the passwords in it: with the key file beside the data, whoever has the copy has the logins. With
`SSMW_SECRET_KEY` the key is somewhere else, and has to be kept too: **without the key nobody can read the passwords
again.** The app's key is in the keychain of your computer, so a copy of the app's folder opens on that computer only. To take servers
to another one, use *Export…* with a passphrase.

### Sessions and passwords

- Sign-in is off by default. With `SSMW_AUTH_MODE=local` and no `SSMW_ADMIN_*`, the log shows a one-time setup link;
  open it to create the first administrator. Behind a sign-in proxy (`proxy`) the sessions are the proxy's; the rest
  of this list is about `local` and `oidc`.
- Sessions last 7 days at most (12 hours after a sign-in with a service) and end after 12 hours without activity. Cookies are `HttpOnly; SameSite=Strict`.
- Five wrong passwords lock the user name and the client address for 30 seconds, doubling up to 15 minutes.
- Files in the data directory are owner-only (`0700` directory, `0600` database and key).

### Commands

- `ssmw` / `ssmw serve` — run the server
- `ssmw healthcheck` — exit 0 when the server answers `GET /healthz`
- `ssmw admin reset-password <user> [--enable] [--password-stdin]` — a new password for someone who can't sign in
  (for example the only administrator); `--enable` also re-enables a disabled account. Their sessions end.
- `ssmw admin create-user <user> [--role reader|operator|admin] [--display-name <name>] [--password-stdin]`
- `ssmw admin rotate-key [--new-key-stdin]` — seal every saved password, script and history entry with a new vault
  key, all or nothing. SSMW must be stopped (one SSMW holds a data directory at a time, `ssmw.lock`). With the key
  file, a new `secret.key` replaces it: back it up with the data. With `SSMW_SECRET_KEY`, make the new key first and
  store it where `SSMW_SECRET_KEY` comes from, then pipe it in and start SSMW with it (see below).
- `ssmw --version`

The `admin` commands work on `SSMW_DATA_DIR` (or `--data-dir`), also while the server runs:
`docker exec -it ssmw /ssmw admin reset-password admin`. Without `--password-stdin` they make up a random password and
print it once on standard output; audit lines go to standard error and into the audit trail. A lockout from wrong passwords is kept by the
running server and ends on its own (at most 15 minutes).

`rotate-key` needs the server stopped, so it runs in a container of its own on the same data, with the same image
tag as the server:

```sh
# docker run, key file in the data volume
docker stop ssmw && docker run --rm -v ssmw-data:/data rawandfaraidun/ssmw admin rotate-key && docker start ssmw
# docker compose (the service is `ssmw`)
docker compose stop ssmw && docker compose run --rm ssmw admin rotate-key && docker compose start ssmw
# SSMW_SECRET_KEY: keep the new key before using it — SSMW never shows it, and the old one stops working
NEW_KEY=$(openssl rand -base64 32)   # store it in your secret store now
docker stop ssmw
printf %s "$NEW_KEY" | docker run --rm -i -e SSMW_SECRET_KEY -v ssmw-data:/data rawandfaraidun/ssmw \
  admin rotate-key --new-key-stdin
# then start SSMW with SSMW_SECRET_KEY set to the new key
```

At start SSMW checks that its key is the one the data was sealed with and refuses another (a wrong
`SSMW_SECRET_KEY`, a key file from elsewhere) with a message instead of failing on each saved password later. If a
rotation stops between sealing and replacing the key file, the next start finishes it. The lock is per machine: don't
run two SSMWs on one data folder from different machines or VMs. A rotation doesn't change backups or copies of the
data made before it: they still open with the old key.

### HTTPS

Passwords and results go through the connection between browser and SSMW, so it should be HTTPS as soon as others than
you use it. Either a reverse proxy does that (next section), or SSMW itself:

| | |
|---|---|
| `SSMW_TLS_CERT` | The certificate, PEM, followed by those between it and the root (`fullchain.pem`) |
| `SSMW_TLS_KEY` | Its key, PEM in PKCS#8 form without a passphrase (`BEGIN PRIVATE KEY`; `openssl pkcs8 -topk8 -nocrypt -in key.pem -out key8.pem` converts another) |

SSMW then answers with HTTPS only (TLS 1.2 and 1.3) on `SSMW_BIND`, and marks its cookies `Secure`. It looks at both files
once a minute: a renewed certificate is taken over without a restart, and one that doesn't fit is logged while the old one
stays. The container runs as user 65532, which must be able to read the key.

```sh
docker run -d --name ssmw -p 443:8080 -v ssmw-data:/data \
  -v /etc/ssmw/tls:/tls:ro -e SSMW_TLS_CERT=/tls/fullchain.pem -e SSMW_TLS_KEY=/tls/privkey.pem \
  -e SSMW_AUTH_MODE=local -e SSMW_PUBLIC_URL=https://ssmw.example.com rawandfaraidun/ssmw
```

A certificate that your browser doesn't trust protects from nobody who can change what goes over the network; for trying
it out one that signs itself is enough. SSMW doesn't send `Strict-Transport-Security` (it would count for every port of
that name) and doesn't answer to plain `http://`. On the open internet use a proxy, which also limits connections.

### Behind a reverse proxy

Set `SSMW_PUBLIC_URL` to the address people open, and `SSMW_TRUSTED_PROXIES` to the proxy's address. The proxy must
pass WebSocket upgrades for `/ws`. SSMW pings every socket each 20 seconds, so the usual 60-second idle timeout of
proxies doesn't cut it. If a socket is cut anyway (the proxy restarts), the page reconnects and gets its SQL Server
connections back within `SSMW_SESSION_GRACE`.

### Sign-in with a service

With `SSMW_AUTH_MODE=oidc` people sign in with an account they have already: Entra ID, Google, Okta, Keycloak, Authentik,
or anything else that speaks OIDC.

1. Register SSMW there as a web application. The redirect address is the address people open, and
   `/api/auth/oidc/callback` behind it: `https://ssmw.example.com/api/auth/oidc/callback`.
2. Start SSMW:

   ```sh
   docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data \
     -e SSMW_AUTH_MODE=oidc -e SSMW_PUBLIC_URL=https://ssmw.example.com \
     -e SSMW_OIDC_ISSUER=https://id.example.com/realms/work -e SSMW_OIDC_CLIENT_ID=ssmw -e SSMW_OIDC_CLIENT_SECRET \
     -e SSMW_OIDC_NAME='Example Company' \
     -e SSMW_OIDC_ALLOWED=staff -e SSMW_OIDC_OPERATORS=developers -e SSMW_OIDC_ADMINS=dba \
     rawandfaraidun/ssmw
   ```

3. Without groups, the first administrator is an SSMW account: `SSMW_ADMIN_USER` and `SSMW_ADMIN_PASSWORD`, or the link in
   the log. They sign in behind *Administrators: sign in with a password*, and give the others their roles. Such an
   account is worth having in any case, for the day the service doesn't answer.

How it works:

- Somebody gets an account at their first sign-in. It belongs to that person at the service, whatever they are called
  later; a user name that is taken gets a number.
- `SSMW_OIDC_ALLOWED` empty means everybody with an account at the service. For a public one that is **the whole world**:
  always name who may come in.
- Changes of groups count from the next sign-in, 12 hours later at most. Somebody who leaves can't sign in again, but
  their API tokens go on until they end: disable the account in Settings → Users.
- Signing out of SSMW doesn't sign out at the service.
- When a sign-in fails, the page says so in a few words and the log says why.

| Service | `SSMW_OIDC_ISSUER` | Groups |
|---|---|---|
| Entra ID | `https://login.microsoftonline.com/<tenant id>/v2.0` | Best with *App roles* of the application: `SSMW_OIDC_ROLE_CLAIM=roles`. With a *groups* claim, groups are their object ids, and people in very many of them come without any |
| Google | `https://accounts.google.com` | It says no groups. `SSMW_OIDC_ROLE_CLAIM=hd` with `SSMW_OIDC_ALLOWED=example.com` lets in the people of one Workspace |
| Keycloak | `https://<host>/realms/<realm>` | Roles of the realm: `SSMW_OIDC_ROLE_CLAIM=realm_access.roles`, with *Add to ID token* or *Add to userinfo* on in the `roles` scope. Or a *Group Membership* mapper |
| Okta | `https://<host>/oauth2/default` | A *groups* claim in the authorization server |
| Authentik | `https://<host>/application/o/<slug>/` | In `groups` already |

### Behind a sign-in proxy

With `SSMW_AUTH_MODE=proxy` a reverse proxy that signs people in (oauth2-proxy, Authelia, Authentik, Caddy
`forward_auth`, …) decides who gets in, and SSMW believes the user name it sends in `SSMW_PROXY_USER_HEADER`. SSMW
has no sign-in page then, and its accounts have no passwords; they still carry each person's role, servers and
settings.

- `SSMW_TRUSTED_PROXIES` must list the proxy's own address, and `SSMW_PUBLIC_URL` the address people open (SSMW
  refuses to start without them). From any other address the header is dropped, so someone who reaches SSMW directly is
  nobody. Anything that can connect from a trusted address can name anyone, administrators included:
  - Give the proxy a fixed address on a network of its own (`ipv4_address` in compose) and trust exactly that one.
    Never a subnet: in Docker it holds the gateway (`.1`, where published ports and the host come from) and the other
    containers. Never `127.0.0.1` on a shared host.
  - Publish no SSMW port; only the proxy reaches it.
  - Send every route to SSMW through the proxy's sign-in step, with no bypass rules (except `/api/v1/`, if programs use
    [the API](#programs-and-the-api)).
  - Put a value in the header that people can't choose: a verified e-mail address or the identity provider's fixed
    user id, not a display name or a self-chosen user name. Someone who could pick `SSMW_ADMIN_USER`'s name would be
    the administrator.
  - Switching from `local` to `proxy` keeps the accounts and finds them by name: the proxy's names must be the same
    people's.
- The proxy must set the header itself on every request, WebSocket upgrades to `/ws` included, and remove a header of
  that name sent by the browser. A request that carries the header twice is refused.
- User names are 1–64 characters of `a–z`, `0–9`, `.`, `_`, `-`, `+` and `@` (e-mail addresses fit), compared without
  case. A name outside that set is refused.
- The first start needs `SSMW_ADMIN_USER`: the name the proxy sends for the first administrator. Whoever the proxy
  lets in first doesn't become the administrator.
- By default (`SSMW_PROXY_NEW_USERS=off`) an administrator adds people in Settings → Users first (no password asked);
  anyone else the proxy lets in sees a message instead of SSMW. With `reader` or `operator` everyone the proxy lets in
  gets such an account at their first visit, and can connect to any server `SSMW_ALLOWED_TARGETS` allows: narrow both
  (a group rule at the proxy, a target list here). Deleting such an account doesn't keep them out (they come back with
  an empty one); disable it.
- Cross-site downloads of backup files are refused (the proxy's cookie may be sent along where SSMW's own isn't).
- Signing out happens at the proxy. An open window re-checks its account every 30 seconds (disabled, another role)
  but doesn't see the proxy's sign-out until it loads again.

```sh
SSMW_AUTH_MODE=proxy SSMW_TRUSTED_PROXIES=172.30.0.10 SSMW_PUBLIC_URL=https://ssmw.example.com \
  SSMW_PROXY_USER_HEADER=X-Forwarded-Email SSMW_ADMIN_USER=ana@example.com ssmw
```

### Programs and the API

Scripts and other programs reach saved servers with an API token ([how](#scripts-and-other-programs)).
Tokens need sign-in on. Behind a sign-in proxy, let `/api/v1/` through without its sign-in step: SSMW asks for the token
there and believes nothing else, not even the proxy's header.

### A Windows account for SSMW

For companies whose SQL Servers take Windows accounts only. SSMW signs in to them with one account of its own, by
Kerberos: **every user of that SSMW can do what that account may**, and SQL Server sees that account, not the person
(SSMW's audit trail has the person). Give it an account with few rights, and turn sign-in on. The desktop app doesn't need
this: it signs in as the person who started it.

It needs an image of its own, because the usual one has no Kerberos library: the same tags with `-kerberos` at the end.

1. In the domain, make an account, such as `ssmw`, and a keytab for it. On Windows:

   ```bat
   ktpass /princ ssmw@COMPANY.EXAMPLE /mapuser ssmw@COMPANY.EXAMPLE /crypto AES256-SHA1 /ptype KRB5_NT_PRINCIPAL ^
     /pass * /out ssmw.keytab
   ```

2. Write a `krb5.conf`:

   ```ini
   [libdefaults]
   default_realm = COMPANY.EXAMPLE
   rdns = false
   ```

3. Start SSMW with both. The keytab is a password: only uid 65532 (SSMW) should be able to read it.

   ```sh
   docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data -e SSMW_AUTH_MODE=local \
     -v "$PWD/krb5.conf:/etc/krb5.conf:ro" -v "$PWD/ssmw.keytab:/run/secrets/ssmw.keytab:ro" \
     rawandfaraidun/ssmw:latest-kerberos
   ```

4. In SQL Server: `CREATE LOGIN [COMPANY\ssmw] FROM WINDOWS`, with the roles it needs.
5. Add the server by its full name (`sql1.company.example`) and choose **SSMW's own Windows account**.

The container has to find the domain controllers and SQL Servers by name: with Docker, `--dns` names the domain's DNS
server. SQL Server needs its service principal name (`setspn -L <its account>` shows `MSSQLSvc/…`). SSMW gets the tickets
and new ones by itself; they stay in memory. `KRB5_CLIENT_KTNAME` names another place for the keytab, `KRB5_TRACE=/dev/stderr`
writes to the log what Kerberos does. A binary you run yourself on Linux does the same with `SSMW_KERBEROS=true` when it
wasn't built for musl.

### Backup shares

SQL Server writes backups on its own machine, so the browser can only reach them through a folder SSMW can see too.
With Docker, mount one volume into both containers. SQL Server's image runs as user and group 10001 and makes backups
only that user and group can read, SSMW's runs as 65532, and a new volume belongs to root. So hand the folder to
SQL Server once, and add its group to SSMW:

```yaml
services:
  backups-init:
    image: mcr.microsoft.com/mssql/server:2025-latest
    user: root
    entrypoint: ["sh", "-c", "chown 10001:10001 /backups && chmod 2770 /backups"]
    volumes: [backups:/backups]
  mssql:
    depends_on: { backups-init: { condition: service_completed_successfully } }
    volumes: [backups:/var/opt/mssql/backup]
  ssmw:
    depends_on: { backups-init: { condition: service_completed_successfully } }
    group_add: ["10001"]
    environment:
      SSMW_BACKUP_SHARES: /var/opt/mssql/backup=/backups
    volumes: [backups:/backups]
volumes:
  backups:
```

Without Docker the same holds: SSMW's account needs to read SQL Server's backup files, and to write to the folder for
uploads. When it can't, SSMW says so at the download or upload.

Only plain ASCII file names directly inside a share are served (no sub-folders, hidden files, symbolic or hard
links, or special files). Uploads never replace an existing file. They go up in pieces of 32 MB, so a lost connection
(or a restart of SSMW) only costs the current piece: the browser goes on by itself, and choosing the same file again
within a day goes on too. Each user uploads one file at a time, two run in all, and a request idle for a minute is
dropped. One user's unfinished uploads together take up no more than `SSMW_MAX_UPLOAD_MB` (the oldest go first), they
are hidden files (`.….ssmw-upload`) deleted after a day, and 1 GB of disk is kept free. A reverse proxy in front of
SSMW must allow request bodies of 32 MB (nginx: `client_max_body_size 32m`). Uploaded files are created readable by
everyone on the machine (`0644` before the umask) so SQL Server's account can restore them. Every transfer and every
refusal is logged (`backup file …` events, with the user and client address) even when `SSMW_LOG` is above `info`.

### Health checks

- `GET /healthz` — the process is up.
- `GET /readyz` — SSMW can serve requests: its own database answers (`503` otherwise).

### Metrics for Prometheus

`SSMW_METRICS_TOKEN` (16 characters or more; `openssl rand -hex 32` makes one) turns on `GET /metrics` in the text format
that Prometheus reads, for whoever sends `Authorization: Bearer <token>`. It is a token of its own, not an API token.

```yaml
scrape_configs:
  - job_name: ssmw
    authorization: { credentials_file: /run/secrets/ssmw_metrics_token }
    static_configs: [{ targets: ["ssmw:8080"] }]
```

| Name | What it says |
|---|---|
| `ssmw_info` | Version and build, as labels |
| `ssmw_tabs`, `ssmw_tabs_waiting` | Browser tabs connected; lost ones whose SQL Server connections wait for them (`SSMW_SESSION_GRACE`) |
| `ssmw_scripts_running` | Scripts that run now, of pages and of programs |
| `ssmw_scripts_total{result}` | Scripts that ended: `completed`, `errors` (a statement failed), `cancelled`, `failed` (the script couldn't run) |
| `ssmw_script_seconds_total`, `ssmw_rows_total` | The time they took and the rows they sent, all together |
| `ssmw_sign_ins_total{result}` | Sign-ins to SSMW: `ok`, `refused` |
| `process_start_time_seconds`, `process_resident_memory_bytes` | When SSMW started; the memory it takes (Linux) |

The numbers count from the start of SSMW and name no user, server or script.

## Security

SSMW holds logins to databases, so read this before others can reach it.

- **Turn sign-in on** (`SSMW_AUTH_MODE`) and give each person the smallest role that is enough.
- **Use HTTPS**, from SSMW itself or a proxy.
- **Name the servers it may reach** (`SSMW_ALLOWED_TARGETS`): otherwise it is a way into your network.
- **Save logins with few rights.** Nothing in SSMW gives more rights than the login has, and nothing takes any away.
- **Keep the vault key apart** (`SSMW_SECRET_KEY`), and copy the data.
- Don't put it on the open internet. If it has to be there, put a proxy that signs people in before it.

How it protects what it holds: passwords are encrypted (XChaCha20-Poly1305) and never sent back to the page; accounts' own
passwords are hashed with Argon2id; only the page that SSMW served may talk to it; names in scripts are always quoted, values are
parameters; a certificate of a SQL Server is checked unless you say otherwise; statements that hold a password don't go
into the history, the audit trail or the log. The server inside the desktop app answers nobody but its own window. More in
[the design](docs/security.md) and [the threat model](docs/threat-model.md).

SSMW sends nothing about you or your servers to anybody. It calls your SQL Servers, the sign-in service if you use one, and,
in the desktop app, GitHub to look for a newer version (*Settings › About* switches that off).

Found a hole? Please report it [privately](SECURITY.md).

## When something fails

| You see | It means | What helps |
|---|---|---|
| *Server not found*, *cannot connect* | Nothing answers at that address | Is SQL Server started, TCP/IP on, the port open in the firewall? A named instance (`host\name`) needs the SQL Server Browser service (UDP 1434), or give the port instead |
| … *SSMW runs in a container, where `localhost` is the container itself* | The container has no way to your computer | Start it with `--add-host=host.docker.internal:host-gateway` |
| *Certificate not trusted* | The server made its certificate itself | For your own test server: **Trust it and test again**. Else give the server a real one, or *Host name in certificate* if it is made out to another name |
| *Could not encrypt the connection* | The server is too old for TLS 1.2, or has it turned off | Update SQL Server |
| *Login failed (error 18456)* | SQL Server refused the login | Name and password; is SQL Server sign-in allowed (*Properties › Security*), the login enabled, its default database online? The server's error log says which |
| *signing in with the Windows account failed* | No Kerberos ticket, or none for this server | `klist`; `kinit name@COMPANY.EXAMPLE`; use the server's full name |
| *… is not in SSMW_ALLOWED_TARGETS* | SSMW may not reach that server | An administrator adds it |
| *another SSMW is running on …* | Two programs on one data folder | Stop the other, or give this one a folder of its own |
| SSMW doesn't start and names the vault key | The data was made with another key | Start it with the right `SSMW_SECRET_KEY` or `secret.key`. There is no way around it |
| *Disconnected · retrying…* in the status bar | The page lost SSMW | Wait: open transactions are [kept for five minutes](#when-the-connection-to-ssmw-drops). Behind a proxy: does it pass WebSockets on `/ws`? |
| The page stays empty or says it is from another build | An old page in the browser's memory | Load it again |
| Folders are empty, pages say that a permission is missing | The login may not see it | The page names the permission; *Permissions* on the server or database gives it |
| No browser notifications | They need HTTPS or `localhost`, and your permission | The lock beside the address |
| The administrator's password is lost | | `docker exec -it ssmw /ssmw admin reset-password <user>` prints a new one |

SSMW's log says more: `docker logs ssmw`, or `ssmw.log` in the desktop app's data folder. It holds no passwords. Something is wrong
in SSMW itself? [Report it](https://github.com/rawand-faraidun/ssmw/issues), with the version (*Help*) and what you did.

## Limits

- **SQL Server**: 2017, 2019, 2022 and 2025 are tested, on Linux. 2016 and Azure SQL (Database and Managed Instance) are
  written for, following Microsoft's documentation, but not tested. Older versions don't work.
- **Browsers**: Chromium (Chrome, Edge) and WebKit (Safari) are tested, in their current versions; Firefox isn't. On a
  phone the pages open, but they are made for a larger screen.
- **Early**: until version 1.0 settings and data may change. SSMW takes older data along; it can't go back.
- **Not in SSMW**: Policy-Based Management, Maintenance Plans, Data Collection, setting up replication and availability
  groups, Analysis, Integration and Reporting Services, database-scoped Extended Events of Azure SQL Database, debugging.
- **BACPAC and DACPAC files** are neither read nor written ([why](docs/adr/0014-no-bacpac.md)). Instead: back up and
  restore; **Generate Scripts…** with rows, also into or out of Azure SQL Database; **Compare…** to bring one database's
  structure or rows to another. For the file itself use Microsoft's `SqlPackage`.
- **A Windows password** can't be typed: SSMW uses the account you are signed in with, in the desktop app.

## Development

SSMW is written in Rust: the server (Axum, Tokio, Microsoft's `mssql-tds` driver), the screens (Leptos, as WebAssembly), the
app (Tauri) and the tools. Only the editor, CodeMirror, is JavaScript. All of it builds in a container; you need Docker and
nothing else:

```sh
git clone https://github.com/rawand-faraidun/ssmw && cd ssmw
make start-sql   # SSMW on http://localhost:8080 and a SQL Server with example data (`mssql`, sa / Ssmw-Dev-Passw0rd!)
make check       # everything CI checks
make stop
```

To work on it, open the folder in its devcontainer, where `cargo xtask dev` reloads the page as you save.

| | |
|---|---|
| [CONTRIBUTING.md](CONTRIBUTING.md) | How to take part |
| [docs/development.md](docs/development.md) | Tools, commands, tests, the desktop app on each system |
| [docs/architecture.md](docs/architecture.md) | Layers, crates, how it runs |
| [docs/protocol.md](docs/protocol.md) | What page and server say to each other |
| [docs/ui.md](docs/ui.md) | Rules for the screens |
| [docs/languages.md](docs/languages.md) | Adding a language |
| [docs/security.md](docs/security.md), [docs/threat-model.md](docs/threat-model.md) | How SSMW protects what it holds, and from whom |
| [docs/release.md](docs/release.md) | How a version comes out |
| [docs/adr](docs/adr) | Why things are as they are |

## Licence

[AGPL-3.0](LICENSE). You may use, change and pass on SSMW; who offers a changed SSMW to others over a network must give them
its source.

SSMW is an independent project and **not affiliated with, endorsed by, or sponsored by Microsoft**. "SQL Server", "Azure",
"Windows" and "SQL Server Management Studio" are trademarks of Microsoft Corporation.
