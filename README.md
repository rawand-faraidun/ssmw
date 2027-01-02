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

- **[Servers](docs/guide/servers.md)**: saved servers with several logins each, folders, search; SQL Server, Windows (app) and
  Microsoft Entra sign-in
- **[Queries](docs/guide/queries.md)**: completion that knows your database, a million rows in a grid, plans, client
  statistics, SQLCMD mode, results changed in place, history, templates, one script on several servers
- **[Backup and restore](docs/guide/backup.md)**: full, differential, log, files and pages; to a point in time; scheduled; with
  a health report
- **[Objects](docs/guide/object-explorer.md)** and **[data](docs/guide/tables-and-data.md)**: Object Explorer, table designer,
  diagrams, scripts of single objects or whole databases, import, export, compare and bring over structure and rows
- **[Administration](docs/guide/administration.md)**: server and database settings,
  [logins, users, roles, permissions](docs/guide/permissions.md) with what counts in the end, masking, credentials, encryption,
  [Agent jobs, alerts, mail](docs/guide/agent-and-mail.md), linked servers, Resource Governor
- **[Monitoring](docs/guide/monitoring.md)**: Activity Monitor with blocking and locks, Query Store, reports, Extended Events, logs
- **[Teams](docs/guide/accounts.md)** (web version): accounts with roles, sign-in with a service or a proxy, shared servers, an
  audit trail, an API for programs
- **Looks and habits**: [SSMS's keys](docs/guide/shortcuts.md) or your own, light, dark and high contrast, English and Central
  Kurdish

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

## Install

**Web version**, with Docker:

```sh
docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data --add-host=host.docker.internal:host-gateway \
  rawandfaraidun/ssmw
```

Open <http://localhost:8080>. Nobody has to sign in at first, so keep the port on `127.0.0.1` as above; before others can
reach SSMW, [turn sign-in on](docs/guide/install.md#docker). There is also a
[Compose file](docs/guide/install.md#docker-compose) and [one program file](docs/guide/install.md#the-program-file) without
Docker.

**Desktop app**, from the [releases](https://github.com/rawand-faraidun/ssmw/releases): a `.dmg` for macOS, an `.exe` for
Windows, a `.deb` or an AppImage for Linux. The installers aren't signed by Apple or Microsoft, so both systems ask at the
first start: [what to do then](docs/guide/install.md#the-desktop-app).

Then: **New server**, its address and login, **Test**, **Add and connect**, and **F5** runs what you write. The
[first steps](docs/guide/first-steps.md) say more.

## User guide

Everything SSMW does, page by page. *Help › User guide* in SSMW opens it too.

| | |
|---|---|
| **Start** | |
| [Install](docs/guide/install.md) | Docker, Compose, program file, desktop app, new versions, uninstall |
| [First steps](docs/guide/first-steps.md) | The first server and query; panes, tabs, two windows at once, lost connections |
| [Shortcuts](docs/guide/shortcuts.md) | Every key |
| [When something fails](docs/guide/problems.md) | Messages, what they mean, what helps |
| [Limits](docs/guide/limits.md) | What is tested, and what SSMW doesn't do |
| **Work** | |
| [Servers](docs/guide/servers.md) | Saved servers and logins, Microsoft Entra, your Windows account |
| [Object Explorer](docs/guide/object-explorer.md) | The tree, find, filter, drag |
| [Query windows](docs/guide/queries.md) | Completion, results, plans, files, history, several servers at once |
| [Backup and restore](docs/guide/backup.md) | Back up, schedule, restore, history, files from and to your computer |
| [Tables, diagrams and moving data](docs/guide/tables-and-data.md) | Table designer, diagrams, Generate Scripts, import, export, compare |
| **Administer** | |
| [Servers and databases](docs/guide/administration.md) | Properties, tasks, linked servers, Resource Governor |
| [Logins, users and permissions](docs/guide/permissions.md) | Roles, schemas, masking, row-level security, credentials, encryption |
| [SQL Server Agent and mail](docs/guide/agent-and-mail.md) | Jobs, operators, alerts, proxies, Database Mail |
| [Monitoring](docs/guide/monitoring.md) | Activity Monitor, Query Store, reports, Extended Events |
| **Run SSMW** | |
| [Settings](docs/guide/settings.md) | Variables, the app's settings, where the data is, commands |
| [Accounts and teams](docs/guide/accounts.md) | Roles, shared servers, audit trail, the API for programs |
| [Running SSMW for others](docs/guide/hosting.md) | HTTPS, proxies, sign-in with a service, a Windows account, backup shares, health, metrics |
| [Security](docs/guide/security.md) | What to do before others can reach it, and how it protects what it holds |

## Good to know

- **Beta**: until version 1.0 settings and data may change; a new version takes older data along. The Windows app has been tried
  the least so far. What doesn't work is good to know: [tell us](https://github.com/rawand-faraidun/ssmw/issues).
- **Tested** with SQL Server 2017, 2019, 2022 and 2025. SQL Server 2016 and Azure SQL are written for, but not tested yet.
- **Not in SSMW**: Maintenance Plans, Policy-Based Management, setting up replication and availability groups, BACPAC files, and
  [a few more](docs/guide/limits.md).
- SSMW holds logins to databases: read [Security](docs/guide/security.md) before others can reach it. It sends nothing about
  you or your servers to anybody. Found a hole? Please report it [privately](SECURITY.md).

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
