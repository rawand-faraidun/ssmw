# Settings

What each person chooses (language, theme, keys, query options) is in *Settings* on the page and kept with their account.
What counts for the whole of SSMW is set where it runs: by variables for the web version, on the page *Settings › Limits*
in the desktop app.

## Variables of the web version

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
| `SSMW_TLS_CERT`, `SSMW_TLS_KEY` | – | – | Certificate and key (PEM files): SSMW answers with HTTPS itself (see [HTTPS](hosting.md#https)) |
| `SSMW_METRICS_TOKEN` | – | – | Turns on `/metrics` for whoever sends it (see [Metrics for Prometheus](hosting.md#metrics-for-prometheus)) |
| `SSMW_HEALTHCHECK_URL` | `http://127.0.0.1:8080/healthz` | same | URL probed by `ssmw healthcheck` (container `HEALTHCHECK`) |
| `SSMW_AUTH_MODE` | `none` | `none` | `none`: no sign-in (single user on a trusted machine; publish the port on `127.0.0.1` only). SSMW then answers only to `localhost` and IP addresses (or the `SSMW_PUBLIC_URL` host), so web pages can't reach it through DNS rebinding. `local`: SSMW accounts with sign-in — use it whenever others can reach SSMW. `oidc`: people sign in with a service they have an account at already (see [Sign-in with a service](hosting.md#sign-in-with-a-service)). `proxy`: a reverse proxy in front signs people in and names them in a header (see [Behind a sign-in proxy](hosting.md#behind-a-sign-in-proxy)). Servers saved while sign-in was off move to the first administrator |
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
| `SSMW_KERBEROS` | `false` | `false` (`true` in the `-kerberos` images) | Offer SSMW's own Windows account as a way to sign in to SQL Server: see [A Windows account for SSMW](hosting.md#a-windows-account-for-ssmw) |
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

## Settings of the desktop app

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

## Where the data is, and a copy of it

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

## Sessions and passwords

- Sign-in is off by default. With `SSMW_AUTH_MODE=local` and no `SSMW_ADMIN_*`, the log shows a one-time setup link;
  open it to create the first administrator. Behind a sign-in proxy (`proxy`) the sessions are the proxy's; the rest
  of this list is about `local` and `oidc`.
- Sessions last 7 days at most (12 hours after a sign-in with a service) and end after 12 hours without activity. Cookies are `HttpOnly; SameSite=Strict`.
- Five wrong passwords lock the user name and the client address for 30 seconds, doubling up to 15 minutes.
- Files in the data directory are owner-only (`0700` directory, `0600` database and key).

## Commands

- `ssmw` / `ssmw serve` — run the server
- `ssmw healthcheck` — exit 0 when the server answers `GET /healthz`. On this computer any certificate will do; an
  `https://` address elsewhere needs a valid one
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
