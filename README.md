# SSMW — SQL Server Management Workbench

Manage Microsoft SQL Server and Azure SQL from any browser, on any OS. SSMW brings the everyday workflows of
SQL Server Management Studio — connect, browse, query, script, back up and restore, monitor, administer — to a
small self-hosted web app: one static binary, one tiny Docker image.

> **Status:** early (0.x) — settings and stored data may still change between versions. What is listed under *Works today* is built and
> tested against real SQL Servers; *Planned* is not there yet. See the [user guide](docs/user-guide.md).

## Works today

- **Servers** — saved servers with several saved logins each (encrypted), folders, favorites, search, databases
  drawn by size, every open server in its own workspace, import from SSMS `.regsrvr`, encrypted export bundles
- **Object Explorer** — databases, tables, columns, keys, constraints, indexes, views, procedures, functions,
  security, Agent, … with SSMS-style details, a Properties pane and Object Explorer Details (F7)
- **Query windows** — each with its own connection like in SSMS; `GO` batches, a safe SQLCMD subset, cancel;
  results streamed into a virtual grid (a million rows stay smooth) or as text; messages that jump to the error
  line; query options; open/save `.sql`; drafts that survive a reload; searchable history; save results as CSV,
  TSV, JSON, Excel or an `INSERT` script; script templates and your own saved scripts
- **IntelliSense** — completion from the database's metadata (objects, columns, aliases, parameters, functions),
  parameter info, quick info, squiggles, Parse, a conservative formatter
- **Scripting** — Script As CREATE / ALTER / DROP for tables, views, procedures, functions and triggers; Select Top
  1000 Rows; Edit Top 200 Rows with a script you review before it runs
- **Execution plans** — estimated and actual plans, live query statistics, missing-index scripts, save and open
  `.sqlplan`
- **Backup & restore** — full, differential and log backups with their options (stripes, URL, compression,
  encryption, verify), several databases at once, schedules as Agent jobs; restore with point in time, relocation,
  tail-log, file and page restore; a file browser for the server's disks; download and upload of backup files;
  running operations with progress and stop; backup history and a health report
- **Monitoring** — Activity Monitor (sessions, blocking, locks, kill, waits, file I/O, expensive queries), Query Store
  top queries with plan forcing, disk usage and index reports with maintenance scripts, Job Activity Monitor, SQL Server
  and Agent logs
- **Made to fit** — light, dark and high-contrast themes, accent colors, zoom, SSMS's keys, a search for everything (F1);
  English and Central Kurdish, with right-to-left layout ([add a language](docs/languages.md))
- **Security** — logins, users, roles, schemas and their members; permissions with an effective view; credentials and
  certificates; data masking, row-level security, database encryption
- **Administration** — server and database properties, configuration options, New Database, shrink, detach and attach;
  SQL Server Agent jobs, operators, alerts and proxies; linked servers; Extended Events with live data; Database Mail;
  Resource Governor
- **For teams** (web) — users with roles (reader, operator, administrator); sign-in with Entra ID, Google, Okta, Keycloak
  and others (OIDC), or behind a proxy; servers shared with other accounts; API tokens and a query API for scripts;
  read-only mode; an audit trail with CSV export

Every dialog can show the T-SQL it is about to run (**Script**) instead of running it.

## Planned

- **Sign-in to SQL Server** — Microsoft Entra flows (service principal, managed identity, device code)
- **Designers & tools** — table designer, diagrams, Generate Scripts, import/export, schema compare
- **Desktop app** — for macOS, Windows and Linux, with the same screens, beside the web version

## Good to know

- **Sign-in to SQL Server** works with SQL Server authentication and with a Microsoft Entra access token you paste.
  The desktop app also signs in with your Windows account: on Windows as it is, on macOS and Linux with a Kerberos
  ticket.
- **Versions**: tested on SQL Server 2017, 2019, 2022 and 2025. SQL Server 2016 and Azure SQL (Database, Managed
  Instance) are written for but not covered by automated tests yet.
- **A lost connection to SSMW doesn't lose your work**: the page reconnects on its own and finds its query windows,
  temp tables and open transactions as they were, for five minutes (`SSMW_SESSION_GRACE`). Closing or reloading the
  page closes its SQL Server connections — open transactions roll back, as when any client disconnects; scripts in
  open windows are kept and offered again.

## Quick start

```sh
docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data --add-host=host.docker.internal:host-gateway \
  rawandfaraidun/ssmw
```

Then open <http://localhost:8080>. Sign-in is off by default, so keep the port on `127.0.0.1` as above. To share
SSMW with others, turn sign-in on with `-e SSMW_AUTH_MODE=local` (optionally `-e SSMW_ADMIN_USER=admin
-e SSMW_ADMIN_PASSWORD='…'`, otherwise follow the setup link printed by `docker logs ssmw`). See [docs/configuration.md](docs/configuration.md) for
settings and [SECURITY.md](SECURITY.md) before exposing it beyond your machine.

## Development

Try it from a clone with only Docker: `make start` (SSMW on http://localhost:8080; `make start-sql` also starts a
test SQL Server), `make stop` to stop, `make` for the other commands.

For development, open the repository in the devcontainer (VS Code → *Reopen in Container*): it brings the Rust/WASM toolchain
and a SQL Server 2025 instance with test fixtures. Then:

```sh
cargo xtask dev     # server + live-reloading UI on http://localhost:8080
cargo xtask check   # every CI gate
```

Details: [docs/development.md](docs/development.md) · architecture: [docs/architecture.md](docs/architecture.md) ·
contributing: [CONTRIBUTING.md](CONTRIBUTING.md).

## Tech

Rust (Axum, Tokio, Microsoft `mssql-tds`), Leptos compiled to WebAssembly, CodeMirror 6, SQLite, one WebSocket with a
binary protocol. One static binary, one `FROM scratch` image. AGPL-3.0.

---

SSMW is an independent open-source project and is **not affiliated with, endorsed by, or sponsored by Microsoft**.
"SQL Server", "Azure" and "SQL Server Management Studio" are trademarks of Microsoft Corporation.
