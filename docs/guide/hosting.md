# Running SSMW for others

What an administrator of the web version sets up around it. The variables themselves are in
[Settings](settings.md#variables-of-the-web-version).

## HTTPS

Passwords and results go through the connection between browser and SSMW, so it should be HTTPS as soon as others than
you use it. Either a reverse proxy does that ([below](#behind-a-reverse-proxy)), or SSMW itself:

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

## Programs and the API

Scripts and other programs reach saved servers with an API token ([how](accounts.md#scripts-and-other-programs)).
Tokens need sign-in on. Behind a sign-in proxy, let `/api/v1/` through without its sign-in step: SSMW asks for the token
there and believes nothing else, not even the proxy's header.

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

## Health checks

- `GET /healthz` — the process is up.
- `GET /readyz` — SSMW can serve requests: its own database answers (`503` otherwise).

## Metrics for Prometheus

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
