# Security policy

SSMW stores credentials for database servers and can open network connections to them, so we treat security
issues with priority.

## Reporting a vulnerability

Please **do not open a public issue**. Report privately through
[GitHub security advisories](https://github.com/rawand-faraidun/ssmw/security/advisories/new). Include the version,
how to reproduce, and the impact you see. You'll get an acknowledgement within a few days.

## Supported versions

Until 1.0, only the latest release receives security fixes.

## Running SSMW safely

- Sign-in is **off by default**, for one person on their own machine: keep the port on `127.0.0.1`. Turn it on
  (`SSMW_AUTH_MODE=local`) before anyone else can reach SSMW.
- SSMW serves plain HTTP. Put it behind an HTTPS reverse proxy and set `SSMW_PUBLIC_URL` to the address you open.
- Don't expose it to the internet; prefer a VPN or an authenticating proxy.
- Today there is one account, the first administrator; more accounts and password changes are planned.
- Restrict which SQL Servers it may reach with `SSMW_ALLOWED_TARGETS`.
- Back up `/data` including the vault key; without it saved passwords can't be decrypted.

See [docs/security.md](docs/security.md) for the design.
