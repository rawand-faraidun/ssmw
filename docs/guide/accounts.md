# Accounts and teams

This is about the web version with sign-in on. The desktop app has one user, who may do everything.

## What each role may do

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

## SSMW accounts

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
  `docker exec -it ssmw /ssmw admin reset-password <user>`: it prints a new password once ([more commands](settings.md#commands)).
- With a sign-in service (`SSMW_AUTH_MODE=oidc`) the sign-in page has a button for it, and you get an account at your
  first visit. Its groups may decide about your role. Administrators can also have a password of SSMW's own (see
  [Sign-in with a service](hosting.md#sign-in-with-a-service)).
- Behind a sign-in proxy (`SSMW_AUTH_MODE=proxy`) the proxy signs you in and out, and accounts have no passwords:
  **New user** asks only for the user name the proxy sends (often an e-mail address), and there is no **Reset
  password** or **Change password**. Depending on the settings, people the proxy lets in get an account at their first visit; then
  deleting an account doesn't keep them out: disable it (see [Behind a sign-in proxy](hosting.md#behind-a-sign-in-proxy)).

## Share a server

Where SSMW has accounts, an administrator can let others use a saved server: **Share with** in its card's menu, then **Operators
and administrators** or **Everyone who can sign in**. **Nobody else** ends it.

- The others find it under **Shared with you** and connect with the logins saved in it. They can do on the SQL Server what
  those logins may, within their own role in SSMW: a reader only reads.
- They never see the passwords, can't change the server, and it isn't in their exports. Logins that
  need something typed or a person at Entra stay with their owner, so one login needs its password saved.
- Share a login made for it, with the rights they need and no more. SQL Server sees that login; SSMW's audit trail has the
  person.
- Everything you change in the server counts for everybody at once.

## Audit trail

**Settings → Audit** (administrators) lists what was done through SSMW, newest first: when, by whom, what, and the
details (server, account, file…). Refused or failed actions are marked. Search by user, action or details; **Show
older entries** goes further back; **Export CSV** downloads the whole trail. With `SSMW_AUDIT=all` every script run in
a query window is there too, with its text under **Script**. What is recorded and for how long is set by
`SSMW_AUDIT` and `SSMW_AUDIT_KEEP_DAYS` ([variables](settings.md#variables-of-the-web-version)).

## Scripts and other programs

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
