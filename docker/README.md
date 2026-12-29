# SSMW — SQL Server Management Workbench

Manage **Microsoft SQL Server and Azure SQL from your browser**: connect, browse, query, read plans, design tables, back up
and restore, monitor and administer, in one small image that you run yourself.

```sh
docker run -d --name ssmw -p 127.0.0.1:8080:8080 -v ssmw-data:/data --add-host=host.docker.internal:host-gateway \
  rawandfaraidun/ssmw
```

Open <http://localhost:8080>. Sign-in is off by default (keep the port on `127.0.0.1`); add
`-e SSMW_AUTH_MODE=local` to require sign-in.

- Multi-arch: `linux/amd64`, `linux/arm64`; `FROM scratch`, non-root (uid 65532), static binary.
- Tags: `latest`, `X.Y.Z`, `X.Y`, `edge` (main), `sha-<short>`.
- The same tags with `-kerberos` at the end: SSMW signs in to SQL Server with a Windows account of its own, from a keytab.
- Signed with cosign (keyless) and shipped with SBOM and provenance attestations.
- Data (SQLite store, vault key) lives in `/data` — back it up.

Everything else is in the [user guide](https://github.com/rawand-faraidun/ssmw/blob/main/docs/guide/README.md): first steps,
each feature, [settings](https://github.com/rawand-faraidun/ssmw/blob/main/docs/guide/settings.md),
[HTTPS and sign-in](https://github.com/rawand-faraidun/ssmw/blob/main/docs/guide/hosting.md),
[security](https://github.com/rawand-faraidun/ssmw/blob/main/docs/guide/security.md). The same SSMW is also a
[desktop app](https://github.com/rawand-faraidun/ssmw/blob/main/docs/guide/install.md#the-desktop-app) for macOS, Windows
and Linux.

SSMW is not affiliated with Microsoft. "SQL Server" and "Azure" are trademarks of Microsoft Corporation.
