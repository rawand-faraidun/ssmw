# Architecture

SSMW is a Cargo workspace organised as a **hexagonal architecture** (ports & adapters) with **DDD bounded
contexts** and the Clean-Architecture dependency rule: code depends only inwards.

```
products      web (bin `ssmw`)     desktop (Tauri)         ui (Leptos, wasm)
                └────────┬───────────┘                        │
host          ssmw-host: starts SSMW                          │
                │ wires                                       │ uses
adapters      http · mssql · sqlite · crypto · entra · oidc ui-kit
                │ implement ports                             │
application   use cases + ports (traits)                      │
                │                                             │
core (wasm)   domain · protocol · tsql · showplan · scripting ┘
```

`cargo xtask arch-check` enforces the graph; core crates must also build for `wasm32-unknown-unknown`, because the
browser reuses them (protocol types, T-SQL lexer/completion, plan parser).

## Crates

| Crate | Role |
|---|---|
| `ssmw-domain` | Entities and value objects (server addresses, login profiles, object references, backup plans…). No I/O. |
| `ssmw-protocol` | Browser ↔ server frames (`postcard`): calls grouped by context, replies, events. |
| `ssmw-tsql` | T-SQL text: quoting, lexer, batch splitter, completion, formatting. |
| `ssmw-showplan` | Showplan XML → plan model. |
| `ssmw-scripting` | Pure generators: metadata and admin intents → reviewable T-SQL scripts. |
| `ssmw-tabular` | Reads tables out of files for *Import Data*: CSV, JSON, Excel workbooks; finds the type of each column. |
| `ssmw-application` | Use cases, one service per context, and the ports they need (`SqlSessionFactory`, `ConnectionCatalog`, `SecretVault`, …). |
| `ssmw-adapter-mssql` | SQL Server via Microsoft `mssql-tds`: sessions, streaming execution, version-gated catalog queries. |
| `ssmw-adapter-sqlite` | SSMW's own store: users, saved connections and logins, history, settings. |
| `ssmw-adapter-crypto` | Credential vault (XChaCha20-Poly1305) and password hashing (Argon2id). |
| `ssmw-adapter-entra` | Microsoft Entra ID: tokens for SQL Server, for a person (browser with PKCE, or a code), a service principal or a managed identity ([ADR-0012](adr/0012-entra.md)). |
| `ssmw-adapter-oidc` | Sign-in to SSMW with a service people have an account at already ([ADR-0013](adr/0013-sign-in-service-and-api.md)). |
| `ssmw-adapter-http` | Axum router: health, `/ws` protocol endpoint, the API for programs, embedded UI, security headers, and the door of the desktop app. |
| `ssmw-ui-kit` | Shared Leptos components: the confirm dialog (`Confirm`, `ConfirmHost`), menus, icons, focus handling and sortable table headers (`SortHead`, `sort_rows`); and the texts' language (`t!`, `tn!`, see [languages.md](languages.md)). Knows nothing about SQL Server or the protocol. |
| `ssmw-host` | Starts SSMW for either product: `start(listener, HostConfig)` opens the data folder, wires the use cases and serves the embedded screens (`build.rs`) until its handle stops it. Reads no options and no environment. |
| `apps/web` | The web product, program `ssmw`: options and environment, `ssmw admin`, health check, signals. |
| `apps/desktop` | The desktop app (Tauri 2, [ADR-0011](adr/0011-desktop-app.md)): the same host inside a native window. |
| `apps/ui` | The screens both products show: Leptos CSR app, one folder for each area in `src/features` (`servers`, `explorer`, `query`, `backup`, `monitoring`, `admin`, `design`, `movement`, `settings`, `shell`), what they share beside it, and the CodeMirror 6 island (`js/editor`). |
| `xtask` | Developer tasks and CI gates. |

## Bounded contexts

Each context has a service in `ssmw-application` and a port the SQL Server adapter implements:

| Context | Service | Port | What it covers |
|---|---|---|---|
| Identity & Access | `auth::Auth` | `UserStore`, `SessionStore`, `PasswordHasher` | SSMW's own sign-in and sessions |
| User settings | `settings::Settings` | `SettingsStore` | Each user's theme, panes and default query options (`CatalogCall::Settings`) |
| Connection Catalog | `catalog::Catalog`, `connections::Connections`, `entra::Entra`, `transfer::Transfer` | `ConnectionCatalog`, `SecretVault`, `SqlSessionFactory`, `EntraService` | Saved servers and logins, opening connections, who is signed in to Microsoft Entra, import/export |
| Query Execution | `queries::QueryService`, `scripts::Scripts`, `templates` | `SqlSession`, `QueryHistory`, `ScriptStore` | Query windows, streaming, cancel, history, saved scripts, built-in templates (`crates/ssmw-application/templates/`) |
| Metadata | `explorer::Explorer` | `ObjectBrowser` | The tree, properties, definitions, completion metadata, rows to edit, Script As composed on the server (logins, users, roles, schemas, synonyms, sequences, alias types, Agent jobs; INSERT / UPDATE / DELETE / EXECUTE) |
| Backup & Restore | `backups::Backups` | `BackupCatalog` | History, backup media, running operations, credentials and certificates |
| Diagnostics | `diagnostics::Diagnostics` | `ServerDiagnostics` | Activity Monitor, live plans, Query Store, reports |
| Agent | `agent::Agent` | `AgentJobs` | Job activity and control |
| Security | `security::Security` | `ServerSecurity` | Logins, database users, roles, schemas, server and database scoped credentials, certificates and keys and TDE status (read-only) and permissions: the Login, User, Role, Schema, Credential and permission pages' data, create / change (a password only in a server-side batch), drop, grant / deny / revoke down to a column, moving things to another schema, a user's or login's effective permissions (`EXECUTE AS`, reverted inside the batch) |
| Server | `server_admin::ServerAdmin` | `ServerManagement`, `ServerFiles` | Configuration, logs, the server's file system |

Scripting (`ssmw-scripting`) is pure: dialogs turn their state into T-SQL in the browser and run it in a query window.
What holds a secret (backup credentials, login passwords) runs through its own call instead, the server composing the
same T-SQL with the secret; the browser's script leaves it out.

### Permissions

Every call on an open server starts with a `scope::CallScope` and names the one `Permission` it needs (`Browse`,
`Query`, `Operate`, `Administer`). `Role::allows` in `ssmw-domain` is the whole policy: readers browse, operators and
admins also query and operate, admins administer SSMW. No use case checks a role itself.

## Runtime model

- One WebSocket per browser tab carries every interactive call as binary `postcard` frames
  ([protocol.md](protocol.md)). Plain HTTP serves the UI, health checks, and backup file downloads/uploads.
- The socket is pinged every 20 s (reverse proxies cut idle sockets), dropped after 60 s of silence, and re-checks
  its session every 30 s, so signing out also ends the connections that session holds.
- Each query window owns **its own SQL Server connection** (current database, SET options, temp tables and open
  transactions stay with the window, as in SSMS). A script runs batch by batch; cancel sends a TDS attention and, if
  the server doesn't react, a `KILL` of that same session.
- Everything SSMW itself asks a server — the tree, completion metadata, monitors, reports, logs — runs on a **small
  pool per open server** (`pool::SessionPool`: the connection it was opened with plus up to two more, opened when the
  others are busy and closed after a minute idle). A slow report doesn't freeze the tree.
- Those calls have a **deadline** (30 s; 300 s for the ones that read a lot). Reads also stop when the browser
  cancels them, closes the screen that asked, or goes away; calls that change something run to their end. Giving up
  drops the call half-way; its session is then closed instead of reused, which is what makes SQL Server stop the
  work. A session that is reused starts like a new one (the driver resets it with the next request), and one with a
  transaction still open is closed.
- Because reads are answered in parallel, the browser hands each screen its replies to the same kind of read in the
  order it asked, so the last thing asked is the last thing shown.
- Result sets stream in columnar batches through a bounded channel; a slow browser slows the read from SQL Server
  instead of filling memory.
- **A lost socket doesn't end the tab's SQL Server connections.** The tab's `Workspace` is parked under the token of
  its last handshake (`ssmw-adapter-http/src/parking.rs`) for `SSMW_SESSION_GRACE`; a new socket of the same user that
  presents the token gets it back — same connection and query ids, open transactions and temp tables intact. A
  script that was running goes on meanwhile (its output during the gap is lost; the window says so and can stop it).
  The page notices a silently dead link itself (25 s without an answer) and reconnects; if the server still believes
  in the old socket, that socket is told to let go. A page that leaves on purpose (closed, reloaded, signed out) says
  goodbye and its connections close at once, as they do when the grace period runs out.
- **Audit events are `tracing` events with the target `ssmw_application::audit::TARGET`** (`"audit"`): the message
  is the action, `user` who acted, WARN/ERROR a refusal, the other fields the details (never a secret). The log shows
  them, and a layer in `ssmw-host` hands them to `AuditRecorder`, which queues them to one writer of SSMW's SQLite
  `audit_log` (`SSMW_AUDIT`). Scripts run in query windows go to the recorder directly, sealed. The use cases emit
  these events, not the transports, so every entry point is recorded the same way.

## Desktop app

`apps/desktop` starts `ssmw-host` in its own process on `127.0.0.1`, on a free port, and shows its screens in the
system's web view (WKWebView, WebView2, WebKitGTK) through Tauri 2 ([ADR-0011](adr/0011-desktop-app.md)).

- **Only its own window gets in** (`ssmw-adapter-http/src/door.rs`). Each start makes a secret; the window's first
  address carries a ticket that works once and buys an `HttpOnly`, `SameSite=Strict` cookie. Every request needs the
  cookie and the right `Host`, the WebSocket also the right `Origin`. Other programs, other users of the computer and web
  pages get a 403.
- **The page may call a short list of native commands** (`build.rs`), allowed at run time for this window and this
  address. They cover what a web page can't do: file dialogs, notifications, links to the browser, the menu bar of
  macOS, the question before closing. Everything else goes over the WebSocket, as in a browser.
- **Files are numbers to the page.** It asks for a dialog, gets a number for what the user chose, and reads or writes that
  one. A file is written beside its target and moved over it when it is complete. Files the system wants opened
  (started with, *Open with*) and the recent ones (`recent.json`) come to the page the same way.
- **The web view keeps nothing.** What the page stores is mirrored to `page.json` in the data folder and given back at the
  next start.
- **The data folder** is the system's: `~/Library/Application Support/SSMW`, `%LOCALAPPDATA%\SSMW`,
  `~/.local/share/ssmw`. The key for saved passwords is in the system's keychain. `--data-dir <folder>` starts a
  separate SSMW with its key in a file.
- The screens don't know which product shows them. What differs goes through `apps/ui/src/platform.rs` (and
  `features/shell/shortcuts.rs`: a browser keeps Ctrl+N and a few others of SSMS's keys, the app doesn't).

## Web UI

The UI is client-side rendered Leptos compiled to WebAssembly, embedded into both products compressed (brotli and
gzip, no plain copy) by `crates/ssmw-host/build.rs`. CodeMirror 6 renders the editor; completion, formatting and batch
splitting run in Rust inside the same WebAssembly module. Size budgets live in `size-budget.toml`.
