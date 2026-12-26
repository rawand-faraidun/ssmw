# ADR-0002: SQL Server driver — Microsoft `mssql-tds` behind a port

- Status: accepted · 2026-11-05 (revised the same day after the M0 driver spike; supersedes "tiberius-ng primary")

## Context
An SSMS-style query window needs more than rows: PRINT/RAISERROR messages in order with line numbers, a row count
per statement, batches that continue after a statement error, the current database after `USE`, and reliable
cancellation that leaves the connection usable.

Candidates (Nov 2026):
- `tiberius` — unmaintained, open certificate-verification advisories (RUSTSEC-2026-0098/0099/0104).
- `tiberius-ng` 0.13 — maintained community fork; rustls; cancellation. **But** its query stream only yields rows
  and metadata: INFO tokens (PRINT, RAISERROR ≤ 10) are dropped, there are no per-statement row counts, and errors
  end the stream. Fixing that means maintaining a fork of a fork.
- `mssql-tds` 0.3 (microsoft/mssql-rs, MIT) — Microsoft's Rust TDS client behind mssql-python and the ODBC driver
  work. Exposes info messages, per-statement counts, `BatchErrorMode::Continue`, database ENVCHANGE tracking,
  cancel with timeout, bulk load, Always Encrypted, Entra token factories. TLS through `native-tls` (OpenSSL on
  Linux, SChannel on Windows, Security.framework on macOS).

## Spike results (SQL Server 2025 RTM-CU10, amd64 under emulation on Apple Silicon)
| Check | mssql-tds |
|---|---|
| Connect (TLS, SQL auth) | ~150 ms |
| `EXEC` with PRINT / result / RAISERROR(10) / result | messages and results in order, with line numbers |
| Batch with divide-by-zero and RAISERROR(16) in the middle, `Continue` | errors reported, later statements still run |
| `USE master` | message 5701 + `client.database()` updated |
| `@@TRANCOUNT` across batches | tracked |
| 1,000,000 rows × 5 columns | 570–650 ms |
| Cancel a `WAITFOR` after 800 ms | cancelled at ~815 ms; connection reusable |
| Static `x86_64`/`aarch64-unknown-linux-musl` with vendored OpenSSL via cargo-zigbuild | builds and runs |

## Decision
Use `mssql-tds` in `ssmw-adapter-mssql`, behind the `SqlSessionFactory`/`SqlSession` ports. On Linux, link
OpenSSL statically (`openssl` crate with the `vendored` feature) so the image stays a static `scratch` binary.
Keep `tiberius-ng` as the documented fallback adapter.

## Consequences
- SSMS-grade execution semantics without patching a driver.
- Binary grows by roughly 3 MB (OpenSSL); build images need `perl` and `make`; OpenSSL updates arrive through
  `openssl-src` (Dependabot).
- `mssql-tds` is 0.x with frequent releases and accepts no external PRs: pin the version, isolate it in one adapter,
  and keep the adapter conformance suite strict so upgrades are cheap and safe.
- `deny.toml` allows `openssl-sys`/`native-tls` only through `mssql-tds`.
