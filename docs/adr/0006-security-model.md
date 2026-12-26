# ADR-0006: Security model

- Status: accepted · 2026-11-05

## Decision
App authentication on by default; credentials encrypted with XChaCha20-Poly1305 under a master key; strict CSP
with a build-time hash for the single inline boot script instead of `'unsafe-inline'`; same-origin WebSocket check;
SSRF allowlist for SQL Server targets; parameters + `quote_ident` for SSMW's own SQL; static `scratch` image as
non-root. Details in docs/security.md.
