# Configuration

Every setting is an environment variable (and a `ssmw serve --flag`). This page must match
`apps/web/src/config.rs`.

The desktop app reads none of them. What applies to it is in its **Settings → Limits**
(see [The desktop app](#the-desktop-app)).

| Variable | Default (binary) | Default (Docker image) | Meaning |
|---|---|---|---|
| `SSMW_BIND` | `127.0.0.1:8080` | `0.0.0.0:8080` | Address to listen on |
| `SSMW_DATA_DIR` | `./.data` | `/data` | SSMW's own data: SQLite store, vault key, temporary exports |
| `SSMW_PUBLIC_URL` | – | – | Externally visible origin (`https://ssmw.example.com`), used for WebSocket/CSRF origin checks behind a proxy |
| `SSMW_LOG` | `info` | `info` | Log filter (`tracing` env-filter syntax, e.g. `info,ssmw_adapter_mssql=debug`). The SQL Server driver's own lines stay out unless named (`info,mssql_tds=info`): it logs a line per row and the text of every statement, which can hold passwords |
| `SSMW_LOG_FORMAT` | `pretty` | `json` | `pretty` or `json` |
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
| `SSMW_SECURE_COOKIES` | on when `SSMW_PUBLIC_URL` is `https://…` | same | Force the session cookie's `Secure` flag on or off |
| `SSMW_AUDIT` | `admin` | `admin` | What the audit trail in SSMW's database records (administrators read it in **Settings → Audit** and export it as CSV). `admin`: sign-ins (and refused ones: of nobody signed in, 60 a minute one by one, the rest counted), account changes, saved servers exported or imported, backup credentials and certificates set, sessions killed, backup files moved, jobs started, key rotations and the `ssmw admin` commands. `all`: that and every script run in a query window, with its text (encrypted with the vault key; scripts can hold passwords). `off`: nothing new (what is stored stays until it ages out). The same events also go to the log (unless `SSMW_LOG` turns `audit` off) |
| `SSMW_AUDIT_KEEP_DAYS` | `90` | `90` | Days an audit entry is kept; older ones are deleted at start and daily. `0`: for good. Either way at most the newest million entries are kept |

## The desktop app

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

## Accounts and sessions

- Sign-in is off by default. With `SSMW_AUTH_MODE=local` and no `SSMW_ADMIN_*`, the log shows a one-time setup link;
  open it to create the first administrator. Behind a sign-in proxy (`proxy`) the sessions are the proxy's; the rest
  of this list is about `local` and `oidc`.
- Sessions last 7 days at most (12 hours after a sign-in with a service) and end after 12 hours without activity. Cookies are `HttpOnly; SameSite=Strict`.
- Five wrong passwords lock the user name and the client address for 30 seconds, doubling up to 15 minutes.
- Files in the data directory are owner-only (`0700` directory, `0600` database and key).

## Commands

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

## Health endpoints

- `GET /healthz` — the process is up.
- `GET /readyz` — SSMW can serve requests: its own database answers (`503` otherwise).

## Behind a reverse proxy

Set `SSMW_PUBLIC_URL` to the address people open, and `SSMW_TRUSTED_PROXIES` to the proxy's address. The proxy must
pass WebSocket upgrades for `/ws`. SSMW pings every socket each 20 seconds, so the usual 60-second idle timeout of
proxies doesn't cut it. If a socket is cut anyway (the proxy restarts), the page reconnects and gets its SQL Server
connections back within `SSMW_SESSION_GRACE`.

## Sign-in with a service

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

## Programs and the API

Scripts and other programs reach saved servers with an API token (see the [user guide](user-guide.md#scripts-and-other-programs)).
Tokens need sign-in on. Behind a sign-in proxy, let `/api/v1/` through without its sign-in step: SSMW asks for the token
there and believes nothing else, not even the proxy's header.

## Behind a sign-in proxy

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

## A Windows account for SSMW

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

## Backup shares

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
