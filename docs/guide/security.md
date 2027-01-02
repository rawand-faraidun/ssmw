# Security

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
[the design](../security.md) and [the threat model](../threat-model.md).

SSMW sends nothing about you or your servers to anybody. It calls your SQL Servers, the sign-in service if you use one, and,
in the desktop app, GitHub to look for a newer version (*Settings › About* switches that off).

Found a hole? Please report it [privately](../../SECURITY.md).
